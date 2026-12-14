//! Oru Studio — Standalone Messenger-Style Personal Wiki, Voice/Media Notebook, Built-in Oru
//! Viewer, Subscription Publisher (`rclone` / local folder), and Secure Mobile LAN Companion.

mod cache;
mod desktop_window;
mod lan;
mod publish;
mod renderer;
mod sync;
mod workspace;

use axum::extract::{DefaultBodyLimit, Path as AxumPath, Query, Request, State};
use axum::http::{header, HeaderMap, HeaderValue, Method, StatusCode};
use axum::middleware::{self, Next};
use axum::response::{IntoResponse, Redirect, Response};
use axum::routing::{delete, get, post, put};
use axum::{Json, Router};
use base64::Engine;
use clap::Parser;
use desktop_window::NativeWindowOutcome;
use lan::LanAuthState;
use oru_format::{
    build_book_csp, inject_guest_bridge_html, parse_http_range_header, resolve_site_path,
    OruArchive,
};
use publish::{export_and_publish, PublishRequest};
use serde::Deserialize;
use serde_json::json;
use std::collections::HashMap;
use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use tokio::io::{AsyncReadExt, AsyncSeekExt, AsyncWriteExt};
use tokio::sync::{Notify, RwLock, Semaphore};
use workspace::{
    append_message_rich, create_book, delete_entry, delete_media, delete_message,
    export_ai_context, list_books, load_book, move_message_to_entry, promote_due_messages,
    sanitize_media_filename, sanitize_slug, save_book_meta, save_entry, save_media,
    set_message_timestamp, toggle_entry_pin, toggle_message_pin, toggle_message_star,
    update_entry_meta, update_message, EntryDoc, EntryMetaPatch, MessageAttachment, StudioBookMeta,
};

const STUDIO_HTML: &str = include_str!("../../../ui/index.html");
const STUDIO_CSS: &str = include_str!("../../../ui/styles.css");
const STUDIO_CSS_TOKENS: &str = include_str!("../../../ui/styles/tokens.css");
const STUDIO_CSS_LAYOUT: &str = include_str!("../../../ui/styles/layout.css");
const STUDIO_CSS_COMPONENTS: &str = include_str!("../../../ui/styles/components.css");
const STUDIO_CSS_RICH: &str = include_str!("../../../ui/styles/rich.css");
const STUDIO_JS: &str = include_str!("../../../ui/app.js");
const STUDIO_MOD_API: &str = include_str!("../../../ui/modules/api.js");
const STUDIO_MOD_STATE: &str = include_str!("../../../ui/modules/state.js");
const STUDIO_MOD_PALETTE: &str = include_str!("../../../ui/modules/palette.js");
const STUDIO_MOD_INSPECTOR: &str = include_str!("../../../ui/modules/inspector.js");
const STUDIO_MOD_TEXTMAKER: &str = include_str!("../../../ui/modules/textmaker.js");
const STUDIO_MOD_STREAM: &str = include_str!("../../../ui/modules/stream.js");
const STUDIO_MOD_VIEWS: &str = include_str!("../../../ui/modules/views.js");

// Branding assets served to the embedded UI (transparent PNGs under branding/).
const STUDIO_FAVICON: &[u8] = include_bytes!("../../../branding/icons/oru-studio-64.png");
const STUDIO_LOGO: &[u8] = include_bytes!("../../../branding/oru-studio.png");

#[derive(Parser)]
#[command(
    name = "oru-studio",
    version,
    about = "Oru Studio — Native desktop personal topic wiki, voice diary, built-in Oru Viewer, and .oru delta publisher."
)]
struct Cli {
    /// Managed workspace directory holding book folders (defaults to ~/OruBooks).
    #[arg(long)]
    workspace: Option<PathBuf>,

    /// Loopback bind port for desktop access (default 3350).
    #[arg(long, default_value_t = 3350)]
    port: u16,

    /// Optional LAN bind port for mobile phone companion access (default 3351, disabled until toggled or --lan).
    #[arg(long, default_value_t = 3351)]
    lan_port: u16,

    /// Enable token-gated Mobile LAN Access immediately on startup.
    #[arg(long)]
    lan: bool,

    /// Open Oru Studio in the system web browser instead of a standalone native desktop window.
    #[arg(long)]
    web: bool,

    /// Headless mode: do not open a native desktop window or web browser on launch.
    #[arg(long)]
    no_browser: bool,

    /// Keep running in the background even after browser tabs are closed (used with --web).
    #[arg(long)]
    keep_alive: bool,
}

struct LifecycleState {
    client_seen: AtomicBool,
    last_heartbeat_ms: AtomicU64,
    tab_closing_ms: AtomicU64,
    shutdown: Notify,
}

impl LifecycleState {
    fn new() -> Self {
        Self {
            client_seen: AtomicBool::new(false),
            last_heartbeat_ms: AtomicU64::new(now_ms()),
            tab_closing_ms: AtomicU64::new(0),
            shutdown: Notify::new(),
        }
    }

    fn record_heartbeat(&self) {
        self.client_seen.store(true, Ordering::Relaxed);
        self.last_heartbeat_ms.store(now_ms(), Ordering::Relaxed);
        self.tab_closing_ms.store(0, Ordering::Relaxed);
    }

    fn record_tab_closing(&self) {
        self.client_seen.store(true, Ordering::Relaxed);
        self.tab_closing_ms.store(now_ms(), Ordering::Relaxed);
    }

    fn trigger_shutdown(&self) {
        self.shutdown.notify_waiters();
    }
}

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

struct CachedOruArchive {
    mtime: SystemTime,
    size_bytes: u64,
    archive: Arc<OruArchive>,
}

#[derive(Clone)]
struct StudioState {
    workspace_dir: Arc<PathBuf>,
    lan: Arc<LanAuthState>,
    lan_server_handle: Arc<RwLock<Option<tokio::task::AbortHandle>>>,
    /// Ephemeral preview KV store for the built-in Oru Viewer (`book_slug -> key -> value`).
    viewer_kv: Arc<RwLock<HashMap<String, HashMap<String, serde_json::Value>>>>,
    /// Cached open `.oru` ZIP indices keyed by book slug so large 1GB+ books serve
    /// assets in microseconds without reparsing the Central Directory per request.
    archive_cache: Arc<RwLock<HashMap<String, CachedOruArchive>>>,
    /// In-memory workspace index, rendered HTML cache, backlinks, and media catalog.
    workspace_cache: Arc<cache::WorkspaceCache>,
    /// Bounds concurrent on-demand thumbnail/video-poster ffmpeg processes.
    thumb_sem: Arc<Semaphore>,
    lifecycle: Arc<LifecycleState>,
}

impl StudioState {
    fn new(workspace_dir: PathBuf, lan_port: u16) -> Self {
        Self {
            workspace_dir: Arc::new(workspace_dir),
            lan: Arc::new(LanAuthState::new(lan_port)),
            lan_server_handle: Arc::new(RwLock::new(None)),
            viewer_kv: Arc::new(RwLock::new(HashMap::new())),
            archive_cache: Arc::new(RwLock::new(HashMap::new())),
            workspace_cache: Arc::new(cache::WorkspaceCache::new()),
            thumb_sem: Arc::new(Semaphore::new(2)),
            lifecycle: Arc::new(LifecycleState::new()),
        }
    }
}

fn build_app_router(state: StudioState) -> Router {
    Router::new()
        .route("/", get(serve_html))
        .route("/favicon.png", get(serve_favicon))
        .route("/logo.png", get(serve_logo))
        .route("/styles.css", get(serve_css))
        .route("/styles/{file}", get(serve_style_layer))
        .route("/app.js", get(serve_js))
        .route("/modules/{file}", get(serve_js_module))
        .route("/api/workspace", get(api_workspace_info))
        .route("/api/books", get(api_list_books).post(api_create_book))
        .route("/api/books/{slug}", get(api_get_book))
        .route("/api/books/{slug}/summary", get(api_book_summary))
        .route("/api/books/{slug}/journal", get(api_book_journal))
        .route("/api/books/{slug}/meta", put(api_save_meta))
        .route("/api/books/{slug}/backlinks", get(api_backlinks))
        .route("/api/books/{slug}/search", get(api_search_book))
        .route("/api/books/{slug}/entries", post(api_save_entry))
        .route("/api/books/{slug}/entries/{entry}", delete(api_delete_entry))
        .route("/api/books/{slug}/entries/{entry}/meta", put(api_update_entry_meta))
        .route("/api/books/{slug}/entries/{entry}/pin", post(api_toggle_pin))
        .route(
            "/api/books/{slug}/entries/{entry}/messages",
            get(api_entry_messages_page).post(api_append_message),
        )
        .route(
            "/api/books/{slug}/entries/{entry}/messages/{msg_id}",
            put(api_update_message).delete(api_delete_message),
        )
        .route(
            "/api/books/{slug}/entries/{entry}/messages/{msg_id}/pin",
            post(api_toggle_message_pin),
        )
        .route(
            "/api/books/{slug}/entries/{entry}/messages/{msg_id}/star",
            post(api_toggle_message_star),
        )
        .route(
            "/api/books/{slug}/entries/{entry}/messages/{msg_id}/move",
            post(api_move_message),
        )
        .route(
            "/api/books/{slug}/entries/{entry}/messages/{msg_id}/timestamp",
            post(api_set_message_timestamp),
        )
        .route("/api/books/{slug}/ai-export", get(api_ai_export))
        .route("/api/books/{slug}/render-preview", post(api_render_preview))
        .route(
            "/api/books/{slug}/media",
            get(api_list_media_page)
                .post(api_upload_media)
                .layer(DefaultBodyLimit::max(256 * 1024 * 1024)),
        )
        .route("/api/books/{slug}/media/{filename}", delete(api_delete_media))
        .route(
            "/api/media/{slug}/{filename}/open-external",
            post(api_open_media_external),
        )
        .route("/media/{slug}/{filename}", get(serve_raw_media))
        .route("/api/books/{slug}/publish", post(api_publish_book))
        .route("/api/books/{slug}/build-viewer", post(api_build_for_viewer))
        .route("/api/viewer/{slug}/info", get(api_viewer_info))
        .route("/api/viewer/{slug}/manifest", get(api_viewer_manifest))
        .route(
            "/api/viewer/{slug}/kv/{key}",
            get(api_viewer_get_kv)
                .put(api_viewer_set_kv)
                .delete(api_viewer_delete_kv),
        )
        .route("/viewer/{slug}/{*path}", get(serve_built_oru_entry))
        .route("/api/lan/status", get(api_lan_status))
        .route("/api/lan/enable", post(api_lan_enable))
        .route("/api/lan/disable", post(api_lan_disable))
        // Incremental device<->host sync (reachable by a paired LAN client).
        .route("/api/sync/manifest", get(api_sync_manifest))
        .route("/api/sync/file", get(api_sync_file))
        .route("/api/sync/apply", post(api_sync_apply))
        .route("/api/sync/plan", post(api_sync_plan))
        .route("/api/sync/commit", post(api_sync_commit))
        .route("/api/sync/pair-qr", get(api_sync_pair_qr))
        .route("/api/heartbeat", post(api_heartbeat))
        .route("/api/tab-closing", post(api_tab_closing))
        .route("/api/shutdown", post(api_shutdown))
        .with_state(state)
}

fn build_lan_router(state: StudioState) -> Router {
    let auth_state = state.clone();
    build_app_router(state)
        .layer(middleware::from_fn_with_state(auth_state, lan_auth_gate))
        // Outermost on purpose: a paired device calls this host from its own
        // origin (its loopback server), so preflight has to clear *before* the
        // auth gate sees a request carrying no cookie yet.
        .layer(middleware::from_fn(lan_cors))
}

/// Reflects the caller's origin so a device can sync with a peer host.
async fn lan_cors(req: Request, next: Next) -> Response {
    let origin = req
        .headers()
        .get(header::ORIGIN)
        .and_then(|v| v.to_str().ok())
        .map(str::to_owned);

    let mut resp = if req.method() == Method::OPTIONS {
        StatusCode::NO_CONTENT.into_response()
    } else {
        next.run(req).await
    };

    if let Some(o) = origin.as_deref() {
        if let Ok(v) = HeaderValue::from_str(o) {
            let h = resp.headers_mut();
            h.insert(header::ACCESS_CONTROL_ALLOW_ORIGIN, v);
            h.insert(
                header::ACCESS_CONTROL_ALLOW_CREDENTIALS,
                HeaderValue::from_static("true"),
            );
            h.insert(
                header::ACCESS_CONTROL_ALLOW_METHODS,
                HeaderValue::from_static("GET, POST, PUT, DELETE, OPTIONS"),
            );
            h.insert(
                header::ACCESS_CONTROL_ALLOW_HEADERS,
                HeaderValue::from_static("content-type, x-oru-pair"),
            );
        }
    }
    resp
}

async fn lan_auth_gate(
    State(state): State<StudioState>,
    req: Request,
    next: Next,
) -> Response {
    if !state.lan.is_enabled() {
        return (StatusCode::SERVICE_UNAVAILABLE, "LAN access disabled").into_response();
    }

    // Never allow LAN clients to disable/toggle LAN or shut down the desktop host.
    if req.uri().path().starts_with("/api/lan/") || req.uri().path() == "/api/shutdown" {
        return (
            StatusCode::FORBIDDEN,
            "Host lifecycle and LAN controls can only be changed on the desktop host",
        )
            .into_response();
    }

    // Cross-origin sync: the peer device sends the pairing token as a header.
    // A SameSite=Lax cookie is never attached to a request made from another
    // origin, so the cookie path alone would make LAN sync impossible.
    if let Some(tok) = req.headers().get("x-oru-pair").and_then(|v| v.to_str().ok()) {
        if state.lan.validate_pair_token(tok) {
            return next.run(req).await;
        }
        return (StatusCode::FORBIDDEN, "invalid pairing token").into_response();
    }

    // Check pairing query parameter (?pair=<token>)
    if let Some(query) = req.uri().query() {
        for part in query.split('&') {
            if let Some(tok) = part.strip_prefix("pair=") {
                if let Some(session) = state.lan.exchange_pair_token(tok) {
                    let mut resp = Redirect::to("/").into_response();
                    let cookie = format!("oru_lan_sess={session}; Path=/; HttpOnly; SameSite=Lax");
                    if let Ok(val) = HeaderValue::from_str(&cookie) {
                        resp.headers_mut().insert(header::SET_COOKIE, val);
                    }
                    return resp;
                }
            }
        }
    }

    // Verify HttpOnly session cookie
    if let Some(cookie_hdr) = req.headers().get(header::COOKIE).and_then(|v| v.to_str().ok()) {
        for pair in cookie_hdr.split(';') {
            if let Some(sess) = pair.trim().strip_prefix("oru_lan_sess=") {
                if state.lan.is_valid_session(sess) {
                    return next.run(req).await;
                }
            }
        }
    }

    (
        StatusCode::UNAUTHORIZED,
        "Oru Studio Mobile LAN Access requires the pairing URL from your desktop Studio.",
    )
        .into_response()
}

async fn serve_html() -> impl IntoResponse {
    ([(header::CONTENT_TYPE, "text/html; charset=utf-8")], STUDIO_HTML)
}

async fn serve_favicon() -> impl IntoResponse {
    (
        [(header::CONTENT_TYPE, "image/png")],
        axum::body::Bytes::from_static(STUDIO_FAVICON),
    )
}

async fn serve_logo() -> impl IntoResponse {
    (
        [(header::CONTENT_TYPE, "image/png")],
        axum::body::Bytes::from_static(STUDIO_LOGO),
    )
}

async fn serve_css() -> impl IntoResponse {
    ([(header::CONTENT_TYPE, "text/css; charset=utf-8")], STUDIO_CSS)
}

async fn serve_style_layer(AxumPath(file): AxumPath<String>) -> Response {
    let body = match file.as_str() {
        "tokens.css" => STUDIO_CSS_TOKENS,
        "layout.css" => STUDIO_CSS_LAYOUT,
        "components.css" => STUDIO_CSS_COMPONENTS,
        "rich.css" => STUDIO_CSS_RICH,
        _ => return (StatusCode::NOT_FOUND, "not found").into_response(),
    };
    ([(header::CONTENT_TYPE, "text/css; charset=utf-8")], body).into_response()
}

async fn serve_js() -> impl IntoResponse {
    (
        [(header::CONTENT_TYPE, "application/javascript; charset=utf-8")],
        STUDIO_JS,
    )
}

async fn serve_js_module(AxumPath(file): AxumPath<String>) -> Response {
    let body = match file.as_str() {
        "api.js" => STUDIO_MOD_API,
        "state.js" => STUDIO_MOD_STATE,
        "palette.js" => STUDIO_MOD_PALETTE,
        "inspector.js" => STUDIO_MOD_INSPECTOR,
        "textmaker.js" => STUDIO_MOD_TEXTMAKER,
        "stream.js" => STUDIO_MOD_STREAM,
        "views.js" => STUDIO_MOD_VIEWS,
        _ => return (StatusCode::NOT_FOUND, "not found").into_response(),
    };
    (
        [(header::CONTENT_TYPE, "application/javascript; charset=utf-8")],
        body,
    )
        .into_response()
}

async fn api_workspace_info(State(st): State<StudioState>) -> impl IntoResponse {
    Json(json!({
        "app": "oru-studio",
        "platform": std::env::consts::OS,
        "workspace_dir": st.workspace_dir.as_ref(),
        "version": env!("CARGO_PKG_VERSION"),
        "lan": st.lan.status(),
    }))
}

async fn api_heartbeat(State(st): State<StudioState>) -> impl IntoResponse {
    st.lifecycle.record_heartbeat();
    Json(json!({ "ok": true }))
}

async fn api_tab_closing(State(st): State<StudioState>) -> impl IntoResponse {
    st.lifecycle.record_tab_closing();
    StatusCode::NO_CONTENT
}

async fn api_shutdown(State(st): State<StudioState>) -> impl IntoResponse {
    st.lan.disable();
    if let Some(h) = st.lan_server_handle.write().await.take() {
        h.abort();
    }
    st.lifecycle.trigger_shutdown();
    Json(json!({ "ok": true }))
}

async fn api_list_books(State(st): State<StudioState>) -> Response {
    match list_books(&st.workspace_dir) {
        Ok(books) => (StatusCode::OK, Json(books)).into_response(),
        Err(e) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(json!({ "error": e.to_string() })),
        )
            .into_response(),
    }
}

#[derive(Deserialize)]
struct CreateBookBody {
    title: String,
    slug: Option<String>,
    author: Option<String>,
    default_locale: Option<String>,
}

async fn api_create_book(
    State(st): State<StudioState>,
    Json(body): Json<CreateBookBody>,
) -> Response {
    match create_book(
        &st.workspace_dir,
        &body.title,
        body.slug.as_deref(),
        body.author.as_deref(),
        body.default_locale.as_deref(),
    ) {
        Ok(book) => (StatusCode::CREATED, Json(book)).into_response(),
        Err(e) => (
            StatusCode::BAD_REQUEST,
            Json(json!({ "error": e.to_string() })),
        )
            .into_response(),
    }
}

async fn api_get_book(
    State(st): State<StudioState>,
    AxumPath(slug): AxumPath<String>,
) -> Response {
    match load_book(&st.workspace_dir, &slug) {
        Ok(book) => (StatusCode::OK, Json(book)).into_response(),
        Err(e) => (
            StatusCode::NOT_FOUND,
            Json(json!({ "error": e.to_string() })),
        )
            .into_response(),
    }
}

async fn api_book_summary(
    State(st): State<StudioState>,
    AxumPath(slug): AxumPath<String>,
) -> Response {
    let Ok(slug) = sanitize_slug(&slug) else {
        return (StatusCode::BAD_REQUEST, Json(json!({ "error": "invalid slug" }))).into_response();
    };
    match st.workspace_cache.book_summary(&st.workspace_dir, &slug).await {
        Ok(summary) => (StatusCode::OK, Json(summary)).into_response(),
        Err(e) => (
            StatusCode::NOT_FOUND,
            Json(json!({ "error": e.to_string() })),
        )
            .into_response(),
    }
}

async fn api_book_journal(
    State(st): State<StudioState>,
    AxumPath(slug): AxumPath<String>,
) -> Response {
    let Ok(slug) = sanitize_slug(&slug) else {
        return (StatusCode::BAD_REQUEST, Json(json!({ "error": "invalid slug" }))).into_response();
    };
    match st.workspace_cache.journal_items(&st.workspace_dir, &slug).await {
        Ok(items) => (StatusCode::OK, Json(json!({ "items": items }))).into_response(),
        Err(e) => (
            StatusCode::NOT_FOUND,
            Json(json!({ "error": e.to_string() })),
        )
            .into_response(),
    }
}

#[derive(Deserialize)]
struct EntryMessagesQuery {
    #[serde(default = "default_page_limit")]
    limit: usize,
    before: Option<String>,
    around: Option<String>,
    #[serde(default)]
    assets_only: bool,
}

fn default_page_limit() -> usize {
    60
}

async fn api_entry_messages_page(
    State(st): State<StudioState>,
    AxumPath((slug, entry)): AxumPath<(String, String)>,
    Query(q): Query<EntryMessagesQuery>,
) -> Response {
    let Ok(slug) = sanitize_slug(&slug) else {
        return (StatusCode::BAD_REQUEST, Json(json!({ "error": "invalid slug" }))).into_response();
    };
    let Ok(entry) = sanitize_slug(&entry) else {
        return (StatusCode::BAD_REQUEST, Json(json!({ "error": "invalid entry" }))).into_response();
    };
    match st
        .workspace_cache
        .entry_messages_page(
            &st.workspace_dir,
            &slug,
            &entry,
            q.limit,
            q.before.as_deref(),
            q.around.as_deref(),
            q.assets_only,
        )
        .await
    {
        Ok(page) => (StatusCode::OK, Json(page)).into_response(),
        Err(e) => (
            StatusCode::NOT_FOUND,
            Json(json!({ "error": e.to_string() })),
        )
            .into_response(),
    }
}

#[derive(Deserialize)]
struct MediaPageQuery {
    kind: Option<String>,
    #[serde(default)]
    offset: usize,
    #[serde(default = "default_page_limit")]
    limit: usize,
}

async fn api_list_media_page(
    State(st): State<StudioState>,
    AxumPath(slug): AxumPath<String>,
    Query(q): Query<MediaPageQuery>,
) -> Response {
    let Ok(slug) = sanitize_slug(&slug) else {
        return (StatusCode::BAD_REQUEST, Json(json!({ "error": "invalid slug" }))).into_response();
    };
    match st
        .workspace_cache
        .media_page(&st.workspace_dir, &slug, q.kind.as_deref(), q.offset, q.limit)
        .await
    {
        Ok(page) => (StatusCode::OK, Json(page)).into_response(),
        Err(e) => (
            StatusCode::NOT_FOUND,
            Json(json!({ "error": e.to_string() })),
        )
            .into_response(),
    }
}

async fn api_save_meta(
    State(st): State<StudioState>,
    AxumPath(slug): AxumPath<String>,
    Json(mut meta): Json<StudioBookMeta>,
) -> Response {
    meta.slug = slug.clone();
    match save_book_meta(&st.workspace_dir, &meta) {
        Ok(()) => {
            st.workspace_cache.invalidate_book(&slug).await;
            (StatusCode::OK, Json(json!({ "ok": true }))).into_response()
        }
        Err(e) => (
            StatusCode::BAD_REQUEST,
            Json(json!({ "error": e.to_string() })),
        )
            .into_response(),
    }
}

async fn api_save_entry(
    State(st): State<StudioState>,
    AxumPath(slug): AxumPath<String>,
    Json(entry): Json<EntryDoc>,
) -> Response {
    match save_entry(&st.workspace_dir, &slug, &entry) {
        Ok(saved) => {
            st.workspace_cache
                .upsert_entry(&st.workspace_dir, &slug, saved.clone())
                .await;
            (StatusCode::OK, Json(saved)).into_response()
        }
        Err(e) => (
            StatusCode::BAD_REQUEST,
            Json(json!({ "error": e.to_string() })),
        )
            .into_response(),
    }
}

async fn api_delete_entry(
    State(st): State<StudioState>,
    AxumPath((slug, entry)): AxumPath<(String, String)>,
) -> Response {
    match delete_entry(&st.workspace_dir, &slug, &entry) {
        Ok(()) => {
            st.workspace_cache.invalidate_book(&slug).await;
            (StatusCode::OK, Json(json!({ "ok": true }))).into_response()
        }
        Err(e) => (
            StatusCode::BAD_REQUEST,
            Json(json!({ "error": e.to_string() })),
        )
            .into_response(),
    }
}

async fn api_toggle_pin(
    State(st): State<StudioState>,
    AxumPath((slug, entry)): AxumPath<(String, String)>,
) -> Response {
    match toggle_entry_pin(&st.workspace_dir, &slug, &entry) {
        Ok(doc) => {
            st.workspace_cache
                .upsert_entry(&st.workspace_dir, &slug, doc.clone())
                .await;
            (StatusCode::OK, Json(doc)).into_response()
        }
        Err(e) => (
            StatusCode::BAD_REQUEST,
            Json(json!({ "error": e.to_string() })),
        )
            .into_response(),
    }
}

async fn api_update_entry_meta(
    State(st): State<StudioState>,
    AxumPath((slug, entry)): AxumPath<(String, String)>,
    Json(patch): Json<EntryMetaPatch>,
) -> Response {
    match update_entry_meta(&st.workspace_dir, &slug, &entry, patch) {
        Ok(doc) => {
            st.workspace_cache
                .upsert_entry(&st.workspace_dir, &slug, doc.clone())
                .await;
            (StatusCode::OK, Json(doc)).into_response()
        }
        Err(e) => (
            StatusCode::BAD_REQUEST,
            Json(json!({ "error": e.to_string() })),
        )
            .into_response(),
    }
}

async fn api_backlinks(
    State(st): State<StudioState>,
    AxumPath(slug): AxumPath<String>,
) -> Response {
    let Ok(slug) = sanitize_slug(&slug) else {
        return (StatusCode::BAD_REQUEST, Json(json!({ "error": "invalid slug" }))).into_response();
    };
    match st.workspace_cache.backlinks(&st.workspace_dir, &slug).await {
        Ok(map) => (StatusCode::OK, Json(map)).into_response(),
        Err(e) => (
            StatusCode::NOT_FOUND,
            Json(json!({ "error": e.to_string() })),
        )
            .into_response(),
    }
}

#[derive(Deserialize)]
struct SearchQuery {
    q: String,
}

async fn api_search_book(
    State(st): State<StudioState>,
    AxumPath(slug): AxumPath<String>,
    Query(query): Query<SearchQuery>,
) -> Response {
    let Ok(slug) = sanitize_slug(&slug) else {
        return (StatusCode::BAD_REQUEST, Json(json!({ "error": "invalid slug" }))).into_response();
    };
    match st
        .workspace_cache
        .search(&st.workspace_dir, &slug, &query.q)
        .await
    {
        Ok(hits) => (StatusCode::OK, Json(hits)).into_response(),
        Err(e) => (
            StatusCode::NOT_FOUND,
            Json(json!({ "error": e.to_string() })),
        )
            .into_response(),
    }
}

#[derive(Deserialize)]
struct AppendMessageBody {
    #[serde(default = "default_text_kind")]
    kind: String,
    #[serde(default)]
    body: String,
    media_url: Option<String>,
    media_name: Option<String>,
    #[serde(default)]
    reply_to: Option<String>,
    #[serde(default)]
    audio_duration_ms: Option<u64>,
    #[serde(default)]
    attachments: Vec<MessageAttachment>,
    /// Optional RFC 3339 stamp: in the past the note is backdated into history,
    /// in the future it is queued as upcoming.
    #[serde(default)]
    custom_timestamp: Option<String>,
}

fn default_text_kind() -> String {
    "text".to_string()
}

async fn api_append_message(
    State(st): State<StudioState>,
    AxumPath((slug, entry)): AxumPath<(String, String)>,
    Json(req): Json<AppendMessageBody>,
) -> Response {
    match append_message_rich(
        &st.workspace_dir,
        &slug,
        &entry,
        req.kind,
        req.body,
        req.media_url,
        req.media_name,
        req.reply_to,
        req.audio_duration_ms,
        req.attachments,
        req.custom_timestamp,
    ) {
        Ok(doc) => {
            st.workspace_cache
                .upsert_entry(&st.workspace_dir, &slug, doc.clone())
                .await;
            (StatusCode::CREATED, Json(doc)).into_response()
        }
        Err(e) => (
            StatusCode::BAD_REQUEST,
            Json(json!({ "error": e.to_string() })),
        )
            .into_response(),
    }
}

async fn api_toggle_message_pin(
    State(st): State<StudioState>,
    AxumPath((slug, entry, msg_id)): AxumPath<(String, String, String)>,
) -> Response {
    match toggle_message_pin(&st.workspace_dir, &slug, &entry, &msg_id) {
        Ok(doc) => {
            st.workspace_cache
                .upsert_entry(&st.workspace_dir, &slug, doc.clone())
                .await;
            (StatusCode::OK, Json(doc)).into_response()
        }
        Err(e) => (
            StatusCode::BAD_REQUEST,
            Json(json!({ "error": e.to_string() })),
        )
            .into_response(),
    }
}

async fn api_toggle_message_star(
    State(st): State<StudioState>,
    AxumPath((slug, entry, msg_id)): AxumPath<(String, String, String)>,
) -> Response {
    match toggle_message_star(&st.workspace_dir, &slug, &entry, &msg_id) {
        Ok(doc) => {
            st.workspace_cache
                .upsert_entry(&st.workspace_dir, &slug, doc.clone())
                .await;
            (StatusCode::OK, Json(doc)).into_response()
        }
        Err(e) => (
            StatusCode::BAD_REQUEST,
            Json(json!({ "error": e.to_string() })),
        )
            .into_response(),
    }
}

#[derive(Deserialize)]
struct MoveMessageBody {
    target_entry: String,
}

async fn api_move_message(
    State(st): State<StudioState>,
    AxumPath((slug, entry, msg_id)): AxumPath<(String, String, String)>,
    Json(req): Json<MoveMessageBody>,
) -> Response {
    match move_message_to_entry(&st.workspace_dir, &slug, &entry, &msg_id, &req.target_entry) {
        Ok((from_doc, to_doc)) => {
            st.workspace_cache
                .upsert_entry(&st.workspace_dir, &slug, from_doc.clone())
                .await;
            st.workspace_cache
                .upsert_entry(&st.workspace_dir, &slug, to_doc.clone())
                .await;
            (
                StatusCode::OK,
                Json(json!({ "from": from_doc, "to": to_doc })),
            )
                .into_response()
        }
        Err(e) => (
            StatusCode::BAD_REQUEST,
            Json(json!({ "error": e.to_string() })),
        )
            .into_response(),
    }
}

#[derive(Deserialize)]
struct SetTimestampBody {
    /// RFC 3339 moment to move the note to (past = backdate, future = reschedule).
    timestamp: Option<String>,
    /// Deliver an already-queued note immediately instead.
    #[serde(default)]
    send_now: bool,
}

/// Backdates or reschedules one note, or pushes a queued note live right now.
async fn api_set_message_timestamp(
    State(st): State<StudioState>,
    AxumPath((slug, entry, msg_id)): AxumPath<(String, String, String)>,
    Json(req): Json<SetTimestampBody>,
) -> Response {
    match set_message_timestamp(
        &st.workspace_dir,
        &slug,
        &entry,
        &msg_id,
        req.timestamp,
        req.send_now,
    ) {
        Ok(doc) => {
            st.workspace_cache
                .upsert_entry(&st.workspace_dir, &slug, doc.clone())
                .await;
            (StatusCode::OK, Json(doc)).into_response()
        }
        Err(e) => (
            StatusCode::BAD_REQUEST,
            Json(json!({ "error": e.to_string() })),
        )
            .into_response(),
    }
}

#[derive(Deserialize)]
struct UpdateMessageBody {
    body: String,
}

async fn api_update_message(
    State(st): State<StudioState>,
    AxumPath((slug, entry, msg_id)): AxumPath<(String, String, String)>,
    Json(req): Json<UpdateMessageBody>,
) -> Response {
    match update_message(&st.workspace_dir, &slug, &entry, &msg_id, req.body) {
        Ok(doc) => {
            st.workspace_cache
                .upsert_entry(&st.workspace_dir, &slug, doc.clone())
                .await;
            (StatusCode::OK, Json(doc)).into_response()
        }
        Err(e) => (
            StatusCode::BAD_REQUEST,
            Json(json!({ "error": e.to_string() })),
        )
            .into_response(),
    }
}

async fn api_delete_message(
    State(st): State<StudioState>,
    AxumPath((slug, entry, msg_id)): AxumPath<(String, String, String)>,
) -> Response {
    match delete_message(&st.workspace_dir, &slug, &entry, &msg_id) {
        Ok(doc) => {
            st.workspace_cache
                .upsert_entry(&st.workspace_dir, &slug, doc.clone())
                .await;
            (StatusCode::OK, Json(doc)).into_response()
        }
        Err(e) => (
            StatusCode::BAD_REQUEST,
            Json(json!({ "error": e.to_string() })),
        )
            .into_response(),
    }
}

#[derive(Deserialize)]
struct AiExportQuery {
    entry: Option<String>,
}

async fn api_ai_export(
    State(st): State<StudioState>,
    AxumPath(slug): AxumPath<String>,
    Query(q): Query<AiExportQuery>,
) -> Response {
    match load_book(&st.workspace_dir, &slug) {
        Ok(book) => {
            let md = export_ai_context(&book, q.entry.as_deref());
            ([(header::CONTENT_TYPE, "text/markdown; charset=utf-8")], md).into_response()
        }
        Err(e) => (
            StatusCode::NOT_FOUND,
            Json(json!({ "error": e.to_string() })),
        )
            .into_response(),
    }
}

#[derive(Deserialize)]
struct RenderPreviewItem {
    id: String,
    body: String,
}

#[derive(Deserialize)]
struct RenderPreviewReq {
    #[serde(default)]
    body: Option<String>,
    #[serde(default)]
    items: Vec<RenderPreviewItem>,
}

async fn api_render_preview(
    State(st): State<StudioState>,
    AxumPath(slug): AxumPath<String>,
    Json(req): Json<RenderPreviewReq>,
) -> Response {
    let Ok(slug) = sanitize_slug(&slug) else {
        return (StatusCode::BAD_REQUEST, Json(json!({ "error": "invalid slug" }))).into_response();
    };
    let pairs: Vec<(String, String)> = req
        .items
        .into_iter()
        .map(|i| (i.id, i.body))
        .collect();
    match st
        .workspace_cache
        .render_preview_batch(&st.workspace_dir, &slug, req.body.as_deref(), &pairs)
        .await
    {
        Ok((html, rendered_items)) => (
            StatusCode::OK,
            Json(json!({
                "html": html,
                "items": rendered_items,
            })),
        )
            .into_response(),
        Err(e) => (
            StatusCode::NOT_FOUND,
            Json(json!({ "error": e.to_string() })),
        )
            .into_response(),
    }
}

#[derive(Deserialize)]
struct UploadMediaBody {
    filename: String,
    bytes_base64: String,
}

async fn api_upload_media(
    State(st): State<StudioState>,
    AxumPath(slug): AxumPath<String>,
    Json(body): Json<UploadMediaBody>,
) -> Response {
    let bytes = match base64::engine::general_purpose::STANDARD.decode(&body.bytes_base64) {
        Ok(b) => b,
        Err(e) => {
            return (
                StatusCode::BAD_REQUEST,
                Json(json!({ "error": format!("invalid base64: {e}") })),
            )
                .into_response()
        }
    };
    match save_media(&st.workspace_dir, &slug, &body.filename, &bytes) {
        Ok(item) => {
            st.workspace_cache.refresh_media(&st.workspace_dir, &slug).await;
            (StatusCode::CREATED, Json(item)).into_response()
        }
        Err(e) => (
            StatusCode::BAD_REQUEST,
            Json(json!({ "error": e.to_string() })),
        )
            .into_response(),
    }
}

async fn api_delete_media(
    State(st): State<StudioState>,
    AxumPath((slug, filename)): AxumPath<(String, String)>,
) -> Response {
    match delete_media(&st.workspace_dir, &slug, &filename) {
        Ok(()) => {
            st.workspace_cache.refresh_media(&st.workspace_dir, &slug).await;
            (StatusCode::OK, Json(json!({ "ok": true }))).into_response()
        }
        Err(e) => (
            StatusCode::BAD_REQUEST,
            Json(json!({ "error": e.to_string() })),
        )
            .into_response(),
    }
}

/// Opens a locally stored media file (video, PDF, archive) directly in the host OS's native
/// application (VLC/MPV/Okular/Finder/Explorer) for zero-overhead desktop playback.
async fn api_open_media_external(
    State(st): State<StudioState>,
    AxumPath((slug, filename)): AxumPath<(String, String)>,
) -> Response {
    let Ok(slug) = sanitize_slug(&slug) else {
        return (StatusCode::BAD_REQUEST, Json(json!({ "error": "invalid slug" }))).into_response();
    };
    let Ok(file) = sanitize_media_filename(&filename) else {
        return (StatusCode::BAD_REQUEST, Json(json!({ "error": "invalid filename" }))).into_response();
    };
    let path = st.workspace_dir.join(&slug).join("public/media").join(&file);
    if !path.is_file() {
        return (StatusCode::NOT_FOUND, Json(json!({ "error": "media not found" }))).into_response();
    }
    open_browser(&path.to_string_lossy());
    (StatusCode::OK, Json(json!({ "ok": true }))).into_response()
}

#[derive(Deserialize, Default)]
struct MediaServeQuery {
    #[serde(default)]
    thumb: Option<u8>,
    #[serde(default)]
    w: Option<u32>,
}

/// Zero-buffer async media streamer with HTTP `Range` (`206 Partial Content`), `ETag` / `304`,
/// `Accept-Ranges: bytes`, magic-byte MIME sniffing, and optional cached thumbnails (`?thumb=1&w=480`).
async fn serve_raw_media(
    State(st): State<StudioState>,
    AxumPath((slug, filename)): AxumPath<(String, String)>,
    Query(q): Query<MediaServeQuery>,
    method: Method,
    headers: HeaderMap,
) -> Response {
    let Ok(slug) = sanitize_slug(&slug) else {
        return (StatusCode::BAD_REQUEST, "invalid slug").into_response();
    };
    let Ok(file) = sanitize_media_filename(&filename) else {
        return (StatusCode::BAD_REQUEST, "invalid filename").into_response();
    };
    let book_dir = st.workspace_dir.join(&slug);
    let mut path = book_dir.join("public/media").join(&file);
    let Ok(mut fh) = tokio::fs::File::open(&path).await else {
        return (StatusCode::NOT_FOUND, "media not found").into_response();
    };
    let Ok(mut meta) = fh.metadata().await else {
        return (StatusCode::NOT_FOUND, "media not found").into_response();
    };

    let mut mime = oru_format::mime_for_path(&file);
    if mime == "application/octet-stream" && meta.len() > 0 {
        let mut probe = [0u8; 16];
        if let Ok(n) = fh.read(&mut probe).await {
            if let Some(sniffed) = oru_format::sniff_media_mime(&probe[..n]) {
                mime = sniffed;
            }
        }
        let _ = fh.seek(std::io::SeekFrom::Start(0)).await;
    }

    // Optional cached thumbnail / video poster (`?thumb=1&w=480`)
    if q.thumb == Some(1) {
        let is_video = mime.starts_with("video/");
        let is_image = mime.starts_with("image/") && mime != "image/svg+xml";
        if is_video || is_image {
            let width = q.w.unwrap_or(480);
            if let Some(thumb_path) =
                cache::get_or_generate_thumb(&book_dir, &path, &file, width, is_video, &st.thumb_sem)
                    .await
            {
                if let Ok(tfh) = tokio::fs::File::open(&thumb_path).await {
                    if let Ok(tmeta) = tfh.metadata().await {
                        path = thumb_path;
                        fh = tfh;
                        meta = tmeta;
                        mime = "image/jpeg";
                    }
                }
            } else if is_video {
                return (StatusCode::NOT_FOUND, "video poster unavailable").into_response();
            }
        }
    }

    let _ = &path;
    let total_size = meta.len();
    let mtime_secs = meta
        .modified()
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let etag = format!("\"{total_size}-{mtime_secs}\"");

    let mut base_headers = HeaderMap::new();
    base_headers.insert(header::CONTENT_TYPE, HeaderValue::from_static(mime));
    base_headers.insert(header::ACCEPT_RANGES, HeaderValue::from_static("bytes"));
    base_headers.insert(
        header::CACHE_CONTROL,
        HeaderValue::from_static("private, max-age=86400"),
    );
    if let Ok(ev) = HeaderValue::from_str(&etag) {
        base_headers.insert(header::ETAG, ev);
    }
    base_headers.insert(
        header::X_CONTENT_TYPE_OPTIONS,
        HeaderValue::from_static("nosniff"),
    );

    if headers
        .get(header::IF_NONE_MATCH)
        .and_then(|v| v.to_str().ok())
        .is_some_and(|v| v.trim() == etag)
    {
        return (StatusCode::NOT_MODIFIED, base_headers, axum::body::Body::empty()).into_response();
    }

    if method == Method::HEAD {
        if let Ok(v) = HeaderValue::from_str(&total_size.to_string()) {
            base_headers.insert(header::CONTENT_LENGTH, v);
        }
        return (StatusCode::OK, base_headers, axum::body::Body::empty()).into_response();
    }

    if let Some(range_val) = headers.get(header::RANGE).and_then(|v| v.to_str().ok()) {
        if total_size == 0 {
            return (StatusCode::RANGE_NOT_SATISFIABLE, "empty media").into_response();
        }
        let Ok((start, end)) = parse_http_range_header(range_val, total_size) else {
            return (StatusCode::RANGE_NOT_SATISFIABLE, "invalid range").into_response();
        };
        let slice_len = end - start + 1;
        let Ok(stream) = cache::FileRangeStream::open_slice(fh, start, slice_len).await else {
            return (StatusCode::INTERNAL_SERVER_ERROR, "seek failed").into_response();
        };
        base_headers.insert(
            header::CONTENT_RANGE,
            HeaderValue::from_str(&format!("bytes {start}-{end}/{total_size}")).unwrap(),
        );
        if let Ok(v) = HeaderValue::from_str(&slice_len.to_string()) {
            base_headers.insert(header::CONTENT_LENGTH, v);
        }
        return (
            StatusCode::PARTIAL_CONTENT,
            base_headers,
            axum::body::Body::from_stream(stream),
        )
            .into_response();
    }

    let Ok(stream) = cache::FileRangeStream::open_slice(fh, 0, total_size).await else {
        return (StatusCode::INTERNAL_SERVER_ERROR, "stream failed").into_response();
    };
    if let Ok(v) = HeaderValue::from_str(&total_size.to_string()) {
        base_headers.insert(header::CONTENT_LENGTH, v);
    }
    (
        StatusCode::OK,
        base_headers,
        axum::body::Body::from_stream(stream),
    )
        .into_response()
}

async fn api_publish_book(
    State(st): State<StudioState>,
    AxumPath(slug): AxumPath<String>,
    Json(req): Json<PublishRequest>,
) -> Response {
    match export_and_publish(&st.workspace_dir, &slug, &req) {
        Ok(outcome) => (StatusCode::OK, Json(outcome)).into_response(),
        Err(e) => (
            StatusCode::BAD_REQUEST,
            Json(json!({ "error": e.to_string() })),
        )
            .into_response(),
    }
}

/// Builds the live `.oru` archive locally (without bumping edition or remote sync) so the
/// built-in `Oru-Viewer` pane streams the exact compiled `.oru` archive immediately!
async fn api_build_for_viewer(
    State(st): State<StudioState>,
    AxumPath(slug): AxumPath<String>,
) -> Response {
    let req = PublishRequest {
        mode: "instant".to_string(),
        single_html: false,
        sync_remote: false,
        changelog: None,
        include_upcoming: false,
    };
    match export_and_publish(&st.workspace_dir, &slug, &req) {
        Ok(outcome) => (
            StatusCode::OK,
            Json(json!({
                "ok": true,
                "entry": outcome.pack.audit.manifest.entry,
                "manifest": outcome.pack.audit.manifest,
                "sha256": outcome.pack.sha256,
                "size_bytes": outcome.pack.size_bytes,
            })),
        )
            .into_response(),
        Err(e) => (
            StatusCode::BAD_REQUEST,
            Json(json!({ "error": e.to_string() })),
        )
            .into_response(),
    }
}

async fn open_cached_oru(
    st: &StudioState,
    slug: &str,
) -> std::result::Result<(Arc<OruArchive>, u64), String> {
    let oru_path = st
        .workspace_dir
        .join(slug)
        .join("out")
        .join(format!("{slug}.oru"));
    let meta = tokio::fs::metadata(&oru_path)
        .await
        .map_err(|e| format!("book .oru not built yet: {e}"))?;
    let mtime = meta.modified().unwrap_or(UNIX_EPOCH);
    let size_bytes = meta.len();

    {
        let cache = st.archive_cache.read().await;
        if let Some(hit) = cache.get(slug) {
            if hit.mtime == mtime && hit.size_bytes == size_bytes {
                return Ok((hit.archive.clone(), size_bytes));
            }
        }
    }

    let path_for_open = oru_path.clone();
    let archive = tokio::task::spawn_blocking(move || OruArchive::open(&path_for_open))
        .await
        .map_err(|e| format!("archive task error: {e}"))?
        .map_err(|e| e.to_string())?;
    let arc = Arc::new(archive);

    let mut cache = st.archive_cache.write().await;
    cache.insert(
        slug.to_string(),
        CachedOruArchive {
            mtime,
            size_bytes,
            archive: arc.clone(),
        },
    );
    Ok((arc, size_bytes))
}

async fn api_viewer_info(
    State(st): State<StudioState>,
    AxumPath(slug): AxumPath<String>,
) -> Response {
    let Ok(slug) = sanitize_slug(&slug) else {
        return (StatusCode::BAD_REQUEST, "invalid slug").into_response();
    };
    match open_cached_oru(&st, &slug).await {
        Ok((arc, size_bytes)) => (
            StatusCode::OK,
            Json(json!({
                "ok": true,
                "entry": arc.manifest().entry,
                "manifest": arc.manifest(),
                "size_bytes": size_bytes,
            })),
        )
            .into_response(),
        Err(e) => (StatusCode::NOT_FOUND, Json(json!({ "error": e }))).into_response(),
    }
}

async fn api_viewer_manifest(
    State(st): State<StudioState>,
    AxumPath(slug): AxumPath<String>,
) -> Response {
    let Ok(slug) = sanitize_slug(&slug) else {
        return (StatusCode::BAD_REQUEST, "invalid slug").into_response();
    };
    match open_cached_oru(&st, &slug).await {
        Ok((arc, _)) => (StatusCode::OK, Json(arc.manifest().clone())).into_response(),
        Err(e) => (StatusCode::NOT_FOUND, Json(json!({ "error": e }))).into_response(),
    }
}

async fn api_viewer_get_kv(
    State(st): State<StudioState>,
    AxumPath((slug, key)): AxumPath<(String, String)>,
) -> impl IntoResponse {
    let g = st.viewer_kv.read().await;
    let val = g.get(&slug).and_then(|m| m.get(&key)).cloned();
    Json(json!({ "value": val }))
}

#[derive(Deserialize)]
struct KvVal {
    value: serde_json::Value,
}

async fn api_viewer_set_kv(
    State(st): State<StudioState>,
    AxumPath((slug, key)): AxumPath<(String, String)>,
    Json(body): Json<KvVal>,
) -> impl IntoResponse {
    let mut g = st.viewer_kv.write().await;
    g.entry(slug).or_default().insert(key, body.value);
    Json(json!({ "ok": true }))
}

async fn api_viewer_delete_kv(
    State(st): State<StudioState>,
    AxumPath((slug, key)): AxumPath<(String, String)>,
) -> impl IntoResponse {
    let mut g = st.viewer_kv.write().await;
    if let Some(m) = g.get_mut(&slug) {
        m.remove(&key);
    }
    Json(json!({ "ok": true }))
}

/// Built-in Oru Viewer zero-extract `.oru` streamer (`HTTP 206` Range + strict CSP + `window.oru` bridge).
async fn serve_built_oru_entry(
    State(st): State<StudioState>,
    AxumPath((slug, req_path)): AxumPath<(String, String)>,
    headers: HeaderMap,
) -> Response {
    const MAX_RANGE_CHUNK: u64 = 2 * 1024 * 1024;

    let Ok(slug) = sanitize_slug(&slug) else {
        return (StatusCode::BAD_REQUEST, "invalid slug").into_response();
    };
    let Ok((archive, _)) = open_cached_oru(&st, &slug).await else {
        return (StatusCode::NOT_FOUND, "book .oru not built yet").into_response();
    };

    let lookup_path = if archive.manifest().cover.as_deref() == Some(req_path.as_str()) {
        req_path.clone()
    } else {
        match resolve_site_path(&req_path) {
            Ok(p) => p,
            Err(_) => return (StatusCode::BAD_REQUEST, "unsafe path").into_response(),
        }
    };

    let Some(meta) = archive.lookup(&lookup_path).cloned() else {
        return (StatusCode::NOT_FOUND, "entry not found inside .oru").into_response();
    };

    if let Some(range_val) = headers.get(header::RANGE).and_then(|v| v.to_str().ok()) {
        if let Ok((start, mut end)) = parse_http_range_header(range_val, meta.uncompressed_size) {
            let max_end = start.saturating_add(MAX_RANGE_CHUNK.saturating_sub(1));
            if end > max_end {
                end = max_end;
            }
            let arc = archive.clone();
            let p = meta.path.clone();
            let slice_res =
                tokio::task::spawn_blocking(move || arc.read_range(&p, start, Some(end))).await;
            if let Ok(Ok(slice)) = slice_res {
                let mut h = HeaderMap::new();
                h.insert(header::CONTENT_TYPE, HeaderValue::from_static(slice.mime_type));
                h.insert(header::ACCEPT_RANGES, HeaderValue::from_static("bytes"));
                h.insert(
                    header::CACHE_CONTROL,
                    HeaderValue::from_static("private, max-age=300"),
                );
                h.insert(
                    header::CONTENT_RANGE,
                    HeaderValue::from_str(&format!(
                        "bytes {}-{}/{}",
                        slice.start, slice.end_inclusive, slice.total_size
                    ))
                    .unwrap(),
                );
                if let Ok(v) = HeaderValue::from_str(&slice.bytes.len().to_string()) {
                    h.insert(header::CONTENT_LENGTH, v);
                }
                h.insert(header::X_CONTENT_TYPE_OPTIONS, HeaderValue::from_static("nosniff"));
                return (StatusCode::PARTIAL_CONTENT, h, slice.bytes).into_response();
            }
        }
        return (StatusCode::RANGE_NOT_SATISFIABLE, "invalid range").into_response();
    }

    let arc = archive.clone();
    let p = meta.path.clone();
    let Ok(Ok(payload)) = tokio::task::spawn_blocking(move || arc.read_entry(&p)).await else {
        return (StatusCode::INTERNAL_SERVER_ERROR, "archive read error").into_response();
    };

    let mut h = HeaderMap::new();
    h.insert(header::CONTENT_TYPE, HeaderValue::from_static(payload.mime_type));
    h.insert(header::ACCEPT_RANGES, HeaderValue::from_static("bytes"));
    h.insert(
        header::CACHE_CONTROL,
        HeaderValue::from_static("private, max-age=300"),
    );
    h.insert(header::X_CONTENT_TYPE_OPTIONS, HeaderValue::from_static("nosniff"));

    if payload.mime_type.starts_with("text/html") {
        let csp = build_book_csp(archive.manifest(), true);
        if let Ok(val) = HeaderValue::from_str(&csp) {
            h.insert(header::CONTENT_SECURITY_POLICY, val);
        }
        let html = inject_guest_bridge_html(
            &String::from_utf8_lossy(&payload.bytes),
            "system",
            false,
            100,
        );
        return (StatusCode::OK, h, html).into_response();
    }

    if let Ok(v) = HeaderValue::from_str(&payload.bytes.len().to_string()) {
        h.insert(header::CONTENT_LENGTH, v);
    }
    (StatusCode::OK, h, payload.bytes).into_response()
}

// ── Incremental LAN sync ────────────────────────────────────────────────────────

async fn sync_err(e: impl std::fmt::Display) -> Response {
    (
        StatusCode::BAD_REQUEST,
        Json(json!({ "error": e.to_string() })),
    )
        .into_response()
}

/// Content-addressed inventory of everything worth syncing on this host.
async fn api_sync_manifest(State(st): State<StudioState>) -> Response {
    match sync::build_manifest(&st.workspace_dir) {
        Ok(m) => (StatusCode::OK, Json(m)).into_response(),
        Err(e) => sync_err(e).await,
    }
}

#[derive(Deserialize)]
struct SyncFilePath {
    path: String,
}

async fn api_sync_file(
    State(st): State<StudioState>,
    Query(q): Query<SyncFilePath>,
) -> Response {
    let path = match sync::resolve_in_workspace(&st.workspace_dir, &q.path) {
        Ok(p) => p,
        Err(e) => return sync_err(e).await,
    };
    match std::fs::read(&path) {
        Ok(bytes) => (
            [(header::CONTENT_TYPE, "application/octet-stream")],
            axum::body::Bytes::from(bytes),
        )
            .into_response(),
        Err(e) => sync_err(e).await,
    }
}

/// Receives one file from the peer after verifying its hash.
async fn api_sync_apply(State(st): State<StudioState>, Json(req): Json<sync::SyncApply>) -> Response {
    match sync::apply(&st.workspace_dir, &req) {
        Ok(()) => (StatusCode::OK, Json(json!({ "ok": true }))).into_response(),
        Err(e) => sync_err(e).await,
    }
}

#[derive(Deserialize)]
struct SyncPlanBody {
    remote: sync::SyncManifest,
}

/// Minimal transfer list: only files that changed on exactly one side.
async fn api_sync_plan(State(st): State<StudioState>, Json(req): Json<SyncPlanBody>) -> Response {
    match sync::plan(&st.workspace_dir, &req.remote) {
        Ok(p) => (StatusCode::OK, Json(p)).into_response(),
        Err(e) => sync_err(e).await,
    }
}

async fn api_sync_commit(State(st): State<StudioState>, Json(req): Json<sync::SyncCommit>) -> Response {
    match sync::commit(&st.workspace_dir, &req) {
        Ok(n) => (StatusCode::OK, Json(json!({ "ok": true, "recorded": n }))).into_response(),
        Err(e) => sync_err(e).await,
    }
}

/// Pairing QR for the desktop side of a sync (the URL a phone scans).
async fn api_sync_pair_qr(State(st): State<StudioState>) -> Response {
    let Some(url) = st.lan.status().pair_url else {
        return (
            StatusCode::CONFLICT,
            Json(json!({ "error": "enable Mobile LAN first" })),
        )
            .into_response();
    };
    match sync::qr_svg(&url) {
        Some(svg) => (
            [(header::CONTENT_TYPE, "image/svg+xml; charset=utf-8")],
            svg,
        )
            .into_response(),
        None => sync_err("could not encode pairing QR").await,
    }
}

async fn api_lan_status(State(st): State<StudioState>) -> impl IntoResponse {
    Json(st.lan.status())
}

async fn api_lan_enable(State(st): State<StudioState>) -> Response {
    let mut status = st.lan.enable();
    let mut handle_guard = st.lan_server_handle.write().await;
    if handle_guard.is_none() {
        match bind_lan_with_fallback(status.port).await {
            Ok((listener, actual_port)) => {
                st.lan.set_bound_port(actual_port);
                status = st.lan.status();
                let lan_router = build_lan_router(st.clone());
                let jh = tokio::spawn(async move {
                    let _ = axum::serve(listener, lan_router).await;
                });
                *handle_guard = Some(jh.abort_handle());
            }
            Err(e) => {
                st.lan.disable();
                return (
                    StatusCode::INTERNAL_SERVER_ERROR,
                    Json(json!({ "error": format!("failed to bind LAN listener: {e}") })),
                )
                    .into_response();
            }
        }
    }
    (StatusCode::OK, Json(status)).into_response()
}

async fn api_lan_disable(State(st): State<StudioState>) -> impl IntoResponse {
    let status = st.lan.disable();
    let mut handle_guard = st.lan_server_handle.write().await;
    if let Some(h) = handle_guard.take() {
        h.abort();
    }
    Json(status)
}

/// Title and locale of the book created the first time Oru Studio is launched
/// against an empty managed workspace.
const STARTER_BOOK_TITLE: &str = "My Oru Diary";
const STARTER_BOOK_LOCALE: &str = "en";

/// Guarantee the managed workspace is usable the moment the app starts.
///
/// The empty state offers "Create First Topic", but a topic can only be saved
/// into a book — with zero books the button silently did nothing and the whole
/// app looked broken. Seeding a starter book (which `create_book` fills with
/// its welcome entry) removes that dead end entirely.
fn bootstrap_workspace(workspace_dir: &Path) {
    match list_books(workspace_dir) {
        Ok(books) if books.is_empty() => {
            match create_book(
                workspace_dir,
                STARTER_BOOK_TITLE,
                None,
                None,
                Some(STARTER_BOOK_LOCALE),
            ) {
                Ok(book) => println!(
                    "Created starter book \"{}\" ({})",
                    book.meta.title, book.meta.slug
                ),
                Err(e) => eprintln!("warning: could not create the starter book: {e}"),
            }
        }
        Ok(_) => {}
        Err(e) => eprintln!("warning: could not read workspace {}: {e}", workspace_dir.display()),
    }
}

pub fn run_cli() -> Result<(), Box<dyn std::error::Error>> {
    let cli = Cli::parse();
    let workspace_dir = cli.workspace.unwrap_or_else(|| {
        dirs::home_dir()
            .unwrap_or_else(|| PathBuf::from("."))
            .join("OruBooks")
    });
    std::fs::create_dir_all(&workspace_dir)?;

    let app_data_dir = dirs::data_local_dir()
        .unwrap_or_else(|| workspace_dir.clone())
        .join("oru-studio");
    let _ = std::fs::create_dir_all(&app_data_dir);

    let rt = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()?;

    let (listener, actual_port) = match rt.block_on(bind_loopback_or_detect_existing(cli.port))? {
        BindResult::ExistingStudio(existing_port) => {
            let url = format!("http://127.0.0.1:{existing_port}");
            println!("Oru Studio is already running at {url}");
            if !cli.no_browser {
                if cli.web {
                    open_browser(&url);
                } else {
                    match desktop_window::run_native_window(&url, "Oru Studio", &app_data_dir) {
                        NativeWindowOutcome::ClosedByUser => {}
                        NativeWindowOutcome::Unavailable(_) => open_browser(&url),
                    }
                }
            }
            return Ok(());
        }
        BindResult::Bound(listener, port) => (listener, port),
    };

    // Only once we own the instance: a second launch must not seed a book into
    // a workspace another running instance is already serving.
    bootstrap_workspace(&workspace_dir);

    let state = StudioState::new(workspace_dir.clone(), cli.lan_port);

    if cli.lan {
        rt.block_on(async {
            let _ = state.lan.enable();
            if let Ok((lan_listener, lan_port)) = bind_lan_with_fallback(cli.lan_port).await {
                state.lan.set_bound_port(lan_port);
                let lan_status = state.lan.status();
                let lan_router = build_lan_router(state.clone());
                let jh = tokio::spawn(async move {
                    let _ = axum::serve(lan_listener, lan_router).await;
                });
                *state.lan_server_handle.write().await = Some(jh.abort_handle());
                if let Some(url) = lan_status.pair_url {
                    println!("Mobile LAN Pairing URL: {url}");
                }
            }
        });
    }

    let url = format!("http://127.0.0.1:{actual_port}");
    println!("Oru Studio running at {url}");
    println!("Managed workspace: {}", workspace_dir.display());

    // Deliver queued notes the moment their scheduled time arrives.
    {
        let sched_dir = workspace_dir.clone();
        rt.spawn(async move {
            let mut ticker = tokio::time::interval(Duration::from_secs(30));
            ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
            loop {
                ticker.tick().await;
                match promote_due_messages(&sched_dir) {
                    Ok(0) => {}
                    Ok(n) => println!("Delivered {n} scheduled note(s)."),
                    Err(e) => eprintln!("warning: could not deliver scheduled notes: {e}"),
                }
            }
        });
    }

    let shutdown_state = state.clone();
    let server_state = state.clone();
    let server_handle = rt.spawn(async move {
        let _ = axum::serve(listener, build_app_router(server_state))
            .with_graceful_shutdown(async move {
                wait_for_shutdown_signal(shutdown_state).await;
            })
            .await;
    });

    // Default desktop launch: open a true standalone native OS window on the main thread!
    if !cli.no_browser && !cli.web {
        match desktop_window::run_native_window(&url, "Oru Studio", &app_data_dir) {
            NativeWindowOutcome::ClosedByUser => {
                println!("Oru Studio window closed — shutting down cleanly and releasing port {actual_port}.");
                state.lifecycle.trigger_shutdown();
                let _ = rt.block_on(server_handle);
                return Ok(());
            }
            NativeWindowOutcome::Unavailable(reason) => {
                eprintln!("Native desktop window unavailable ({reason}); opening in browser instead.");
                open_browser(&url);
            }
        }
    } else if cli.web && !cli.no_browser {
        open_browser(&url);
    }

    // Browser-mode auto-shutdown watchdog (active when not --no-browser and not --keep-alive).
    if !cli.no_browser && !cli.keep_alive {
        let watch_state = state.clone();
        rt.spawn(async move {
            let mut interval = tokio::time::interval(Duration::from_secs(2));
            loop {
                interval.tick().await;
                if watch_state.lan.is_enabled() {
                    continue;
                }
                if !watch_state.lifecycle.client_seen.load(Ordering::Relaxed) {
                    continue;
                }
                let now = now_ms();
                let last_hb = watch_state.lifecycle.last_heartbeat_ms.load(Ordering::Relaxed);
                let tab_closed = watch_state.lifecycle.tab_closing_ms.load(Ordering::Relaxed);

                let closed_and_idle = tab_closed > 0
                    && now.saturating_sub(tab_closed) >= 6_000
                    && now.saturating_sub(last_hb) >= 6_000;
                let heartbeat_expired = now.saturating_sub(last_hb) >= 20_000;

                if closed_and_idle || heartbeat_expired {
                    println!("All Oru Studio tabs closed — shutting down cleanly and releasing port {actual_port}.");
                    watch_state.lifecycle.trigger_shutdown();
                    break;
                }
            }
        });
    }

    let _ = rt.block_on(server_handle);
    Ok(())
}

// ── Embedded In-Process Runtime (Android JNI `liboru_studio.so`) ─────────────
//
// Android 10+ (API 29+) enforces SELinux W^X and denies `execve()` from writable
// app directories such as `filesDir`. Running the Axum loopback server in-process
// via `System.loadLibrary("oru_studio")` avoids subprocess execution altogether,
// survives backgrounding without hitting Phantom Process Killer, and boots in
// tens of milliseconds.

struct EmbeddedServer {
    port: u16,
    state: StudioState,
    runtime: tokio::runtime::Runtime,
}

static EMBEDDED_SERVER: OnceLock<Mutex<Option<EmbeddedServer>>> = OnceLock::new();

pub fn start_embedded_server(workspace_dir: PathBuf, preferred_port: u16) -> Result<u16, String> {
    let lock = EMBEDDED_SERVER.get_or_init(|| Mutex::new(None));
    let mut guard = lock
        .lock()
        .map_err(|_| "embedded server lock poisoned".to_string())?;
    if let Some(existing) = guard.as_ref() {
        return Ok(existing.port);
    }

    std::fs::create_dir_all(&workspace_dir).map_err(|e| {
        format!(
            "failed to create workspace directory {}: {e}",
            workspace_dir.display()
        )
    })?;

    let rt = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
        .map_err(|e| format!("failed to build async runtime: {e}"))?;

    let (listener, actual_port) = match rt
        .block_on(bind_loopback_or_detect_existing(preferred_port))
        .map_err(|e| format!("failed to bind loopback port {preferred_port}: {e}"))?
    {
        BindResult::ExistingStudio(existing_port) => return Ok(existing_port),
        BindResult::Bound(listener, port) => (listener, port),
    };

    bootstrap_workspace(&workspace_dir);

    let state = StudioState::new(workspace_dir.clone(), 3351);

    // Deliver queued scheduled notes on time while the app is open.
    {
        let sched_dir = workspace_dir.clone();
        let sched_state = state.clone();
        rt.spawn(async move {
            let mut ticker = tokio::time::interval(Duration::from_secs(30));
            ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
            loop {
                tokio::select! {
                    _ = sched_state.lifecycle.shutdown.notified() => break,
                    _ = ticker.tick() => {
                        let _ = promote_due_messages(&sched_dir);
                    }
                }
            }
        });
    }

    // Do NOT register OS signal handlers inside an Android JVM process; shut down
    // cleanly via `lifecycle.shutdown` when `stop_embedded_server()` is called.
    let shutdown_state = state.clone();
    let server_state = state.clone();
    rt.spawn(async move {
        let _ = axum::serve(listener, build_app_router(server_state))
            .with_graceful_shutdown(async move {
                shutdown_state.lifecycle.shutdown.notified().await;
                shutdown_state.lan.disable();
                if let Some(h) = shutdown_state.lan_server_handle.write().await.take() {
                    h.abort();
                }
            })
            .await;
    });

    *guard = Some(EmbeddedServer {
        port: actual_port,
        state,
        runtime: rt,
    });
    Ok(actual_port)
}

pub fn stop_embedded_server() {
    if let Some(lock) = EMBEDDED_SERVER.get() {
        if let Ok(mut guard) = lock.lock() {
            if let Some(srv) = guard.take() {
                srv.state.lifecycle.trigger_shutdown();
                srv.runtime.shutdown_timeout(Duration::from_secs(2));
            }
        }
    }
}

fn record_embedded_error(msg: &str) {
    eprintln!("oru-studio embedded startup error: {msg}");
    if let Some(err_path) = std::env::var_os("ORU_ERROR_LOG") {
        let _ = std::fs::write(err_path, msg);
    }
}

/// Android JNI entry point called by `net.seyalcraft.orustudio.MainActivity.nativeStartServer`.
///
/// The workspace path is supplied via `ORU_WORKSPACE_DIR` (set with `android.system.Os.setenv`)
/// so the FFI surface uses only primitive `jint` types with zero JNIEnv vtable coupling.
/// Returns the bound loopback port (`> 0`) on success or `-1` on failure (writing the diagnostic
/// message to `ORU_ERROR_LOG` when set).
#[no_mangle]
pub extern "C" fn Java_net_seyalcraft_orustudio_MainActivity_nativeStartServer(
    _env: *mut std::ffi::c_void,
    _class: *mut std::ffi::c_void,
    preferred_port: i32,
) -> i32 {
    let result = std::panic::catch_unwind(|| {
        let ws = std::env::var_os("ORU_WORKSPACE_DIR")
            .map(PathBuf::from)
            .ok_or_else(|| "ORU_WORKSPACE_DIR environment variable is not set".to_string())?;
        let port = u16::try_from(preferred_port).unwrap_or(3365);
        start_embedded_server(ws, port)
    });
    match result {
        Ok(Ok(port)) => i32::from(port),
        Ok(Err(err)) => {
            record_embedded_error(&err);
            -1
        }
        Err(_) => {
            record_embedded_error("Oru Studio runtime panicked during startup");
            -1
        }
    }
}

/// Android JNI entry point called by `net.seyalcraft.orustudio.MainActivity.nativeStopServer`.
#[no_mangle]
pub extern "C" fn Java_net_seyalcraft_orustudio_MainActivity_nativeStopServer(
    _env: *mut std::ffi::c_void,
    _class: *mut std::ffi::c_void,
) {
    let _ = std::panic::catch_unwind(stop_embedded_server);
}

enum BindResult {
    ExistingStudio(u16),
    Bound(tokio::net::TcpListener, u16),
}

async fn bind_loopback_or_detect_existing(
    preferred_port: u16,
) -> std::io::Result<BindResult> {
    let addr = SocketAddr::from(([127, 0, 0, 1], preferred_port));
    match tokio::net::TcpListener::bind(addr).await {
        Ok(l) => {
            let port = l.local_addr()?.port();
            Ok(BindResult::Bound(l, port))
        }
        Err(e) if e.kind() == std::io::ErrorKind::AddrInUse => {
            if is_oru_studio_running_on(preferred_port).await {
                return Ok(BindResult::ExistingStudio(preferred_port));
            }
            // Port is occupied by an unrelated program — pick the next free loopback port automatically!
            for offset in 1..=50u16 {
                if let Some(candidate) = preferred_port.checked_add(offset) {
                    if let Ok(l) =
                        tokio::net::TcpListener::bind(SocketAddr::from(([127, 0, 0, 1], candidate)))
                            .await
                    {
                        return Ok(BindResult::Bound(l, candidate));
                    }
                }
            }
            let l = tokio::net::TcpListener::bind(SocketAddr::from(([127, 0, 0, 1], 0))).await?;
            let port = l.local_addr()?.port();
            Ok(BindResult::Bound(l, port))
        }
        Err(e) => Err(e),
    }
}

async fn bind_lan_with_fallback(
    preferred_port: u16,
) -> std::io::Result<(tokio::net::TcpListener, u16)> {
    if let Ok(l) =
        tokio::net::TcpListener::bind(SocketAddr::from(([0, 0, 0, 0], preferred_port))).await
    {
        let p = l.local_addr()?.port();
        return Ok((l, p));
    }
    for offset in 1..=50u16 {
        if let Some(candidate) = preferred_port.checked_add(offset) {
            if let Ok(l) =
                tokio::net::TcpListener::bind(SocketAddr::from(([0, 0, 0, 0], candidate))).await
            {
                return Ok((l, candidate));
            }
        }
    }
    let l = tokio::net::TcpListener::bind(SocketAddr::from(([0, 0, 0, 0], 0))).await?;
    let p = l.local_addr()?.port();
    Ok((l, p))
}

/// Probes `127.0.0.1:<port>/api/workspace` with a short timeout to verify whether the process
/// holding the port is genuinely an active Oru Studio instance.
async fn is_oru_studio_running_on(port: u16) -> bool {
    let probe = async {
        let mut stream =
            tokio::net::TcpStream::connect(SocketAddr::from(([127, 0, 0, 1], port))).await.ok()?;
        let req = format!(
            "GET /api/workspace HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nConnection: close\r\n\r\n"
        );
        stream.write_all(req.as_bytes()).await.ok()?;
        let mut buf = vec![0u8; 2048];
        let n = stream.read(&mut buf).await.ok()?;
        let text = String::from_utf8_lossy(&buf[..n]);
        Some(text.contains("\"app\":\"oru-studio\"") || text.contains("\"app\": \"oru-studio\""))
    };
    tokio::time::timeout(Duration::from_millis(450), probe)
        .await
        .ok()
        .flatten()
        .unwrap_or(false)
}

async fn wait_for_shutdown_signal(state: StudioState) {
    let ctrl_c = async {
        let _ = tokio::signal::ctrl_c().await;
    };
    #[cfg(unix)]
    let terminate = async {
        if let Ok(mut sig) =
            tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())
        {
            sig.recv().await;
        } else {
            std::future::pending::<()>().await;
        }
    };
    #[cfg(not(unix))]
    let terminate = std::future::pending::<()>();

    tokio::select! {
        _ = state.lifecycle.shutdown.notified() => {}
        _ = ctrl_c => {}
        _ = terminate => {}
    }

    state.lan.disable();
    if let Some(h) = state.lan_server_handle.write().await.take() {
        h.abort();
    }
}

fn open_browser(url: &str) {
    #[cfg(target_os = "linux")]
    let _ = std::process::Command::new("xdg-open").arg(url).spawn();
    #[cfg(target_os = "macos")]
    let _ = std::process::Command::new("open").arg(url).spawn();
    #[cfg(target_os = "windows")]
    let _ = std::process::Command::new("cmd")
        .args(["/C", "start", "", url])
        .spawn();
    // Android: the shell owns navigation — its WebView is already showing this
    // very page, and there is no `xdg-open` to hand off to.
    #[cfg(target_os = "android")]
    let _ = url;
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::workspace::load_entry;
    use tempfile::TempDir;

    // ── timeline / scheduling helpers ────────────────────────────────────
    fn seed_entry(ws: &Path, book: &str, slug: &str) {
        save_entry(
            ws,
            book,
            &EntryDoc {
                slug: slug.to_string(),
                title: "Timeline".to_string(),
                locale: "en".to_string(),
                pinned: false,
                icon: "📓".to_string(),
                folder: None,
                parent_slug: None,
                color: None,
                archived: false,
                order: None,
                tags: Vec::new(),
                messages: Vec::new(),
                created_at: String::new(),
                updated_at: String::new(),
            },
        )
        .unwrap();
    }

    fn push(ws: &Path, book: &str, entry: &str, body: &str, at: Option<&str>) {
        append_message_rich(
            ws,
            book,
            entry,
            "text".to_string(),
            body.to_string(),
            None,
            None,
            None,
            None,
            Vec::new(),
            at.map(str::to_string),
        )
        .unwrap();
    }

    fn bodies(entry: &EntryDoc) -> Vec<&str> {
        entry.messages.iter().map(|m| m.body.as_str()).collect()
    }

    /// Regression test: an empty workspace used to leave the UI on an empty
    /// state whose "Create First Topic" button had no book to write into and
    /// therefore did nothing at all.
    #[test]
    fn first_launch_seeds_an_empty_workspace_with_a_usable_starter_book() {        let dir = TempDir::new().unwrap();
        let workspace = dir.path();

        bootstrap_workspace(workspace);

        let books = list_books(workspace).unwrap();
        assert_eq!(books.len(), 1, "an empty workspace must be bootstrapped");
        assert_eq!(books[0].title, STARTER_BOOK_TITLE);

        // Relaunching must be idempotent — no duplicate, no clobbered book.
        bootstrap_workspace(workspace);
        assert_eq!(list_books(workspace).unwrap().len(), 1);

        // And the book must already contain content, otherwise the app would
        // open straight back onto an empty topic list.
        let detail = load_book(workspace, &books[0].slug).unwrap();
        assert!(
            !detail.entries.is_empty(),
            "the starter book must ship its welcome entry"
        );
    }

    /// A backdated note must slot into its historical position rather than the
    /// end of the thread, and must not carry a schedule.
    #[test]
    fn backdated_message_sorts_into_history_not_the_end() {
        let dir = TempDir::new().unwrap();
        let ws = dir.path();
        let book = create_book(ws, "Timeline", None, None, Some("en")).unwrap();
        let slug = book.meta.slug.clone();
        seed_entry(ws, &slug, "t1");

        push(ws, &slug, "t1", "first", None);
        push(ws, &slug, "t1", "second", None);
        push(ws, &slug, "t1", "way back", Some("2020-01-01T00:00:00Z"));

        let entry = load_entry(ws, &slug, "t1").unwrap();
        assert_eq!(bodies(&entry), vec!["way back", "first", "second"]);

        let old = &entry.messages[0];
        assert_eq!(old.created_at, "2020-01-01T00:00:00Z");
        assert!(old.scheduled_for.is_none(), "past notes are history, not a queue");
        assert!(!old.is_upcoming(&crate::workspace::now_rfc3339()));

        // A rejected stamp must never reach disk.
        assert!(
            append_message_rich(
                ws,
                &slug,
                "t1",
                "text".into(),
                "bad".into(),
                None,
                None,
                None,
                None,
                Vec::new(),
                Some("yesterday afternoon".into()),
            )
            .is_err()
        );
        assert_eq!(bodies(&load_entry(ws, &slug, "t1").unwrap()).len(), 3);
    }

    /// A queued note is set up correctly and embargoed from the compiled site,
    /// the offline search index and the packed `.oru` until opted in.
    #[test]
    fn future_message_is_queued_and_embargoed_until_include_upcoming() {
        let dir = TempDir::new().unwrap();
        let ws = dir.path();
        let book = create_book(ws, "Queued", None, None, Some("en")).unwrap();
        let slug = book.meta.slug.clone();
        seed_entry(ws, &slug, "t1");

        push(ws, &slug, "t1", "published later", Some("2030-01-01T00:00:00Z"));
        push(ws, &slug, "t1", "visible now", None);

        let now = crate::workspace::now_rfc3339();
        let entry = load_entry(ws, &slug, "t1").unwrap();
        let queued = entry
            .messages
            .iter()
            .find(|m| m.body == "published later")
            .expect("queued note present");
        assert_eq!(queued.scheduled_for.as_deref(), Some("2030-01-01T00:00:00Z"));
        assert!(queued.is_upcoming(&now));
        // Sorted to the forward end of the timeline.
        assert_eq!(entry.messages.last().unwrap().body, "published later");

        let book = load_book(ws, &slug).unwrap();

        // Default build: embargoed everywhere.
        let dist = renderer::render_instant_dist(&book, false).unwrap();
        let page = std::fs::read_to_string(dist.join("en/t1/index.html")).unwrap();
        assert!(page.contains("visible now"));
        assert!(!page.contains("published later"), "queued note must not ship");
        let index = std::fs::read_to_string(dist.join("search-index.json")).unwrap();
        assert!(!index.contains("published later"));

        // …and therefore absent from the packed `.oru` as well.
        let book_path = ws.join(&slug);
        let oru = book_path.join("out").join(format!("{slug}.oru"));
        std::fs::create_dir_all(oru.parent().unwrap()).unwrap();
        oru_maker_core::pack_dist_directory(
            &book_path,
            &dist,
            &oru_maker_core::PackOptions {
                project_dir: book_path.clone(),
                output_oru: oru.clone(),
                skip_build: true,
                single_html_out: None,
                allow_origins: Vec::new(),
                deterministic_timestamp: Some("2026-01-01T00:00:00Z".to_string()),
            },
        )
        .unwrap();
        let arch = OruArchive::open(&oru).unwrap();
        let key = arch
            .entries()
            .keys()
            .find(|k| k.ends_with("en/t1/index.html"))
            .cloned()
            .expect("topic page is always packed");
        let packed = String::from_utf8_lossy(&arch.read_entry(&key).unwrap().bytes).into_owned();
        assert!(packed.contains("visible now"));
        assert!(!packed.contains("published later"), "queued note leaked into .oru");

        // Opting in ships it, wearing the scheduled badge.
        let dist = renderer::render_instant_dist(&book, true).unwrap();
        let page = std::fs::read_to_string(dist.join("en/t1/index.html")).unwrap();
        assert!(page.contains("published later"));
        assert!(page.contains("⏳ Scheduled"));
        let index = std::fs::read_to_string(dist.join("search-index.json")).unwrap();
        assert!(index.contains("published later"));
    }

    /// Moving a note between past and future, and pushing it live, all persist.
    #[test]
    fn rescheduling_moves_between_past_and_future_and_send_now_promotes() {
        let dir = TempDir::new().unwrap();
        let ws = dir.path();
        let book = create_book(ws, "Reschedule", None, None, Some("en")).unwrap();
        let slug = book.meta.slug.clone();
        seed_entry(ws, &slug, "t1");
        push(ws, &slug, "t1", "a note", None);

        let id = load_entry(ws, &slug, "t1").unwrap().messages[0].id.clone();
        let now = crate::workspace::now_rfc3339();

        // now -> future
        let doc = set_message_timestamp(
            ws,
            &slug,
            "t1",
            &id,
            Some("2030-06-01T12:00:00Z".into()),
            false,
        )
        .unwrap();
        let m = &doc.messages[0];
        assert_eq!(m.scheduled_for.as_deref(), Some("2030-06-01T12:00:00Z"));
        assert_eq!(m.created_at, "2030-06-01T12:00:00Z");
        assert!(m.is_upcoming(&now));

        // future -> past
        let doc = set_message_timestamp(
            ws,
            &slug,
            "t1",
            &id,
            Some("2019-05-05T08:30:00Z".into()),
            false,
        )
        .unwrap();
        let m = &doc.messages[0];
        assert!(m.scheduled_for.is_none());
        assert_eq!(m.created_at, "2019-05-05T08:30:00Z");
        assert!(!m.is_upcoming(&now));

        // past -> future -> send now
        set_message_timestamp(ws, &slug, "t1", &id, Some("2031-01-01T00:00:00Z".into()), false)
            .unwrap();
        assert!(load_entry(ws, &slug, "t1").unwrap().messages[0].is_upcoming(&now));

        let doc = set_message_timestamp(ws, &slug, "t1", &id, None, true).unwrap();
        let m = &doc.messages[0];
        assert!(m.scheduled_for.is_none());
        assert!(!m.is_upcoming(&now));

        // …and it survives a fresh read from disk.
        let reloaded = load_entry(ws, &slug, "t1").unwrap();
        assert!(reloaded.messages[0].scheduled_for.is_none());
        assert!(!reloaded.messages[0].is_upcoming(&now));

        // Neither an invalid stamp nor a missing one is accepted.
        assert!(set_message_timestamp(ws, &slug, "t1", &id, Some("noon".into()), false).is_err());
        assert!(set_message_timestamp(ws, &slug, "t1", &id, None, false).is_err());
    }

    /// A queued note whose moment has passed is delivered automatically,
    /// keeping its exact place in the timeline.
    #[test]
    fn due_messages_are_promoted_without_losing_their_position() {
        let dir = TempDir::new().unwrap();
        let ws = dir.path();
        let book = create_book(ws, "Promote", None, None, Some("en")).unwrap();
        let slug = book.meta.slug.clone();
        seed_entry(ws, &slug, "t1");

        push(ws, &slug, "t1", "older", Some("2021-03-03T00:00:00Z"));
        push(ws, &slug, "t1", "brand new", None);

        // Simulate a note whose scheduled moment already elapsed: a real queued
        // note carries its schedule in `created_at` too, and is still queued
        // until the promoter runs (its time has passed, so it is no longer
        // "upcoming").
        let mut entry = load_entry(ws, &slug, "t1").unwrap();
        entry.messages[0].created_at = "2022-07-07T07:07:07Z".into();
        entry.messages[0].scheduled_for = Some("2022-07-07T07:07:07Z".into());
        save_entry(ws, &slug, &entry).unwrap();
        assert_eq!(
            load_entry(ws, &slug, "t1").unwrap().messages[0].scheduled_for.as_deref(),
            Some("2022-07-07T07:07:07Z"),
            "a due note stays queued until the promoter runs"
        );

        assert_eq!(promote_due_messages(ws).unwrap(), 1);
        assert_eq!(promote_due_messages(ws).unwrap(), 0, "promotion is idempotent");

        let after = load_entry(ws, &slug, "t1").unwrap();
        let m = &after.messages[0];
        assert_eq!(m.body, "older");
        assert!(m.scheduled_for.is_none());
        assert_eq!(m.created_at, "2022-07-07T07:07:07Z", "position is preserved");
        assert_eq!(bodies(&after), vec!["older", "brand new"]);
        assert!(!m.is_upcoming(&crate::workspace::now_rfc3339()));
    }

    #[tokio::test]
    async fn messenger_notebook_builtin_viewer_subscription_sync_and_lan_auth_e2e() {
        let dir = TempDir::new().unwrap();
        let publish_target = dir.path().join("published-feed-dir");
        let state = StudioState::new(dir.path().join("workspace"), 0);

        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let lan_state = state.clone();
        tokio::spawn(async move {
            axum::serve(listener, build_app_router(state)).await.unwrap();
        });

        let client = reqwest::Client::new();

        // 1. Create a bilingual personal messenger-style notebook.
        let created: serde_json::Value = client
            .post(format!("http://{addr}/api/books"))
            .json(&json!({
                "title": "دفتر ثبت وقایع و پروژه‌ها",
                "slug": "personal-wiki",
                "author": "Seyal",
                "default_locale": "fa"
            }))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(created["meta"]["slug"], "personal-wiki");

        // 2. Upload voice memo + append captioned voice message + rich Callout & WikiLink into pinned entry.
        let b64 = base64::engine::general_purpose::STANDARD;
        client
            .post(format!("http://{addr}/api/books/personal-wiki/media"))
            .json(&json!({
                "filename": "idea-voice.opus",
                "bytes_base64": b64.encode(b"0123456789OggS-VOICE-DATA")
            }))
            .send()
            .await
            .unwrap()
            .error_for_status()
            .unwrap();

        client
            .post(format!(
                "http://{addr}/api/books/personal-wiki/entries/journal-start/messages"
            ))
            .json(&json!({
                "kind": "voice",
                "body": "کپشن ویس: توضیح معماری سابسکرایب و اتصال به [[english-notes|یادداشت انگلیسی]]",
                "media_url": "media/idea-voice.opus",
                "media_name": "idea-voice.opus"
            }))
            .send()
            .await
            .unwrap()
            .error_for_status()
            .unwrap();

        // 3. Configure subscription URL + local_folder publish sync (V2Ray-style feed update).
        let mut meta: StudioBookMeta = serde_json::from_value(created["meta"].clone()).unwrap();
        meta.publish.public_base_url = "https://books.example.org/personal".into();
        meta.publish.transport = "local_folder".into();
        meta.publish.local_target_dir = publish_target.to_string_lossy().to_string();
        meta.publish.auto_bump_edition = true;

        client
            .put(format!("http://{addr}/api/books/personal-wiki/meta"))
            .json(&meta)
            .send()
            .await
            .unwrap()
            .error_for_status()
            .unwrap();

        // 4. One-click Export & Publish Subscription!
        let pub_res: serde_json::Value = client
            .post(format!("http://{addr}/api/books/personal-wiki/publish"))
            .json(&json!({
                "mode": "instant",
                "single_html": true,
                "sync_remote": true,
                "changelog": "Added captioned voice memo"
            }))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();

        assert_eq!(pub_res["edition"], "0.1.1");
        assert!(publish_target.join("personal-wiki.oru").is_file());
        assert!(publish_target.join("oru-feed.json").is_file());
        assert!(publish_target.join("oru-sync.json").is_file());
        assert!(publish_target.join("objects").is_dir());
        let published_feed: serde_json::Value = serde_json::from_str(
            &std::fs::read_to_string(publish_target.join("oru-feed.json")).unwrap(),
        )
        .unwrap();
        assert_eq!(
            published_feed["items"][0]["sync_manifest_url"],
            "https://books.example.org/personal/oru-sync.json"
        );
        assert!(pub_res["subscribe_link"]
            .as_str()
            .unwrap()
            .starts_with("oru://subscribe?url="));

        // 5. Verify Built-in Oru Viewer streams the exact .oru archive with CSP, window.oru, and HTTP 206!
        let v_html = client
            .get(format!(
                "http://{addr}/viewer/personal-wiki/site/fa/journal-start/index.html"
            ))
            .send()
            .await
            .unwrap();
        assert_eq!(v_html.status(), StatusCode::OK);
        assert!(v_html.headers().contains_key(header::CONTENT_SECURITY_POLICY));
        let html_body = v_html.text().await.unwrap();
        assert!(html_body.contains("Object.defineProperty(window, 'oru'"));
        assert!(html_body.contains("<audio controls"));
        assert!(html_body.contains("oru-callout"));

        let v_range = client
            .get(format!(
                "http://{addr}/viewer/personal-wiki/site/media/idea-voice.opus"
            ))
            .header(header::RANGE, "bytes=10-19")
            .send()
            .await
            .unwrap();
        assert_eq!(v_range.status(), StatusCode::PARTIAL_CONTENT);
        assert_eq!(v_range.bytes().await.unwrap().as_ref(), b"OggS-VOICE");

        // 6. Verify AI-ready Markdown export includes caption + media path cleanly.
        let ai_md = client
            .get(format!(
                "http://{addr}/api/books/personal-wiki/ai-export?entry=journal-start"
            ))
            .send()
            .await
            .unwrap()
            .text()
            .await
            .unwrap();
        assert!(ai_md.contains("![idea-voice.opus](media/idea-voice.opus)"));
        assert!(ai_md.contains("کپشن ویس"));

        // 7. Verify Mobile LAN Auth Guard blocks unauthenticated requests (401) and accepts paired sessions!
        let lan_listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let lan_addr = lan_listener.local_addr().unwrap();
        let lan_status = lan_state.lan.enable();
        let token = lan_status
            .pair_url
            .as_deref()
            .and_then(|u| u.split("pair=").nth(1))
            .unwrap()
            .to_string();
        tokio::spawn(async move {
            axum::serve(lan_listener, build_lan_router(lan_state))
                .await
                .unwrap();
        });

        let unauth = client
            .get(format!("http://{lan_addr}/api/books"))
            .send()
            .await
            .unwrap();
        assert_eq!(unauth.status(), StatusCode::UNAUTHORIZED);

        let no_redir = reqwest::Client::builder()
            .redirect(reqwest::redirect::Policy::none())
            .build()
            .unwrap();
        let pair_resp = no_redir
            .get(format!("http://{lan_addr}/?pair={token}"))
            .send()
            .await
            .unwrap();
        assert_eq!(pair_resp.status(), StatusCode::SEE_OTHER);
        let set_cookie = pair_resp
            .headers()
            .get(header::SET_COOKIE)
            .unwrap()
            .to_str()
            .unwrap()
            .split(';')
            .next()
            .unwrap()
            .to_string();

        let authed = client
            .get(format!("http://{lan_addr}/api/books"))
            .header(header::COOKIE, set_cookie)
            .send()
            .await
            .unwrap();
        assert_eq!(authed.status(), StatusCode::OK);
    }

    #[tokio::test]
    async fn busy_port_falls_back_cleanly_when_occupied_by_unrelated_service() {
        // Hold a port with an unrelated silent TCP listener (not Oru Studio).
        let occupied = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let busy_port = occupied.local_addr().unwrap().port();

        let res = bind_loopback_or_detect_existing(busy_port).await.unwrap();
        match res {
            BindResult::Bound(_listener, actual_port) => {
                assert_ne!(actual_port, busy_port);
            }
            BindResult::ExistingStudio(_) => {
                panic!("unrelated TCP listener must not be misidentified as Oru Studio");
            }
        }
    }

    #[tokio::test]
    async fn text_maker_render_preview_and_mdx_update_flow() {
        let tmp = tempfile::tempdir().unwrap();
        create_book(
            tmp.path(),
            "MDX Flow",
            Some("mdx-flow"),
            Some("Tester"),
            Some("en"),
        )
        .unwrap();

        let state = StudioState::new(tmp.path().to_path_buf(), 0);

        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move {
            axum::serve(listener, build_app_router(state)).await.unwrap();
        });

        let client = reqwest::Client::new();
        let base = format!("http://{addr}");

        // 1. Instant mode: append plain text message
        let appended: serde_json::Value = client
            .post(format!("{base}/api/books/mdx-flow/entries/english-notes/messages"))
            .json(&json!({ "kind": "text", "body": "Quick raw thought" }))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        let msg_id = appended["messages"].as_array().unwrap().last().unwrap()["id"]
            .as_str()
            .unwrap()
            .to_string();

        // 2. Text-Maker mode: upgrade message with rich MDX components
        let rich_body = r#"Polished with <Highlight color="blue">MDX</Highlight> <Badge tone="success">PRO</Badge>

<Callout type="tip" title="Text-Maker">
Rendered identically in Studio and compiled .oru!
</Callout>"#;
        let updated: serde_json::Value = client
            .put(format!(
                "{base}/api/books/mdx-flow/entries/english-notes/messages/{msg_id}"
            ))
            .json(&json!({ "body": rich_body }))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        let updated_msg = updated["messages"]
            .as_array()
            .unwrap()
            .iter()
            .find(|m| m["id"] == msg_id)
            .unwrap();
        assert_eq!(updated_msg["kind"], "component");

        // 3. Live render-preview endpoint (single + batch)
        let preview: serde_json::Value = client
            .post(format!("{base}/api/books/mdx-flow/render-preview"))
            .json(&json!({
                "body": rich_body,
                "items": [
                    { "id": msg_id, "body": rich_body },
                    { "id": "xss", "body": "<script>alert(1)</script>" }
                ]
            }))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        let html = preview["html"].as_str().unwrap();
        assert!(html.contains("oru-callout callout-tip"));
        assert!(html.contains("oru-hl hl-blue"));
        assert!(html.contains("oru-badge badge-success"));
        let xss_html = preview["items"]["xss"].as_str().unwrap();
        assert!(!xss_html.contains("<script>"));
        assert!(xss_html.contains("&lt;script&gt;"));
    }

    #[tokio::test]
    async fn topic_folders_replies_pins_backlinks_and_search_e2e() {
        let tmp = tempfile::tempdir().unwrap();
        create_book(
            tmp.path(),
            "Personal Diary",
            Some("diary-vault"),
            Some("Author"),
            Some("en"),
        )
        .unwrap();

        let state = StudioState::new(tmp.path().to_path_buf(), 0);

        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move {
            axum::serve(listener, build_app_router(state)).await.unwrap();
        });

        let client = reqwest::Client::new();
        let base = format!("http://{addr}");

        // 1. Update topic metadata (folder, color, parent sub-topic, tags)
        let patched: serde_json::Value = client
            .put(format!("{base}/api/books/diary-vault/entries/english-notes/meta"))
            .json(&json!({
                "title": "Deep Work Log",
                "folder": "Projects",
                "parent_slug": "journal-start",
                "color": "#10b981",
                "tags": ["focus", "diary"]
            }))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(patched["title"], "Deep Work Log");
        assert_eq!(patched["folder"], "Projects");
        assert_eq!(patched["parent_slug"], "journal-start");

        // 2. Append a message with reply_to + wiki-link, then pin & star it
        let appended: serde_json::Value = client
            .post(format!("{base}/api/books/diary-vault/entries/english-notes/messages"))
            .json(&json!({
                "kind": "text",
                "body": "Milestone note referencing [[journal-start|Guide]] with unique token QUASAR99",
                "reply_to": "m-en-1"
            }))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        let msg_id = appended["messages"].as_array().unwrap().last().unwrap()["id"]
            .as_str()
            .unwrap()
            .to_string();

        let pinned_doc: serde_json::Value = client
            .post(format!("{base}/api/books/diary-vault/entries/english-notes/messages/{msg_id}/pin"))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert!(pinned_doc["messages"].as_array().unwrap().iter().any(|m| m["id"] == msg_id && m["pinned"] == true));

        let starred_doc: serde_json::Value = client
            .post(format!("{base}/api/books/diary-vault/entries/english-notes/messages/{msg_id}/star"))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert!(starred_doc["messages"].as_array().unwrap().iter().any(|m| m["id"] == msg_id && m["starred"] == true));

        // 3. Verify Backlinks graph resolves english-notes -> journal-start
        let backlinks: serde_json::Value = client
            .get(format!("{base}/api/books/diary-vault/backlinks"))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert!(backlinks["journal-start"].as_array().unwrap().iter().any(|b| b["source_slug"] == "english-notes"));

        // 4. Verify global full-text Search finds QUASAR99
        let hits: serde_json::Value = client
            .get(format!("{base}/api/books/diary-vault/search?q=QUASAR99"))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert!(hits.as_array().unwrap().iter().any(|h| h["message_id"] == msg_id));

        // 5. Verify built-in .oru includes search-index.json & manifest.search!
        let built: serde_json::Value = client
            .post(format!("{base}/api/books/diary-vault/build-viewer"))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(built["manifest"]["search"]["path"], "site/search-index.json");

        // 6. Verify move-message transfers note cleanly to journal-start
        let moved: serde_json::Value = client
            .post(format!("{base}/api/books/diary-vault/entries/english-notes/messages/{msg_id}/move"))
            .json(&json!({ "target_entry": "journal-start" }))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert!(moved["to"]["messages"].as_array().unwrap().iter().any(|m| m["id"] == msg_id));
    }

    #[test]
    fn embedded_server_starts_serves_ui_is_idempotent_and_stops_cleanly() {
        let tmp = TempDir::new().unwrap();
        let ws = tmp.path().join("android-workspace");

        // Port 0 lets the OS assign an ephemeral free loopback port.
        let port = start_embedded_server(ws.clone(), 0).expect("embedded server starts");
        assert!(port > 0);

        // Calling start again while running must be idempotent and return the same port.
        let same_port = start_embedded_server(ws.clone(), 0).expect("idempotent start");
        assert_eq!(port, same_port);

        // Verify the embedded server actually serves both the HTML shell and seeded workspace API.
        let rt = tokio::runtime::Runtime::new().unwrap();
        rt.block_on(async {
            let client = reqwest::Client::new();
            let base = format!("http://127.0.0.1:{port}");

            let html = client.get(&base).send().await.unwrap().text().await.unwrap();
            assert!(html.contains("Oru Studio"), "root HTML must render Oru Studio UI");

            let info: serde_json::Value = client
                .get(format!("{base}/api/workspace"))
                .send()
                .await
                .unwrap()
                .json()
                .await
                .unwrap();
            assert_eq!(info["app"], "oru-studio");

            let books: serde_json::Value = client
                .get(format!("{base}/api/books"))
                .send()
                .await
                .unwrap()
                .json()
                .await
                .unwrap();
            assert!(
                !books.as_array().unwrap().is_empty(),
                "first launch must seed starter book"
            );
        });

        stop_embedded_server();
    }

    #[tokio::test]
    async fn raw_media_supports_http_range_and_magic_mime_sniffing() {
        let tmp = TempDir::new().unwrap();
        let book = create_book(tmp.path(), "Audio Test", Some("audio-test"), None, Some("en")).unwrap();
        let media_dir = book.path.join("public/media");
        std::fs::create_dir_all(&media_dir).unwrap();

        // Write an extensionless OggS-prefixed file (like imported Telegram audio).
        let mut payload = b"OggS".to_vec();
        payload.extend_from_slice(&vec![0x42u8; 256]);
        std::fs::write(media_dir.join("files__ogg-sample"), &payload).unwrap();

        let state = StudioState::new(tmp.path().to_path_buf(), 0);
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move {
            let _ = axum::serve(listener, build_app_router(state)).await;
        });

        let client = reqwest::Client::new();
        let url = format!("http://{addr}/media/audio-test/files__ogg-sample");

        // 1. Full GET must sniff audio/ogg and advertise Accept-Ranges: bytes
        let res = client.get(&url).send().await.unwrap();
        assert_eq!(res.status(), StatusCode::OK);
        assert_eq!(res.headers().get(header::CONTENT_TYPE).unwrap(), "audio/ogg");
        assert_eq!(res.headers().get(header::ACCEPT_RANGES).unwrap(), "bytes");
        let etag = res.headers().get(header::ETAG).unwrap().to_str().unwrap().to_string();
        assert_eq!(res.bytes().await.unwrap().len(), payload.len());

        // 2. Range GET must return 206 Partial Content with exact byte slice
        let partial = client
            .get(&url)
            .header(header::RANGE, "bytes=0-15")
            .send()
            .await
            .unwrap();
        assert_eq!(partial.status(), StatusCode::PARTIAL_CONTENT);
        assert_eq!(
            partial.headers().get(header::CONTENT_RANGE).unwrap(),
            &format!("bytes 0-15/{}", payload.len())
        );
        let slice = partial.bytes().await.unwrap();
        assert_eq!(slice.len(), 16);
        assert_eq!(&slice[..4], b"OggS");

        // 3. ETag / If-None-Match must return 304 Not Modified
        let not_mod = client
            .get(&url)
            .header(header::IF_NONE_MATCH, &etag)
            .send()
            .await
            .unwrap();
        assert_eq!(not_mod.status(), StatusCode::NOT_MODIFIED);
    }

    #[tokio::test]
    async fn split_paginated_summary_messages_and_cache_invalidation_e2e() {
        let tmp = TempDir::new().unwrap();
        let book = create_book(tmp.path(), "Fast Book", Some("fast-book"), None, Some("en")).unwrap();
        seed_entry(tmp.path(), &book.meta.slug, "thread");
        for i in 1..=5 {
            push(
                tmp.path(),
                &book.meta.slug,
                "thread",
                &format!("**Note {i}** with [[guide]]"),
                Some(&format!("2025-01-0{i}T10:00:00Z")),
            );
        }

        let state = StudioState::new(tmp.path().to_path_buf(), 0);
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move {
            let _ = axum::serve(listener, build_app_router(state)).await;
        });

        let client = reqwest::Client::new();
        let base = format!("http://{addr}");

        // 1. Summary returns lightweight topic metadata (message_count = 5, no full messages array)
        let summary: serde_json::Value = client
            .get(format!("{base}/api/books/fast-book/summary"))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        let thread = summary["entries"]
            .as_array()
            .unwrap()
            .iter()
            .find(|e| e["slug"] == "thread")
            .unwrap();
        assert_eq!(thread["message_count"], 5);
        assert!(thread.get("messages").is_none());

        // 2. Paginated messages page returns latest 2 with inline pre-rendered body_html
        let page1: serde_json::Value = client
            .get(format!("{base}/api/books/fast-book/entries/thread/messages?limit=2"))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(page1["total_count"], 5);
        assert_eq!(page1["has_more_before"], true);
        let msgs1 = page1["messages"].as_array().unwrap();
        assert_eq!(msgs1.len(), 2);
        assert!(msgs1[1]["body_html"].as_str().unwrap().contains("<strong>Note 5</strong>"));

        // 3. Cursor pagination with `before` fetches notes 2 & 3
        let before_id = msgs1[0]["id"].as_str().unwrap();
        let page2: serde_json::Value = client
            .get(format!(
                "{base}/api/books/fast-book/entries/thread/messages?limit=2&before={before_id}"
            ))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        let msgs2 = page2["messages"].as_array().unwrap();
        assert_eq!(msgs2.len(), 2);
        assert!(msgs2[0]["body"].as_str().unwrap().contains("Note 2"));
        assert!(msgs2[1]["body"].as_str().unwrap().contains("Note 3"));

        // 4. Editing a note updates the in-memory HTML cache immediately
        let edit_id = msgs1[1]["id"].as_str().unwrap();
        let put_res = client
            .put(format!(
                "{base}/api/books/fast-book/entries/thread/messages/{edit_id}"
            ))
            .json(&json!({ "body": "**Edited Note 5**" }))
            .send()
            .await
            .unwrap();
        assert_eq!(put_res.status(), StatusCode::OK);

        let page_after: serde_json::Value = client
            .get(format!("{base}/api/books/fast-book/entries/thread/messages?limit=1"))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert!(page_after["messages"][0]["body_html"]
            .as_str()
            .unwrap()
            .contains("<strong>Edited Note 5</strong>"));

        // 5. Journal endpoint returns lightweight items
        let journal: serde_json::Value = client
            .get(format!("{base}/api/books/fast-book/journal"))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert!(journal["items"].as_array().unwrap().len() >= 5);
    }
}
