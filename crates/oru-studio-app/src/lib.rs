//! Oru Studio — Standalone Messenger-Style Personal Wiki, Voice/Media Notebook, Built-in Oru
//! Viewer, Subscription Publisher (`rclone` / local folder), and Secure Mobile LAN Companion.

mod astro_site;
mod cache;
mod desktop_window;
mod explore;
mod interactions;
mod lan;
mod network;
mod publish;
mod renderer;
mod saved;
mod subscriptions;
mod storage;
mod sync;
mod workspace;

use axum::extract::{DefaultBodyLimit, Path as AxumPath, Query, Request, State};
use axum::http::{header, HeaderMap, HeaderValue, Method, StatusCode};
use axum::middleware::{self, Next};
use axum::response::{IntoResponse, Redirect, Response};
use axum::routing::{delete, get, patch, post, put};
use axum::{Json, Router};
use base64::Engine;
use clap::Parser;
use desktop_window::NativeWindowOutcome;
use lan::LanAuthState;
use oru_format::{
    build_book_csp, inject_guest_bridge_html, parse_http_range_header, resolve_site_path,
    OruArchive, OruFeed,
};
use publish::{export_and_publish, read_release_info, PublishRequest};
use chrono::Utc;
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::collections::HashMap;
use std::fs;
use std::io;
use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU16, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use subscriptions::{
    add_subscription, check_all_subscriptions, check_subscription, create_static_site_folder,
    delete_static_site_file, export_static_site_zip, get_subscription, list_static_site_files,
    list_subscriptions, mark_subscription_read, preview_subscription, put_static_site_file,
    read_static_site_file, receive_subscription, received_oru_path, remove_subscription,
    run_auto_updates, update_subscription_settings, update_subscription_storage,
    upload_static_site_archive, AddSubscriptionRequest, CreateStaticSiteFolderRequest,
    MarkReadRequest, PreviewSubscriptionRequest, UpdateSubscriptionSettingsRequest,
    UpdateSubscriptionStorageRequest,
};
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
const STUDIO_MOD_SAVED: &str = include_str!("../../../ui/modules/saved.js");
const STUDIO_MOD_EXPLORE: &str = include_str!("../../../ui/modules/explore.js");
const STUDIO_MOD_GESTURES: &str = include_str!("../../../ui/modules/gestures.js");
const STUDIO_MOD_ICONS: &str = include_str!("../../../ui/modules/icons.js");

// Branding & bundled offline typography assets served to the embedded UI.
const STUDIO_FAVICON: &[u8] = include_bytes!("../../../branding/icons/oru-studio-64.png");
const STUDIO_LOGO: &[u8] = include_bytes!("../../../branding/oru-studio.png");
const STUDIO_FONT_INTER: &[u8] = include_bytes!("../../../assets/fonts/inter-vf.woff2");
const STUDIO_FONT_VAZIRMATN: &[u8] = include_bytes!("../../../assets/fonts/vazirmatn-vf.woff2");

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
    loopback_port: Arc<AtomicU16>,
    lan: Arc<LanAuthState>,
    lan_server_handle: Arc<RwLock<Option<tokio::task::AbortHandle>>>,
    /// Ephemeral preview KV store for the built-in Oru Viewer (`book_slug -> key -> value`).
    viewer_kv: Arc<RwLock<HashMap<String, HashMap<String, serde_json::Value>>>>,
    /// Cached open `.oru` ZIP indices keyed by book slug or `received:{id}` so large 1GB+ books
    /// serve assets in microseconds without reparsing the Central Directory per request.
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
            loopback_port: Arc::new(AtomicU16::new(3350)),
            lan: Arc::new(LanAuthState::new(lan_port)),
            lan_server_handle: Arc::new(RwLock::new(None)),
            viewer_kv: Arc::new(RwLock::new(HashMap::new())),
            archive_cache: Arc::new(RwLock::new(HashMap::new())),
            workspace_cache: Arc::new(cache::WorkspaceCache::new()),
            thumb_sem: Arc::new(Semaphore::new(2)),
            lifecycle: Arc::new(LifecycleState::new()),
        }
    }

    fn set_loopback_port(&self, port: u16) {
        self.loopback_port.store(port, Ordering::Relaxed);
    }

    fn loopback_port(&self) -> u16 {
        self.loopback_port.load(Ordering::Relaxed)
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
        .route("/fonts/inter-vf.woff2", get(serve_inter_font))
        .route("/fonts/vazirmatn-vf.woff2", get(serve_vazirmatn_font))
        .route(
            "/api/fonts",
            get(api_list_fonts)
                .post(api_upload_font)
                .layer(DefaultBodyLimit::max(16 * 1024 * 1024)),
        )
        .route(
            "/api/fonts/{id}",
            get(serve_custom_font).delete(api_delete_font),
        )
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
        .route(
            "/api/media/{slug}/{filename}/reveal",
            post(api_reveal_media),
        )
        .route("/media/{slug}/{filename}", get(serve_raw_media))
        .route("/api/books/{slug}/publish", post(api_publish_book))
        .route("/api/books/{slug}/release-info", get(api_book_release_info))
        .route("/api/books/{slug}/build-viewer", post(api_build_for_viewer))
        .route(
            "/api/books/{slug}/export-source",
            get(api_export_book_source_zip),
        )
        .route(
            "/api/books/{slug}/custom-css",
            get(api_get_custom_css).put(api_put_custom_css),
        )
        .route("/api/books/import-source", post(api_import_source_book))
        .route(
            "/api/books/import-source-zip",
            post(api_import_book_source_zip).layer(DefaultBodyLimit::max(256 * 1024 * 1024)),
        )
        .route("/api/share/book/{slug}/qr", post(api_share_book_qr))
        .route(
            "/api/share/subscription/{id}/qr",
            post(api_share_subscription_qr),
        )
        .route("/api/published/{slug}/qr", get(api_published_qr))
        // Strict Read-Only Published Release Distribution (compiled exports ONLY, zero Astro source!)
        .route(
            "/published/{slug}/oru-feed.json",
            get(serve_published_feed),
        )
        .route(
            "/published/{slug}/oru-sync.json",
            get(serve_published_sync_manifest),
        )
        .route(
            "/published/{slug}/objects/{shard}/{hash}",
            get(serve_published_object),
        )
        .route("/published/{slug}/{filename}", get(serve_published_oru))
        // Read-Only Re-Share of Received `.oru` Books over LAN
        .route(
            "/published-received/{id}/oru-feed.json",
            get(serve_published_received_feed),
        )
        .route(
            "/published-received/{id}/{filename}",
            get(serve_published_received_oru),
        )
        // Recipient Read-Only Subscriptions & Built-in Read-Only Viewer
        .route(
            "/api/subscriptions",
            get(api_list_subscriptions).post(api_add_subscription),
        )
        .route(
            "/api/subscriptions/preview",
            post(api_preview_subscription),
        )
        .route(
            "/api/subscriptions/upload",
            post(api_upload_static_site).layer(DefaultBodyLimit::max(256 * 1024 * 1024)),
        )
        .route(
            "/api/subscriptions/{id}/download-oru",
            get(api_download_subscription_oru),
        )
        // Folder-based Static Site Builder (no ZIP / no PC / no Astro required)
        .route("/api/static-sites", post(api_create_static_site_folder))
        .route(
            "/api/static-sites/{id}/files",
            get(api_list_static_site_files),
        )
        .route(
            "/api/static-sites/{id}/file",
            get(api_read_static_site_file)
                .put(api_put_static_site_file)
                .delete(api_delete_static_site_file)
                .layer(DefaultBodyLimit::max(256 * 1024 * 1024)),
        )
        .route(
            "/api/static-sites/{id}/download-zip",
            get(api_download_static_site_zip),
        )
        .route(
            "/api/settings/network",
            get(api_get_network_settings).put(api_put_network_settings),
        )
        .route(
            "/api/settings/network/test",
            post(api_test_network_settings),
        )
        .route(
            "/api/settings/storage",
            get(api_get_storage_settings).put(api_put_storage_settings),
        )
        .route("/api/settings/storage/cleanup", post(api_cleanup_storage))
        .route("/api/settings/storage/reset", post(api_reset_storage))
        .route("/api/saved", get(api_list_saved).post(api_create_saved))
        .route("/api/saved/toggle", post(api_toggle_saved))
        .route("/api/saved/starred-notes", get(api_saved_starred_notes))
        .route("/api/saved/media/{filename}", get(api_saved_media))
        .route(
            "/api/saved/{id}",
            patch(api_patch_saved).delete(api_delete_saved),
        )
        .route("/api/saved/{id}/promote", post(api_promote_saved))
        // Calm Discovery: Unified Stream & Lenses, Global Offline Search, Decentralized Catalogs & Packs
        .route("/api/explore/stream", get(api_explore_stream))
        .route("/api/search/global", get(api_global_search))
        .route("/api/explore/directory", get(api_explore_directory))
        .route("/api/explore/catalogs", post(api_add_catalog))
        .route(
            "/api/explore/catalogs/{id}/refresh",
            post(api_refresh_catalog),
        )
        .route("/api/explore/catalogs/{id}", delete(api_delete_catalog))
        .route("/api/explore/packs/export", get(api_export_pack))
        .route("/api/explore/packs/parse", post(api_parse_pack))
        .route(
            "/api/subscriptions/{id}/storage",
            get(api_get_subscription_storage).put(api_put_subscription_storage),
        )
        .route("/api/subscriptions/{id}/read", post(api_mark_subscription_read))
        .route(
            "/api/subscriptions/{id}/fetch-asset",
            post(api_fetch_subscription_asset),
        )
        .route(
            "/api/subscriptions/{id}/feed-media/{filename}",
            get(api_subscription_feed_media),
        )
        .route(
            "/api/subscriptions/{id}/feed-note",
            get(api_get_feed_note).put(api_put_feed_note),
        )
        .route(
            "/api/subscriptions/{id}/interactions/threads/{thread_id}",
            get(api_interaction_thread),
        )
        .route(
            "/api/subscriptions/{id}/interactions/threads/{thread_id}/like",
            post(api_interaction_like),
        )
        .route(
            "/api/subscriptions/{id}/interactions/threads/{thread_id}/comments",
            post(api_interaction_comment),
        )
        .route(
            "/api/subscriptions/{id}/interactions/email/send-code",
            post(api_interaction_send_code),
        )
        .route(
            "/api/subscriptions/{id}/interactions/email/verify-code",
            post(api_interaction_verify_code),
        )
        .route(
            "/api/subscriptions/{id}/interactions/session",
            get(api_interaction_session),
        )
        .route(
            "/api/subscriptions/{id}/interactions/logout",
            post(api_interaction_logout),
        )
        .route(
            "/api/subscriptions/{id}/interactions/outbox",
            get(api_interaction_outbox_list).post(api_interaction_outbox_queue),
        )
        .route(
            "/api/subscriptions/{id}/interactions/outbox/flush",
            post(api_interaction_outbox_flush),
        )
        .route(
            "/api/subscriptions/check-all",
            post(api_check_all_subscriptions),
        )
        .route(
            "/api/subscriptions/{id}/check",
            post(api_check_subscription),
        )
        .route(
            "/api/subscriptions/{id}/receive",
            post(api_receive_subscription),
        )
        .route(
            "/api/subscriptions/{id}/settings",
            put(api_update_subscription_settings),
        )
        .route("/api/subscriptions/{id}", delete(api_delete_subscription))
        .route("/api/subscriptions/{id}/feed", get(api_subscription_feed))
        .route(
            "/api/subscriptions/{id}/feed/refresh",
            post(api_refresh_subscription_feed),
        )
        .route(
            "/api/received-viewer/{id}/info",
            get(api_received_viewer_info),
        )
        .route("/received-viewer/{id}/{*path}", get(serve_received_oru_entry))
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
        .route("/api/lan/readonly/enable", post(api_lan_readonly_enable))
        .route("/api/lan/readonly/disable", post(api_lan_readonly_disable))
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
                HeaderValue::from_static("GET, HEAD, POST, PUT, DELETE, OPTIONS"),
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
    let path = req.uri().path();

    // Public Read-Only Re-Share surface for received `.oru` books (`/published-received/{id}/...`)
    if path.starts_with("/published-received/") {
        if req.method() != Method::GET && req.method() != Method::HEAD {
            return (
                StatusCode::METHOD_NOT_ALLOWED,
                "Published releases are strictly read-only",
            )
                .into_response();
        }
        if !state.lan.is_readonly_share_enabled() {
            return (
                StatusCode::FORBIDDEN,
                "LAN Read-Only Release Sharing is disabled on the host",
            )
                .into_response();
        }
        return next.run(req).await;
    }

    // Public Read-Only Release Distribution surface (`/published/{slug}/...`):
    // Allows LAN recipients to fetch ONLY compiled read-only `.oru` / `oru-feed.json` /
    // `oru-sync.json` / `objects/` without ever exposing raw Astro source or write APIs.
    if let Some(rest) = path.strip_prefix("/published/") {
        if req.method() != Method::GET && req.method() != Method::HEAD {
            return (
                StatusCode::METHOD_NOT_ALLOWED,
                "Published releases are strictly read-only",
            )
                .into_response();
        }
        if !state.lan.is_readonly_share_enabled() {
            return (
                StatusCode::FORBIDDEN,
                "LAN Read-Only Release Sharing is disabled on the author's host",
            )
                .into_response();
        }
        let slug = rest.split('/').next().unwrap_or("");
        let Ok(clean_slug) = sanitize_slug(slug) else {
            return (StatusCode::BAD_REQUEST, "invalid book slug").into_response();
        };
        match load_book(&state.workspace_dir, &clean_slug) {
            Ok(book) if book.meta.publish.lan_readonly_share => {
                return next.run(req).await;
            }
            Ok(_) => {
                return (
                    StatusCode::FORBIDDEN,
                    "LAN Read-Only sharing is disabled for this book",
                )
                    .into_response();
            }
            Err(_) => {
                return (StatusCode::NOT_FOUND, "published book not found").into_response();
            }
        }
    }

    if !state.lan.is_enabled() {
        return (
            StatusCode::FORBIDDEN,
            "Author editing & Mobile LAN Companion require pairing; only /published/<slug>/ read-only releases are open on LAN.",
        )
            .into_response();
    }

    // Never allow LAN clients to disable/toggle LAN or shut down the desktop host.
    if path.starts_with("/api/lan/") || path == "/api/shutdown" {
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
        "saved.js" => STUDIO_MOD_SAVED,
        "explore.js" => STUDIO_MOD_EXPLORE,
        "gestures.js" => STUDIO_MOD_GESTURES,
        "icons.js" => STUDIO_MOD_ICONS,
        _ => return (StatusCode::NOT_FOUND, "not found").into_response(),
    };
    (
        [(header::CONTENT_TYPE, "application/javascript; charset=utf-8")],
        body,
    )
        .into_response()
}

async fn serve_inter_font() -> impl IntoResponse {
    (
        [
            (header::CONTENT_TYPE, "font/woff2"),
            (header::CACHE_CONTROL, "public, max-age=31536000, immutable"),
        ],
        axum::body::Bytes::from_static(STUDIO_FONT_INTER),
    )
}

async fn serve_vazirmatn_font() -> impl IntoResponse {
    (
        [
            (header::CONTENT_TYPE, "font/woff2"),
            (header::CACHE_CONTROL, "public, max-age=31536000, immutable"),
        ],
        axum::body::Bytes::from_static(STUDIO_FONT_VAZIRMATN),
    )
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct CustomFontEntry {
    id: String,
    name: String,
    filename: String,
    format: String,
    mime: String,
    size_bytes: u64,
    created_at: String,
}

#[derive(Debug, Deserialize)]
struct UploadFontQuery {
    name: Option<String>,
    filename: Option<String>,
}

fn fonts_dir(workspace_dir: &Path) -> PathBuf {
    workspace_dir.join(".oru-fonts")
}

fn load_custom_fonts_manifest(workspace_dir: &Path) -> Vec<CustomFontEntry> {
    let manifest_path = fonts_dir(workspace_dir).join("fonts.json");
    let raw = match fs::read_to_string(&manifest_path) {
        Ok(s) => s,
        Err(_) => return Vec::new(),
    };
    let entries: Vec<CustomFontEntry> = serde_json::from_str(&raw).unwrap_or_default();
    entries
        .into_iter()
        .filter(|e| fonts_dir(workspace_dir).join(&e.filename).is_file())
        .collect()
}

fn save_custom_fonts_manifest(workspace_dir: &Path, entries: &[CustomFontEntry]) -> io::Result<()> {
    let dir = fonts_dir(workspace_dir);
    fs::create_dir_all(&dir)?;
    let path = dir.join("fonts.json");
    let tmp = dir.join("fonts.json.tmp");
    let data = serde_json::to_vec_pretty(entries)
        .map_err(|e| io::Error::other(format!("serialize fonts manifest: {e}")))?;
    fs::write(&tmp, data)?;
    fs::rename(&tmp, &path)?;
    Ok(())
}

fn detect_font_format(bytes: &[u8]) -> Option<(&'static str, &'static str, &'static str)> {
    if bytes.len() < 4 {
        return None;
    }
    if &bytes[..4] == b"wOF2" {
        return Some(("woff2", "font/woff2", "woff2"));
    }
    if &bytes[..4] == b"wOFF" {
        return Some(("woff", "font/woff", "woff"));
    }
    if &bytes[..4] == b"OTTO" {
        return Some(("opentype", "font/otf", "otf"));
    }
    if &bytes[..4] == b"\x00\x01\x00\x00" || &bytes[..4] == b"true" || &bytes[..4] == b"ttcf" {
        return Some(("truetype", "font/ttf", "ttf"));
    }
    None
}

async fn api_list_fonts(State(st): State<StudioState>) -> impl IntoResponse {
    let fonts = load_custom_fonts_manifest(st.workspace_dir.as_ref());
    Json(json!({ "fonts": fonts }))
}

fn font_api_err(status: StatusCode, msg: impl Into<String>) -> Response {
    (status, Json(json!({ "error": msg.into() }))).into_response()
}

async fn api_upload_font(
    State(st): State<StudioState>,
    Query(q): Query<UploadFontQuery>,
    body: axum::body::Bytes,
) -> Response {
    if body.is_empty() {
        return font_api_err(StatusCode::BAD_REQUEST, "Font file is empty");
    }
    if body.len() > 15 * 1024 * 1024 {
        return font_api_err(StatusCode::PAYLOAD_TOO_LARGE, "Font file exceeds 15 MB limit");
    }
    let Some((format, mime, ext)) = detect_font_format(&body) else {
        return font_api_err(
            StatusCode::BAD_REQUEST,
            "Unsupported font file. Please upload a valid .woff2, .woff, .ttf, or .otf font.",
        );
    };

    let raw_name = q
        .name
        .as_deref()
        .filter(|s| !s.trim().is_empty())
        .or_else(|| {
            q.filename.as_deref().map(|f| {
                Path::new(f)
                    .file_stem()
                    .and_then(|s| s.to_str())
                    .unwrap_or("Custom Font")
            })
        })
        .unwrap_or("Custom Font");
    let display_name: String = raw_name
        .trim()
        .chars()
        .filter(|c| !c.is_control() && *c != '"' && *c != '\'' && *c != ';')
        .take(48)
        .collect();
    let display_name = if display_name.is_empty() {
        "Custom Font".to_string()
    } else {
        display_name
    };

    let base_slug: String = display_name
        .to_lowercase()
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '-' })
        .collect::<String>()
        .trim_matches('-')
        .to_string();
    let base_slug = if base_slug.is_empty() {
        "font".to_string()
    } else {
        base_slug
    };
    let nonce = Utc::now().timestamp_millis();
    let id = format!("{base_slug}-{nonce:x}");
    let filename = format!("{id}.{ext}");

    let dir = fonts_dir(st.workspace_dir.as_ref());
    if let Err(e) = fs::create_dir_all(&dir) {
        return font_api_err(
            StatusCode::INTERNAL_SERVER_ERROR,
            format!("Failed to create fonts directory: {e}"),
        );
    }
    if let Err(e) = fs::write(dir.join(&filename), &body) {
        return font_api_err(
            StatusCode::INTERNAL_SERVER_ERROR,
            format!("Failed to save font file: {e}"),
        );
    }

    let entry = CustomFontEntry {
        id: id.clone(),
        name: display_name,
        filename,
        format: format.to_string(),
        mime: mime.to_string(),
        size_bytes: body.len() as u64,
        created_at: Utc::now().to_rfc3339(),
    };
    let mut entries = load_custom_fonts_manifest(st.workspace_dir.as_ref());
    entries.push(entry.clone());
    if let Err(e) = save_custom_fonts_manifest(st.workspace_dir.as_ref(), &entries) {
        return font_api_err(
            StatusCode::INTERNAL_SERVER_ERROR,
            format!("Failed to update fonts manifest: {e}"),
        );
    }

    (StatusCode::CREATED, Json(entry)).into_response()
}

async fn serve_custom_font(
    State(st): State<StudioState>,
    AxumPath(id): AxumPath<String>,
) -> Response {
    let entries = load_custom_fonts_manifest(st.workspace_dir.as_ref());
    let Some(entry) = entries.into_iter().find(|e| e.id == id) else {
        return (StatusCode::NOT_FOUND, "font not found").into_response();
    };
    let path = fonts_dir(st.workspace_dir.as_ref()).join(&entry.filename);
    let bytes = match fs::read(&path) {
        Ok(b) => b,
        Err(_) => return (StatusCode::NOT_FOUND, "font file missing").into_response(),
    };
    let mut resp = bytes.into_response();
    if let Ok(val) = HeaderValue::from_str(&entry.mime) {
        resp.headers_mut().insert(header::CONTENT_TYPE, val);
    }
    resp.headers_mut().insert(
        header::CACHE_CONTROL,
        HeaderValue::from_static("public, max-age=31536000, immutable"),
    );
    resp
}

async fn api_delete_font(
    State(st): State<StudioState>,
    AxumPath(id): AxumPath<String>,
) -> Response {
    let mut entries = load_custom_fonts_manifest(st.workspace_dir.as_ref());
    let Some(pos) = entries.iter().position(|e| e.id == id) else {
        return font_api_err(StatusCode::NOT_FOUND, "Font not found");
    };
    let removed = entries.remove(pos);
    let _ = fs::remove_file(fonts_dir(st.workspace_dir.as_ref()).join(&removed.filename));
    if let Err(e) = save_custom_fonts_manifest(st.workspace_dir.as_ref(), &entries) {
        return font_api_err(
            StatusCode::INTERNAL_SERVER_ERROR,
            format!("Failed to update fonts manifest: {e}"),
        );
    }
    Json(json!({ "deleted": removed.id })).into_response()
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
    st.lan.disable_all();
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
    (StatusCode::OK, Json(json!({ "ok": true, "path": path.to_string_lossy() }))).into_response()
}

/// Reveals a local media file in the OS file manager (for easy drag/import into TTS, audio, or
/// video apps) and returns its absolute local path on disk.
async fn api_reveal_media(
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
    let abs = path.canonicalize().unwrap_or(path);
    #[cfg(target_os = "macos")]
    {
        let _ = std::process::Command::new("open").arg("-R").arg(&abs).spawn();
    }
    #[cfg(target_os = "windows")]
    {
        let _ = std::process::Command::new("explorer")
            .arg(format!("/select,{}", abs.display()))
            .spawn();
    }
    #[cfg(all(unix, not(target_os = "macos"), not(target_os = "android")))]
    {
        if let Some(parent) = abs.parent() {
            let _ = std::process::Command::new("xdg-open").arg(parent).spawn();
        }
    }
    (
        StatusCode::OK,
        Json(json!({ "ok": true, "path": abs.to_string_lossy() })),
    )
        .into_response()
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
    let lan_status = st.lan.status();
    let port = st.loopback_port();
    let ws = st.workspace_dir.clone();
    let slug_for_task = slug.clone();
    let res = tokio::task::spawn_blocking(move || {
        export_and_publish(&ws, &slug_for_task, &req, port, Some(&lan_status))
    })
    .await;

    match res {
        Ok(Ok(outcome)) => {
            st.workspace_cache.invalidate_book(&slug).await;
            st.archive_cache.write().await.remove(&slug);
            (StatusCode::OK, Json(outcome)).into_response()
        }
        Ok(Err(e)) => (
            StatusCode::BAD_REQUEST,
            Json(json!({ "error": e.to_string() })),
        )
            .into_response(),
        Err(e) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(json!({ "error": format!("publish worker failed: {e}") })),
        )
            .into_response(),
    }
}

async fn api_book_release_info(
    State(st): State<StudioState>,
    AxumPath(slug): AxumPath<String>,
) -> Response {
    let lan_status = st.lan.status();
    match read_release_info(&st.workspace_dir, &slug, st.loopback_port(), &lan_status) {
        Ok(info) => (StatusCode::OK, Json(info)).into_response(),
        Err(e) => (
            StatusCode::BAD_REQUEST,
            Json(json!({ "error": e.to_string() })),
        )
            .into_response(),
    }
}

async fn api_published_qr(
    State(st): State<StudioState>,
    AxumPath(slug): AxumPath<String>,
) -> Response {
    let lan_status = st.lan.status();
    let Ok(info) = read_release_info(&st.workspace_dir, &slug, st.loopback_port(), &lan_status)
    else {
        return (StatusCode::NOT_FOUND, "book not found").into_response();
    };
    let target = info
        .lan_feed_url
        .or(info.network_feed_url)
        .unwrap_or(info.loopback_feed_url);
    match sync::qr_svg(&target) {
        Some(svg) => (
            [(header::CONTENT_TYPE, "image/svg+xml; charset=utf-8")],
            svg,
        )
            .into_response(),
        None => (StatusCode::INTERNAL_SERVER_ERROR, "could not encode QR").into_response(),
    }
}

#[derive(Deserialize)]
struct ShareBookQrRequest {
    /// Default `false`: strictly shares Read-Only `.oru` subscription link.
    /// Opt-in `true`: shares an authenticated LAN link that imports editable Astro source.
    #[serde(default)]
    include_source: bool,
    /// Optional Read-Only transport choice: `"auto"` (default), `"lan"` (instant local Wi-Fi),
    /// or `"remote"` (configured public internet URL).
    #[serde(default)]
    transport: Option<String>,
}

fn url_encode_query_val(s: &str) -> String {
    s.bytes()
        .map(|b| match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                (b as char).to_string()
            }
            other => format!("%{other:02X}"),
        })
        .collect()
}

fn percent_decode_str(input: &str) -> String {
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            if let Ok(hex_str) = std::str::from_utf8(&bytes[i + 1..i + 3]) {
                if let Ok(v) = u8::from_str_radix(hex_str, 16) {
                    out.push(v);
                    i += 3;
                    continue;
                }
            }
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// Generates a QR code & deep link to share an authored book.
/// - Default (`include_source: false`): strictly Read-Only (`oru://subscribe?url=...`), preferring
///   a configured public network URL and falling back seamlessly to LAN Read-Only Sharing (auto-building
///   the compiled `.oru` if needed and advising both devices to stay on the same Wi-Fi/LAN network).
/// - Opt-in (`include_source: true`): enables LAN pairing and generates an `oru://import-source?...`
///   link so the recipient receives a full editable copy with Astro source over the shared LAN.
async fn api_share_book_qr(
    State(st): State<StudioState>,
    AxumPath(slug): AxumPath<String>,
    Json(req): Json<ShareBookQrRequest>,
) -> Response {
    let Ok(clean_slug) = sanitize_slug(&slug) else {
        return (StatusCode::BAD_REQUEST, Json(json!({ "error": "invalid slug" }))).into_response();
    };
    let Ok(book) = load_book(&st.workspace_dir, &clean_slug) else {
        return (StatusCode::NOT_FOUND, Json(json!({ "error": "book not found" }))).into_response();
    };
    let has_astro_source = workspace::book_has_astro_source(&book.path);

    if req.include_source {
        if !has_astro_source {
            return (
                StatusCode::BAD_REQUEST,
                Json(json!({ "error": "This book does not have editable Astro source to share." })),
            )
                .into_response();
        }
        let _ = st.lan.enable();
        if let Err(msg) = ensure_lan_listener_running(&st).await {
            st.lan.disable();
            return (
                StatusCode::INTERNAL_SERVER_ERROR,
                Json(json!({ "error": msg })),
            )
                .into_response();
        }
        let Some((lan_origin, token)) = st.lan.lan_origin_and_pair_token() else {
            return (
                StatusCode::OK,
                Json(json!({
                    "ok": false,
                    "title": book.meta.title,
                    "edition": book.meta.edition,
                    "mode": "source",
                    "can_include_source": true,
                    "same_network_required": true,
                    "lan_unavailable": true,
                    "notice": "No active Wi-Fi/LAN network IP was detected. Connect both devices to the same Wi-Fi network or hotspot to share the editable Astro source."
                })),
            )
                .into_response();
        };
        let share_url = format!(
            "oru://import-source?url={}&slug={}&pair={}",
            url_encode_query_val(&lan_origin),
            url_encode_query_val(&clean_slug),
            url_encode_query_val(&token),
        );
        let qr_svg = sync::qr_svg(&share_url);
        return (
            StatusCode::OK,
            Json(json!({
                "ok": true,
                "title": book.meta.title,
                "edition": book.meta.edition,
                "mode": "source",
                "transport": "lan",
                "can_include_source": true,
                "same_network_required": true,
                "share_url": share_url,
                "raw_url": share_url,
                "qr_svg": qr_svg,
                "notice": "Sharing editable Astro source over LAN. Both devices must be on the same Wi-Fi / LAN network to import this book."
            })),
        )
            .into_response();
    }

    // Default: strict Read-Only subscription sharing!
    let mut info = match read_release_info(&st.workspace_dir, &clean_slug, st.loopback_port(), &st.lan.status()) {
        Ok(i) => i,
        Err(e) => {
            return (
                StatusCode::BAD_REQUEST,
                Json(json!({ "error": e.to_string() })),
            )
                .into_response()
        }
    };

    let has_remote_link = info.network_feed_url.is_some();
    let requested_transport = req
        .transport
        .as_deref()
        .map(|s| s.trim().to_ascii_lowercase())
        .unwrap_or_else(|| "auto".to_string());

    if requested_transport == "remote" && !has_remote_link {
        return (
            StatusCode::OK,
            Json(json!({
                "ok": false,
                "title": book.meta.title,
                "edition": info.published_edition.unwrap_or(book.meta.edition),
                "mode": "readonly",
                "transport": "remote",
                "has_remote_link": false,
                "needs_remote_setup": true,
                "can_include_source": has_astro_source,
                "same_network_required": false,
                "notice": "No remote public link is configured yet. Open Publish & Sync Settings to add a Public Subscription Base URL for sharing over the internet."
            })),
        )
            .into_response();
    }

    // Use the configured public network subscription URL when requested (`"remote"` or `"auto"`).
    if requested_transport != "lan" {
        if let Some(net_feed) = info.network_feed_url.clone() {
            let share_url = oru_maker_core::subscribe_deep_link(&net_feed);
            let qr_svg = sync::qr_svg(&share_url);
            return (
                StatusCode::OK,
                Json(json!({
                    "ok": true,
                    "title": book.meta.title,
                    "edition": info.published_edition.unwrap_or(book.meta.edition),
                    "mode": "readonly",
                    "transport": "network",
                    "has_remote_link": true,
                    "can_include_source": has_astro_source,
                    "same_network_required": false,
                    "share_url": share_url,
                    "raw_url": net_feed,
                    "qr_svg": qr_svg,
                    "notice": "Internet link is active — anyone with this link can subscribe and receive offline updates from anywhere."
                })),
            )
                .into_response();
        }
    }

    // Instant Local Wi-Fi / LAN Read-Only Share -> auto-build compiled `.oru` if needed and start LAN listener!
    if !info.has_release || info.out_feed_path.is_none() {
        let pub_req = PublishRequest {
            mode: "instant".to_string(),
            single_html: false,
            sync_remote: false,
            bump_edition: Some(false),
            changelog: None,
            include_upcoming: false,
        };
        let ws = st.workspace_dir.clone();
        let slug_copy = clean_slug.clone();
        let port = st.loopback_port();
        let lan_snap = st.lan.status();
        let built = tokio::task::spawn_blocking(move || {
            export_and_publish(&ws, &slug_copy, &pub_req, port, Some(&lan_snap))
        })
        .await;
        if let Err(e) = built.map_err(|e| e.to_string()).and_then(|r| r.map_err(|e| e.to_string())) {
            return (
                StatusCode::INTERNAL_SERVER_ERROR,
                Json(json!({ "error": format!("Could not build read-only .oru release: {e}") })),
            )
                .into_response();
        }
    }

    // Make sure this book allows LAN read-only sharing and start the read-only LAN listener.
    let _ = st.lan.enable_readonly_share();
    if let Err(msg) = ensure_lan_listener_running(&st).await {
        return (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(json!({ "error": msg })),
        )
            .into_response();
    }
    let lan_status = st.lan.status();
    if let Ok(refreshed) = read_release_info(&st.workspace_dir, &clean_slug, st.loopback_port(), &lan_status) {
        info = refreshed;
    }

    if let Some(lan_feed) = info.lan_feed_url {
        let share_url = oru_maker_core::subscribe_deep_link(&lan_feed);
        let qr_svg = sync::qr_svg(&share_url);
        return (
            StatusCode::OK,
            Json(json!({
                "ok": true,
                "title": book.meta.title,
                "edition": info.published_edition.unwrap_or(book.meta.edition),
                "mode": "readonly",
                "transport": "lan",
                "has_remote_link": has_remote_link,
                "can_include_source": has_astro_source,
                "same_network_required": true,
                "share_url": share_url,
                "raw_url": lan_feed,
                "qr_svg": qr_svg,
                "notice": "Keep both devices on the same network to receive updates."
            })),
        )
            .into_response();
    }

    (
        StatusCode::OK,
        Json(json!({
            "ok": false,
            "title": book.meta.title,
            "edition": info.published_edition.unwrap_or(book.meta.edition),
            "mode": "readonly",
            "transport": "lan",
            "has_remote_link": has_remote_link,
            "can_include_source": has_astro_source,
            "same_network_required": true,
            "lan_unavailable": true,
            "notice": "No active Wi-Fi/LAN IP was detected on this device. Connect to a Wi-Fi network or hotspot for instant local sharing, or configure a Remote Link in Publish & Sync Settings."
        })),
    )
        .into_response()
}

/// Generates a Read-Only QR code to share a received/subscribed `.oru` book.
async fn api_share_subscription_qr(
    State(st): State<StudioState>,
    AxumPath(id): AxumPath<String>,
) -> Response {
    let Ok(sub) = get_subscription(&st.workspace_dir, &id) else {
        return (
            StatusCode::NOT_FOUND,
            Json(json!({ "error": "subscription not found" })),
        )
            .into_response();
    };

    // If the subscription already points to a public network HTTPS link, share it directly!
    if sub.source_kind == "network" {
        let share_url = oru_maker_core::subscribe_deep_link(&sub.source);
        let qr_svg = sync::qr_svg(&share_url);
        return (
            StatusCode::OK,
            Json(json!({
                "ok": true,
                "title": sub.title,
                "edition": sub.installed_edition.or(sub.available_edition).unwrap_or_default(),
                "mode": "readonly",
                "transport": "network",
                "can_include_source": false,
                "same_network_required": false,
                "share_url": share_url,
                "raw_url": sub.source,
                "qr_svg": qr_svg,
                "notice": "Anyone with this link can subscribe and receive offline editions from anywhere."
            })),
        )
            .into_response();
    }

    // Local/LAN-only received book: re-share compiled Read-Only `.oru` over LAN!
    let Ok(oru_path) = received_oru_path(&st.workspace_dir, &sub.id) else {
        return (StatusCode::BAD_REQUEST, Json(json!({ "error": "invalid subscription id" }))).into_response();
    };
    if !oru_path.is_file() {
        return (
            StatusCode::BAD_REQUEST,
            Json(json!({ "error": "Receive/download this book first before sharing it over LAN." })),
        )
            .into_response();
    }

    let _ = st.lan.enable_readonly_share();
    if let Err(msg) = ensure_lan_listener_running(&st).await {
        return (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(json!({ "error": msg })),
        )
            .into_response();
    }
    let lan_status = st.lan.status();
    if let Some(lan_ip) = lan_status.lan_ip {
        let lan_feed = format!(
            "http://{lan_ip}:{}/published-received/{}/oru-feed.json",
            lan_status.port, sub.id
        );
        let share_url = oru_maker_core::subscribe_deep_link(&lan_feed);
        let qr_svg = sync::qr_svg(&share_url);
        return (
            StatusCode::OK,
            Json(json!({
                "ok": true,
                "title": sub.title,
                "edition": sub.installed_edition.or(sub.available_edition).unwrap_or_default(),
                "mode": "readonly",
                "transport": "lan",
                "has_remote_link": false,
                "can_include_source": false,
                "same_network_required": true,
                "share_url": share_url,
                "raw_url": lan_feed,
                "qr_svg": qr_svg,
                "notice": "Keep both devices on the same network to receive updates."
            })),
        )
            .into_response();
    }

    (
        StatusCode::OK,
        Json(json!({
            "ok": false,
            "title": sub.title,
            "edition": sub.installed_edition.or(sub.available_edition).unwrap_or_default(),
            "mode": "readonly",
            "transport": "lan",
            "can_include_source": false,
            "same_network_required": true,
            "lan_unavailable": true,
            "notice": "No public link is configured and no Wi-Fi/LAN IP was detected. Connect both devices to the same Wi-Fi network or hotspot to share this book."
        })),
    )
        .into_response()
}

/// Serves a dynamically generated `oru-feed.json` for a locally-received Read-Only `.oru` book.
async fn serve_published_received_feed(
    State(st): State<StudioState>,
    AxumPath(id): AxumPath<String>,
    headers: HeaderMap,
) -> Response {
    let Ok(sub) = get_subscription(&st.workspace_dir, &id) else {
        return (StatusCode::NOT_FOUND, "subscription not found").into_response();
    };
    let Ok(oru_path) = received_oru_path(&st.workspace_dir, &sub.id) else {
        return (StatusCode::BAD_REQUEST, "invalid id").into_response();
    };
    if !oru_path.is_file() {
        return (StatusCode::NOT_FOUND, "received .oru not downloaded").into_response();
    }
    let path_clone = oru_path.clone();
    let meta_res = tokio::task::spawn_blocking(move || -> std::result::Result<(oru_format::Manifest, u64, String), String> {
        let arc = OruArchive::open(&path_clone).map_err(|e| e.to_string())?;
        let manifest = arc.manifest().clone();
        drop(arc);
        let size = std::fs::metadata(&path_clone).map_err(|e| e.to_string())?.len();
        let sha = oru_format::sha256_file(&path_clone).map_err(|e| e.to_string())?;
        Ok((manifest, size, sha))
    })
    .await;

    let Ok(Ok((manifest, size_bytes, sha256))) = meta_res else {
        return (StatusCode::INTERNAL_SERVER_ERROR, "failed to inspect .oru").into_response();
    };

    let origin = request_origin_from_headers(&headers, st.loopback_port());
    let now = workspace::now_rfc3339();
    let feed = OruFeed {
        oru_feed_version: oru_format::ORU_FEED_VERSION.to_string(),
        feed_id: format!("{}.reshare", manifest.id),
        title: manifest.title.clone(),
        description: manifest.description.clone(),
        authors: manifest
            .authors
            .iter()
            .map(|a| oru_format::FeedAuthor {
                name: a.name.clone(),
                url: a.url.clone(),
            })
            .collect(),
        language: Some(manifest.default_locale.clone()),
        dir: manifest.locales.get(&manifest.default_locale).map(|l| l.dir.clone()),
        cover_url: None,
        updated_at: now.clone(),
        interactions: None,
        tags: sub.tags.clone(),
        recommends: sub.recommends.clone(),
        items: vec![oru_format::FeedItem {
            id: manifest.id,
            title: manifest.title,
            edition: manifest.edition,
            published_at: manifest.published_at.unwrap_or(now),
            changelog: sub.available_changelog,
            download_url: format!("{origin}/published-received/{}/{}.oru", sub.id, sub.id),
            size_bytes,
            sha256,
            sync_manifest_url: None,
            sync_manifest_sha256: None,
        }],
    };

    let mut h = HeaderMap::new();
    h.insert(header::CONTENT_TYPE, HeaderValue::from_static("application/json; charset=utf-8"));
    h.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-cache"));
    match serde_json::to_vec_pretty(&feed) {
        Ok(body) => (StatusCode::OK, h, body).into_response(),
        Err(_) => (StatusCode::INTERNAL_SERVER_ERROR, "serialize error").into_response(),
    }
}

async fn serve_published_received_oru(
    State(st): State<StudioState>,
    method: Method,
    AxumPath((id, filename)): AxumPath<(String, String)>,
    headers: HeaderMap,
) -> Response {
    let Ok(oru_path) = received_oru_path(&st.workspace_dir, &id) else {
        return (StatusCode::BAD_REQUEST, "invalid id").into_response();
    };
    let expected = format!("{id}.oru");
    if filename != expected {
        return (StatusCode::NOT_FOUND, "only compiled .oru is shared").into_response();
    }
    let Ok(fh) = tokio::fs::File::open(&oru_path).await else {
        return (StatusCode::NOT_FOUND, "received .oru not found").into_response();
    };
    let Ok(meta) = fh.metadata().await else {
        return (StatusCode::NOT_FOUND, "received .oru not found").into_response();
    };
    let total_size = meta.len();
    let mut base_headers = HeaderMap::new();
    base_headers.insert(header::CONTENT_TYPE, HeaderValue::from_static("application/vnd.oru+zip"));
    base_headers.insert(header::ACCEPT_RANGES, HeaderValue::from_static("bytes"));
    base_headers.insert(header::X_CONTENT_TYPE_OPTIONS, HeaderValue::from_static("nosniff"));
    if method == Method::HEAD {
        if let Ok(v) = HeaderValue::from_str(&total_size.to_string()) {
            base_headers.insert(header::CONTENT_LENGTH, v);
        }
        return (StatusCode::OK, base_headers, axum::body::Body::empty()).into_response();
    }
    if let Some(range_val) = headers.get(header::RANGE).and_then(|v| v.to_str().ok()) {
        if let Ok((start, end)) = parse_http_range_header(range_val, total_size) {
            let slice_len = end - start + 1;
            if let Ok(stream) = cache::FileRangeStream::open_slice(fh, start, slice_len).await {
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
        }
        return (StatusCode::RANGE_NOT_SATISFIABLE, "invalid range").into_response();
    }
    let Ok(stream) = cache::FileRangeStream::open_slice(fh, 0, total_size).await else {
        return (StatusCode::INTERNAL_SERVER_ERROR, "stream failed").into_response();
    };
    if let Ok(v) = HeaderValue::from_str(&total_size.to_string()) {
        base_headers.insert(header::CONTENT_LENGTH, v);
    }
    (StatusCode::OK, base_headers, axum::body::Body::from_stream(stream)).into_response()
}

#[derive(Deserialize)]
struct CustomCssBody {
    css: String,
}

async fn api_get_custom_css(
    State(st): State<StudioState>,
    AxumPath(slug): AxumPath<String>,
) -> Response {
    match workspace::read_book_custom_css(&st.workspace_dir, &slug) {
        Ok(css) => (StatusCode::OK, Json(json!({ "slug": slug, "css": css }))).into_response(),
        Err(e) => (StatusCode::NOT_FOUND, Json(json!({ "error": e.to_string() }))).into_response(),
    }
}

async fn api_put_custom_css(
    State(st): State<StudioState>,
    AxumPath(slug): AxumPath<String>,
    Json(body): Json<CustomCssBody>,
) -> Response {
    match workspace::save_book_custom_css(&st.workspace_dir, &slug, &body.css) {
        Ok(css) => (StatusCode::OK, Json(json!({ "ok": true, "slug": slug, "css": css }))).into_response(),
        Err(e) => (StatusCode::BAD_REQUEST, Json(json!({ "error": e.to_string() }))).into_response(),
    }
}

async fn api_export_book_source_zip(
    State(st): State<StudioState>,
    AxumPath(slug): AxumPath<String>,
) -> Response {
    match workspace::export_book_source_zip(&st.workspace_dir, &slug) {
        Ok(bytes) => {
            let safe_slug: String = slug
                .chars()
                .filter(|c| c.is_ascii_alphanumeric() || *c == '-' || *c == '_')
                .collect();
            let filename = format!(
                "{}.oru-source.zip",
                if safe_slug.is_empty() { "book" } else { &safe_slug }
            );
            let mut headers = HeaderMap::new();
            headers.insert(header::CONTENT_TYPE, HeaderValue::from_static("application/zip"));
            if let Ok(val) = HeaderValue::from_str(&format!("attachment; filename=\"{filename}\"")) {
                headers.insert(header::CONTENT_DISPOSITION, val);
            }
            (StatusCode::OK, headers, bytes).into_response()
        }
        Err(e) => (StatusCode::BAD_REQUEST, Json(json!({ "error": e.to_string() }))).into_response(),
    }
}

#[derive(Deserialize, Default)]
struct ImportSourceZipQuery {
    slug: Option<String>,
}

async fn api_import_book_source_zip(
    State(st): State<StudioState>,
    Query(q): Query<ImportSourceZipQuery>,
    body: bytes::Bytes,
) -> Response {
    if body.is_empty() {
        return (
            StatusCode::BAD_REQUEST,
            Json(json!({ "error": "empty source .zip body" })),
        )
            .into_response();
    }
    match workspace::import_book_source_zip(&st.workspace_dir, &body, q.slug.as_deref()) {
        Ok(detail) => {
            st.workspace_cache.invalidate_book(&detail.meta.slug).await;
            (
                StatusCode::CREATED,
                Json(json!({
                    "ok": true,
                    "slug": detail.meta.slug,
                    "title": detail.meta.title,
                    "book": detail,
                })),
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
struct ImportSourceRequest {
    source_link: String,
}

/// Imports a single editable Astro book from a peer Oru Studio over LAN using an
/// `oru://import-source?url=<base>&slug=<slug>&pair=<token>` link generated when the author
/// explicitly opted into sharing the editable source via QR.
async fn api_import_source_book(
    State(st): State<StudioState>,
    Json(req): Json<ImportSourceRequest>,
) -> Response {
    let trimmed = req.source_link.trim();
    let Some(query) = trimmed
        .strip_prefix("oru://import-source")
        .and_then(|r| r.split_once('?').map(|(_, q)| q))
    else {
        return (
            StatusCode::BAD_REQUEST,
            Json(json!({ "error": "Expected an oru://import-source?url=...&slug=...&pair=... link" })),
        )
            .into_response();
    };

    let mut base_url = String::new();
    let mut raw_slug = String::new();
    let mut pair_token = String::new();
    for pair in query.split('&') {
        if let Some(v) = pair.strip_prefix("url=") {
            base_url = percent_decode_str(v).trim_end_matches('/').to_string();
        } else if let Some(v) = pair.strip_prefix("slug=") {
            raw_slug = percent_decode_str(v);
        } else if let Some(v) = pair.strip_prefix("pair=") {
            pair_token = percent_decode_str(v);
        }
    }

    let Ok(slug) = sanitize_slug(&raw_slug) else {
        return (StatusCode::BAD_REQUEST, Json(json!({ "error": "invalid book slug in source link" }))).into_response();
    };
    if !(base_url.starts_with("http://") || base_url.starts_with("https://")) || pair_token.is_empty() {
        return (
            StatusCode::BAD_REQUEST,
            Json(json!({ "error": "missing host URL or pairing token in source link" })),
        )
            .into_response();
    }

    let Ok(client) = network::build_http_client(&st.workspace_dir, Duration::from_secs(60))
    else {
        return (StatusCode::INTERNAL_SERVER_ERROR, Json(json!({ "error": "HTTP client error" }))).into_response();
    };

    let manifest_resp = match client
        .get(format!("{base_url}/api/sync/manifest"))
        .header("x-oru-pair", &pair_token)
        .send()
        .await
    {
        Ok(r) => r,
        Err(e) => {
            return (
                StatusCode::BAD_REQUEST,
                Json(json!({ "error": format!("Could not reach author device on LAN (make sure both devices are on the same Wi-Fi network): {e}") })),
            )
                .into_response()
        }
    };
    if !manifest_resp.status().is_success() {
        return (
            StatusCode::BAD_REQUEST,
            Json(json!({ "error": format!("Peer rejected source import (HTTP {}): ask the author to refresh the QR code", manifest_resp.status()) })),
        )
            .into_response();
    }

    let manifest: sync::SyncManifest = match manifest_resp.json().await {
        Ok(m) => m,
        Err(e) => {
            return (
                StatusCode::BAD_REQUEST,
                Json(json!({ "error": format!("Invalid peer manifest: {e}") })),
            )
                .into_response()
        }
    };

    let prefix = format!("{slug}/");
    let book_files: Vec<sync::SyncFile> = manifest
        .files
        .into_iter()
        .filter(|f| f.path.starts_with(&prefix))
        .collect();
    if book_files.is_empty() {
        return (
            StatusCode::NOT_FOUND,
            Json(json!({ "error": format!("No source files found for book '{slug}' on the peer device") })),
        )
            .into_response();
    }

    let mut files_imported = 0usize;
    let mut bytes_imported = 0u64;
    for f in &book_files {
        let Ok(dest) = sync::resolve_in_workspace(&st.workspace_dir, &f.path) else {
            continue;
        };
        // Skip files already present locally with identical SHA-256!
        if dest.is_file() {
            if let Ok(local_sha) = oru_format::sha256_file(&dest) {
                if local_sha.eq_ignore_ascii_case(&f.sha256) {
                    continue;
                }
            }
        }
        let file_resp = match client
            .get(format!("{base_url}/api/sync/file"))
            .query(&[("path", f.path.as_str())])
            .header("x-oru-pair", &pair_token)
            .send()
            .await
        {
            Ok(r) if r.status().is_success() => r,
            Ok(r) => {
                return (
                    StatusCode::BAD_REQUEST,
                    Json(json!({ "error": format!("Failed to fetch '{}' (HTTP {})", f.path, r.status()) })),
                )
                    .into_response()
            }
            Err(e) => {
                return (
                    StatusCode::BAD_REQUEST,
                    Json(json!({ "error": format!("Network error fetching '{}': {e}", f.path) })),
                )
                    .into_response()
            }
        };
        let bytes = match file_resp.bytes().await {
            Ok(b) => b,
            Err(e) => {
                return (
                    StatusCode::BAD_REQUEST,
                    Json(json!({ "error": format!("Failed to read '{}': {e}", f.path) })),
                )
                    .into_response()
            }
        };
        let actual = oru_format::sha256_hex(&bytes);
        if !actual.eq_ignore_ascii_case(&f.sha256) {
            return (
                StatusCode::BAD_REQUEST,
                Json(json!({ "error": format!("Checksum mismatch for '{}'", f.path) })),
            )
                .into_response();
        }
        if let Some(parent) = dest.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        if let Err(e) = std::fs::write(&dest, &bytes) {
            return (
                StatusCode::INTERNAL_SERVER_ERROR,
                Json(json!({ "error": format!("Could not write '{}': {e}", f.path) })),
            )
                .into_response();
        }
        files_imported += 1;
        bytes_imported += bytes.len() as u64;
    }

    st.workspace_cache.invalidate_book(&slug).await;
    let title = load_book(&st.workspace_dir, &slug)
        .map(|b| b.meta.title)
        .unwrap_or_else(|_| slug.clone());

    (
        StatusCode::OK,
        Json(json!({
            "ok": true,
            "slug": slug,
            "title": title,
            "files_imported": files_imported,
            "bytes_imported": bytes_imported,
        })),
    )
        .into_response()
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
        bump_edition: Some(false),
        changelog: None,
        include_upcoming: false,
    };
    let lan_status = st.lan.status();
    let port = st.loopback_port();
    let ws = st.workspace_dir.clone();
    let slug_for_task = slug.clone();
    let res = tokio::task::spawn_blocking(move || {
        export_and_publish(&ws, &slug_for_task, &req, port, Some(&lan_status))
    })
    .await;

    match res {
        Ok(Ok(outcome)) => {
            st.archive_cache.write().await.remove(&slug);
            (
                StatusCode::OK,
                Json(json!({
                    "ok": true,
                    "entry": outcome.pack.audit.manifest.entry,
                    "manifest": outcome.pack.audit.manifest,
                    "sha256": outcome.pack.sha256,
                    "size_bytes": outcome.pack.size_bytes,
                })),
            )
                .into_response()
        }
        Ok(Err(e)) => (
            StatusCode::BAD_REQUEST,
            Json(json!({ "error": e.to_string() })),
        )
            .into_response(),
        Err(e) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(json!({ "error": format!("build worker failed: {e}") })),
        )
            .into_response(),
    }
}

// ── Strict Read-Only Published Release Distribution (`/published/{slug}/...`) ──
//
// Serves ONLY compiled release outputs from `<book>/out/` (`oru-feed.json`, `oru-sync.json`,
// `objects/<ab>/<hash>`, and `<slug>.oru`). Raw Astro/Studio source (`src/`, `oru-book.json`,
// `public/`) is NEVER accessible here.

fn request_origin_from_headers(headers: &HeaderMap, fallback_port: u16) -> String {
    if let Some(host) = headers.get(header::HOST).and_then(|v| v.to_str().ok()) {
        let host = host.trim();
        if !host.is_empty() && !host.contains('/') && !host.contains('\\') {
            return format!("http://{host}");
        }
    }
    format!("http://127.0.0.1:{fallback_port}")
}

async fn serve_published_feed(
    State(st): State<StudioState>,
    AxumPath(slug): AxumPath<String>,
    headers: HeaderMap,
) -> Response {
    let Ok(clean) = sanitize_slug(&slug) else {
        return (StatusCode::BAD_REQUEST, "invalid slug").into_response();
    };
    let feed_path = st
        .workspace_dir
        .join(&clean)
        .join("out")
        .join("oru-feed.json");
    let Ok(bytes) = tokio::fs::read(&feed_path).await else {
        return (
            StatusCode::NOT_FOUND,
            "No published release yet — the author must click Publish New Release first.",
        )
            .into_response();
    };
    let Ok(mut feed) = serde_json::from_slice::<OruFeed>(&bytes) else {
        return (StatusCode::INTERNAL_SERVER_ERROR, "invalid feed json").into_response();
    };

    // Dynamically rewrite download & sync URLs to the caller's origin so both loopback
    // (`127.0.0.1:3350`) and LAN (`192.168.x.x:3351`) recipients resolve directly to this host!
    let origin = request_origin_from_headers(&headers, st.loopback_port());
    let base = format!("{origin}/published/{clean}");
    let has_sync = st
        .workspace_dir
        .join(&clean)
        .join("out")
        .join("oru-sync.json")
        .is_file();
    for item in &mut feed.items {
        item.download_url = format!("{base}/{clean}.oru");
        if has_sync {
            item.sync_manifest_url = Some(format!("{base}/oru-sync.json"));
        }
    }

    let mut h = HeaderMap::new();
    h.insert(
        header::CONTENT_TYPE,
        HeaderValue::from_static("application/json; charset=utf-8"),
    );
    h.insert(
        header::CACHE_CONTROL,
        HeaderValue::from_static("no-cache"),
    );
    h.insert(header::X_CONTENT_TYPE_OPTIONS, HeaderValue::from_static("nosniff"));
    match serde_json::to_vec_pretty(&feed) {
        Ok(body) => (StatusCode::OK, h, body).into_response(),
        Err(_) => (StatusCode::INTERNAL_SERVER_ERROR, "serialize error").into_response(),
    }
}

async fn serve_published_sync_manifest(
    State(st): State<StudioState>,
    AxumPath(slug): AxumPath<String>,
) -> Response {
    let Ok(clean) = sanitize_slug(&slug) else {
        return (StatusCode::BAD_REQUEST, "invalid slug").into_response();
    };
    let path = st
        .workspace_dir
        .join(&clean)
        .join("out")
        .join("oru-sync.json");
    match tokio::fs::read(&path).await {
        Ok(bytes) => {
            let mut h = HeaderMap::new();
            h.insert(
                header::CONTENT_TYPE,
                HeaderValue::from_static("application/json; charset=utf-8"),
            );
            h.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-cache"));
            h.insert(header::X_CONTENT_TYPE_OPTIONS, HeaderValue::from_static("nosniff"));
            (StatusCode::OK, h, bytes).into_response()
        }
        Err(_) => (StatusCode::NOT_FOUND, "oru-sync.json not found").into_response(),
    }
}

async fn serve_published_object(
    State(st): State<StudioState>,
    AxumPath((slug, shard, hash)): AxumPath<(String, String, String)>,
) -> Response {
    let Ok(clean) = sanitize_slug(&slug) else {
        return (StatusCode::BAD_REQUEST, "invalid slug").into_response();
    };
    if shard.len() != 2
        || hash.len() != 64
        || !shard.chars().all(|c| c.is_ascii_hexdigit())
        || !hash.chars().all(|c| c.is_ascii_hexdigit())
        || !hash.to_ascii_lowercase().starts_with(&shard.to_ascii_lowercase())
    {
        return (StatusCode::BAD_REQUEST, "invalid content-addressed object hash").into_response();
    }
    let path = st
        .workspace_dir
        .join(&clean)
        .join("out")
        .join("objects")
        .join(shard.to_ascii_lowercase())
        .join(hash.to_ascii_lowercase());
    match tokio::fs::read(&path).await {
        Ok(bytes) => {
            let mut h = HeaderMap::new();
            h.insert(
                header::CONTENT_TYPE,
                HeaderValue::from_static("application/octet-stream"),
            );
            h.insert(
                header::CACHE_CONTROL,
                HeaderValue::from_static("public, max-age=31536000, immutable"),
            );
            h.insert(header::X_CONTENT_TYPE_OPTIONS, HeaderValue::from_static("nosniff"));
            (StatusCode::OK, h, bytes).into_response()
        }
        Err(_) => (StatusCode::NOT_FOUND, "object not found").into_response(),
    }
}

async fn serve_published_oru(
    State(st): State<StudioState>,
    method: Method,
    AxumPath((slug, filename)): AxumPath<(String, String)>,
    headers: HeaderMap,
) -> Response {
    let Ok(clean) = sanitize_slug(&slug) else {
        return (StatusCode::BAD_REQUEST, "invalid slug").into_response();
    };
    let expected = format!("{clean}.oru");
    if filename != expected {
        return (
            StatusCode::NOT_FOUND,
            "Only the compiled .oru archive is exposed on /published/",
        )
            .into_response();
    }
    let path = st.workspace_dir.join(&clean).join("out").join(&expected);
    let Ok(fh) = tokio::fs::File::open(&path).await else {
        return (StatusCode::NOT_FOUND, "published .oru not found").into_response();
    };
    let Ok(meta) = fh.metadata().await else {
        return (StatusCode::NOT_FOUND, "published .oru not found").into_response();
    };
    let total_size = meta.len();
    let mtime_secs = meta
        .modified()
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let etag = format!("W/\"{total_size}-{mtime_secs}\"");

    let mut base_headers = HeaderMap::new();
    base_headers.insert(
        header::CONTENT_TYPE,
        HeaderValue::from_static("application/vnd.oru+zip"),
    );
    base_headers.insert(header::ACCEPT_RANGES, HeaderValue::from_static("bytes"));
    base_headers.insert(
        header::CACHE_CONTROL,
        HeaderValue::from_static("no-cache"),
    );
    if let Ok(v) = HeaderValue::from_str(&etag) {
        base_headers.insert(header::ETAG, v);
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
            return (StatusCode::RANGE_NOT_SATISFIABLE, "empty archive").into_response();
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

// ── Recipient Read-Only Subscriptions & Built-in Read-Only Viewer ─────────────

async fn api_get_storage_settings(State(st): State<StudioState>) -> impl IntoResponse {
    Json(storage::storage_overview(&st.workspace_dir))
}

async fn api_put_storage_settings(
    State(st): State<StudioState>,
    Json(cfg): Json<storage::DataAndStorageConfig>,
) -> Response {
    match storage::save_storage_config(&st.workspace_dir, &cfg) {
        Ok(saved) => (StatusCode::OK, Json(saved)).into_response(),
        Err(e) => (StatusCode::BAD_REQUEST, Json(json!({ "error": e.to_string() }))).into_response(),
    }
}

async fn api_cleanup_storage(State(st): State<StudioState>) -> Response {
    match storage::cleanup_storage(&st.workspace_dir, chrono::Utc::now()) {
        Ok(rep) => (StatusCode::OK, Json(rep)).into_response(),
        Err(e) => (StatusCode::BAD_REQUEST, Json(json!({ "error": e.to_string() }))).into_response(),
    }
}

#[derive(Deserialize, Default)]
struct ResetStorageRequest {
    #[serde(default)]
    subscription_id: Option<String>,
}

async fn api_reset_storage(
    State(st): State<StudioState>,
    body: Option<Json<ResetStorageRequest>>,
) -> Response {
    let sub_id = body.and_then(|Json(b)| b.subscription_id);
    match storage::reset_media_cache(&st.workspace_dir, sub_id.as_deref()) {
        Ok(rep) => (StatusCode::OK, Json(rep)).into_response(),
        Err(e) => (StatusCode::BAD_REQUEST, Json(json!({ "error": e.to_string() }))).into_response(),
    }
}

async fn api_get_subscription_storage(
    State(st): State<StudioState>,
    AxumPath(id): AxumPath<String>,
) -> Response {
    let clean = match sanitize_sub_id_public(&id) {
        Some(v) => v,
        None => return (StatusCode::BAD_REQUEST, Json(json!({ "error": "invalid subscription id" }))).into_response(),
    };
    let overview = storage::storage_overview(&st.workspace_dir);
    let Some(info) = overview.subscriptions.into_iter().find(|s| s.id == clean) else {
        return (StatusCode::NOT_FOUND, Json(json!({ "error": "subscription not found" }))).into_response();
    };
    (StatusCode::OK, Json(json!({ "config": overview.config, "subscription": info, "totals": overview.totals }))).into_response()
}

fn sanitize_sub_id_public(raw: &str) -> Option<String> {
    let s = raw.trim();
    if s.is_empty() || s.len() > 96 || !s.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_') {
        None
    } else {
        Some(s.to_string())
    }
}

async fn api_put_subscription_storage(
    State(st): State<StudioState>,
    AxumPath(id): AxumPath<String>,
    Json(req): Json<UpdateSubscriptionStorageRequest>,
) -> Response {
    match update_subscription_storage(&st.workspace_dir, &id, &req) {
        Ok(sub) => (StatusCode::OK, Json(sub)).into_response(),
        Err(e) => (StatusCode::BAD_REQUEST, Json(json!({ "error": e.to_string() }))).into_response(),
    }
}

async fn api_mark_subscription_read(
    State(st): State<StudioState>,
    AxumPath(id): AxumPath<String>,
    body: Option<Json<MarkReadRequest>>,
) -> Response {
    let req = body.map(|Json(b)| b).unwrap_or_default();
    match mark_subscription_read(&st.workspace_dir, &id, &req) {
        Ok(sub) => (StatusCode::OK, Json(sub)).into_response(),
        Err(e) => (StatusCode::BAD_REQUEST, Json(json!({ "error": e.to_string() }))).into_response(),
    }
}

#[derive(Deserialize)]
struct FetchAssetRequest {
    path: String,
}

async fn api_fetch_subscription_asset(
    State(st): State<StudioState>,
    AxumPath(id): AxumPath<String>,
    Json(req): Json<FetchAssetRequest>,
) -> Response {
    let Ok(client) = network::build_http_client(&st.workspace_dir, Duration::from_secs(60)) else {
        return (StatusCode::INTERNAL_SERVER_ERROR, Json(json!({ "error": "HTTP client error" }))).into_response();
    };
    match storage::fetch_omitted_asset(&client, &st.workspace_dir, &id, &req.path).await {
        Ok(asset) => (StatusCode::OK, Json(asset)).into_response(),
        Err(e) => (StatusCode::BAD_REQUEST, Json(json!({ "error": e.to_string() }))).into_response(),
    }
}

fn mime_from_filename(name: &str) -> &'static str {
    let lower = name.to_ascii_lowercase();
    if lower.ends_with(".png") { "image/png" }
    else if lower.ends_with(".jpg") || lower.ends_with(".jpeg") { "image/jpeg" }
    else if lower.ends_with(".webp") { "image/webp" }
    else if lower.ends_with(".gif") { "image/gif" }
    else if lower.ends_with(".svg") { "image/svg+xml" }
    else if lower.ends_with(".mp3") { "audio/mpeg" }
    else if lower.ends_with(".ogg") || lower.ends_with(".oga") { "audio/ogg" }
    else if lower.ends_with(".opus") { "audio/opus" }
    else if lower.ends_with(".wav") { "audio/wav" }
    else if lower.ends_with(".m4a") { "audio/mp4" }
    else if lower.ends_with(".mp4") || lower.ends_with(".m4v") { "video/mp4" }
    else if lower.ends_with(".webm") { "video/webm" }
    else if lower.ends_with(".pdf") { "application/pdf" }
    else if lower.ends_with(".woff2") { "font/woff2" }
    else { "application/octet-stream" }
}

async fn api_subscription_feed_media(
    State(st): State<StudioState>,
    AxumPath((id, filename)): AxumPath<(String, String)>,
) -> Response {
    let Some(clean_id) = sanitize_sub_id_public(&id) else {
        return (StatusCode::BAD_REQUEST, "invalid subscription id").into_response();
    };
    if filename.is_empty() || filename.contains('/') || filename.contains('\\') || filename.contains("..") {
        return (StatusCode::BAD_REQUEST, "invalid media filename").into_response();
    }
    let path = storage::feed_media_path(&st.workspace_dir, &clean_id, &filename);
    match tokio::fs::read(&path).await {
        Ok(bytes) => {
            let mut h = HeaderMap::new();
            h.insert(header::CONTENT_TYPE, HeaderValue::from_static(mime_from_filename(&filename)));
            h.insert(header::CACHE_CONTROL, HeaderValue::from_static("private, max-age=3600"));
            h.insert(header::X_CONTENT_TYPE_OPTIONS, HeaderValue::from_static("nosniff"));
            (StatusCode::OK, h, bytes).into_response()
        }
        Err(_) => {
            // If the asset is omitted, return a friendly SVG placeholder instead of a broken 404.
            let is_omitted = storage::load_omitted(&st.workspace_dir, &clean_id)
                .iter()
                .any(|a| a.path == format!("feed-media/{filename}"));
            if is_omitted && mime_from_filename(&filename).starts_with("image/") {
                let svg = "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"640\" height=\"360\" viewBox=\"0 0 640 360\"><rect width=\"640\" height=\"360\" rx=\"18\" fill=\"#0f172a\"/><text x=\"320\" y=\"175\" text-anchor=\"middle\" fill=\"#cbd5e1\" font-family=\"sans-serif\" font-size=\"24\">🖼️ Image not cached</text><text x=\"320\" y=\"215\" text-anchor=\"middle\" fill=\"#94a3b8\" font-family=\"sans-serif\" font-size=\"16\">Click to download</text></svg>";
                let mut h = HeaderMap::new();
                h.insert(header::CONTENT_TYPE, HeaderValue::from_static("image/svg+xml"));
                h.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
                return (StatusCode::OK, h, svg.as_bytes().to_vec()).into_response();
            }
            (StatusCode::NOT_FOUND, "media not cached").into_response()
        }
    }
}

#[derive(Deserialize, Default)]
struct FeedNoteQuery {
    #[serde(default)]
    item_id: Option<String>,
}
#[derive(Deserialize)]
struct FeedNoteRequest {
    item_id: String,
    #[serde(default)]
    body: String,
}

async fn api_get_feed_note(
    State(st): State<StudioState>,
    AxumPath(id): AxumPath<String>,
    Query(q): Query<FeedNoteQuery>,
) -> Response {
    let notes = storage::load_feed_notes(&st.workspace_dir, &id);
    match q.item_id {
        Some(item_id) => (StatusCode::OK, Json(json!({ "item_id": item_id, "body": notes.get(&item_id).cloned().unwrap_or_default() }))).into_response(),
        None => (StatusCode::OK, Json(notes)).into_response(),
    }
}

async fn api_put_feed_note(
    State(st): State<StudioState>,
    AxumPath(id): AxumPath<String>,
    Json(req): Json<FeedNoteRequest>,
) -> Response {
    match storage::set_feed_note(&st.workspace_dir, &id, &req.item_id, &req.body) {
        Ok(notes) => (StatusCode::OK, Json(json!({ "ok": true, "notes": notes }))).into_response(),
        Err(e) => (StatusCode::BAD_REQUEST, Json(json!({ "error": e.to_string() }))).into_response(),
    }
}

fn interactions_client(st: &StudioState, timeout_secs: u64) -> std::result::Result<reqwest::Client, Response> {
    network::build_http_client(&st.workspace_dir, Duration::from_secs(timeout_secs))
        .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, Json(json!({ "error": e.to_string() }))).into_response())
}

fn interactions_err(e: impl std::fmt::Display) -> Response {
    (StatusCode::BAD_REQUEST, Json(json!({ "error": e.to_string() }))).into_response()
}

async fn api_interaction_thread(
    State(st): State<StudioState>,
    AxumPath((id, thread_id)): AxumPath<(String, u64)>,
) -> Response {
    let client = match interactions_client(&st, 20) { Ok(c) => c, Err(r) => return r };
    match interactions::fetch_thread(&client, &st.workspace_dir, &id, thread_id).await {
        Ok(v) => (StatusCode::OK, Json(v)).into_response(),
        Err(e) => interactions_err(e),
    }
}

#[derive(Deserialize)]
struct LikeRequest { liked: bool }

async fn api_interaction_like(
    State(st): State<StudioState>,
    AxumPath((id, thread_id)): AxumPath<(String, u64)>,
    Json(req): Json<LikeRequest>,
) -> Response {
    let client = match interactions_client(&st, 20) { Ok(c) => c, Err(r) => return r };
    match interactions::like_thread(&client, &st.workspace_dir, &id, thread_id, req.liked).await {
        Ok(v) => (StatusCode::OK, Json(v)).into_response(),
        Err(e) => interactions_err(e),
    }
}

#[derive(Deserialize)]
struct CommentRequest {
    body: String,
    #[serde(default, alias = "replyTo")]
    reply_to: Option<u64>,
    #[serde(default, alias = "requestId")]
    request_id: Option<String>,
}

async fn api_interaction_comment(
    State(st): State<StudioState>,
    AxumPath((id, thread_id)): AxumPath<(String, u64)>,
    Json(req): Json<CommentRequest>,
) -> Response {
    let client = match interactions_client(&st, 25) { Ok(c) => c, Err(r) => return r };
    match interactions::submit_comment(&client, &st.workspace_dir, &id, thread_id, &req.body, req.reply_to, req.request_id.as_deref()).await {
        Ok(v) => (StatusCode::OK, Json(v)).into_response(),
        Err(e) => interactions_err(e),
    }
}

#[derive(Deserialize)]
struct EmailRequest { email: String }
#[derive(Deserialize)]
struct VerifyCodeRequest { email: String, code: String }

async fn api_interaction_send_code(
    State(st): State<StudioState>,
    AxumPath(id): AxumPath<String>,
    Json(req): Json<EmailRequest>,
) -> Response {
    let client = match interactions_client(&st, 25) { Ok(c) => c, Err(r) => return r };
    match interactions::send_login_code(&client, &st.workspace_dir, &id, &req.email).await {
        Ok(v) => (StatusCode::OK, Json(v)).into_response(),
        Err(e) => interactions_err(e),
    }
}

async fn api_interaction_verify_code(
    State(st): State<StudioState>,
    AxumPath(id): AxumPath<String>,
    Json(req): Json<VerifyCodeRequest>,
) -> Response {
    let client = match interactions_client(&st, 25) { Ok(c) => c, Err(r) => return r };
    match interactions::verify_login_code(&client, &st.workspace_dir, &id, &req.email, &req.code).await {
        Ok(v) => (StatusCode::OK, Json(v)).into_response(),
        Err(e) => interactions_err(e),
    }
}

async fn api_interaction_session(
    State(st): State<StudioState>,
    AxumPath(id): AxumPath<String>,
) -> Response {
    (StatusCode::OK, Json(interactions::session_info(&st.workspace_dir, &id))).into_response()
}

async fn api_interaction_logout(
    State(st): State<StudioState>,
    AxumPath(id): AxumPath<String>,
) -> Response {
    let client = match interactions_client(&st, 15) { Ok(c) => c, Err(r) => return r };
    match interactions::logout(&client, &st.workspace_dir, &id).await {
        Ok(v) => (StatusCode::OK, Json(v)).into_response(),
        Err(e) => interactions_err(e),
    }
}

async fn api_interaction_outbox_list(
    State(st): State<StudioState>,
    AxumPath(id): AxumPath<String>,
) -> Response {
    (StatusCode::OK, Json(json!({ "items": interactions::list_outbox(&st.workspace_dir, &id) }))).into_response()
}

#[derive(Deserialize)]
struct OutboxQueueRequest {
    thread_id: u64,
    body: String,
    #[serde(default, alias = "replyTo")]
    reply_to: Option<u64>,
}

async fn api_interaction_outbox_queue(
    State(st): State<StudioState>,
    AxumPath(id): AxumPath<String>,
    Json(req): Json<OutboxQueueRequest>,
) -> Response {
    match interactions::queue_outbox(&st.workspace_dir, &id, req.thread_id, &req.body, req.reply_to) {
        Ok(item) => (StatusCode::CREATED, Json(json!({ "queued": true, "item": item }))).into_response(),
        Err(e) => interactions_err(e),
    }
}

async fn api_interaction_outbox_flush(
    State(st): State<StudioState>,
    AxumPath(id): AxumPath<String>,
) -> Response {
    let client = match interactions_client(&st, 25) { Ok(c) => c, Err(r) => return r };
    let rep = interactions::flush_outbox(&client, &st.workspace_dir, &id).await;
    (StatusCode::OK, Json(rep)).into_response()
}

async fn api_list_saved(
    State(st): State<StudioState>,
    Query(query): Query<saved::SavedListQuery>,
) -> impl IntoResponse {
    Json(saved::list_saved_response(&st.workspace_dir, &query))
}

async fn api_create_saved(
    State(st): State<StudioState>,
    Json(req): Json<saved::SaveRequest>,
) -> Response {
    match saved::create_saved(&st.workspace_dir, &req) {
        Ok(item) => (StatusCode::CREATED, Json(item)).into_response(),
        Err(e) => (
            StatusCode::BAD_REQUEST,
            Json(json!({ "error": e.to_string() })),
        )
            .into_response(),
    }
}

async fn api_toggle_saved(
    State(st): State<StudioState>,
    Json(req): Json<saved::SaveRequest>,
) -> Response {
    match saved::toggle_saved(&st.workspace_dir, &req) {
        Ok(res) => (StatusCode::OK, Json(res)).into_response(),
        Err(e) => (
            StatusCode::BAD_REQUEST,
            Json(json!({ "error": e.to_string() })),
        )
            .into_response(),
    }
}

async fn api_patch_saved(
    State(st): State<StudioState>,
    AxumPath(id): AxumPath<String>,
    Json(req): Json<saved::PatchSavedRequest>,
) -> Response {
    match saved::patch_saved(&st.workspace_dir, &id, &req) {
        Ok(item) => (StatusCode::OK, Json(item)).into_response(),
        Err(e) => (
            StatusCode::BAD_REQUEST,
            Json(json!({ "error": e.to_string() })),
        )
            .into_response(),
    }
}

async fn api_delete_saved(
    State(st): State<StudioState>,
    AxumPath(id): AxumPath<String>,
) -> Response {
    match saved::delete_saved(&st.workspace_dir, &id) {
        Ok(item) => (
            StatusCode::OK,
            Json(json!({ "ok": true, "id": item.id })),
        )
            .into_response(),
        Err(e) => (
            StatusCode::NOT_FOUND,
            Json(json!({ "error": e.to_string() })),
        )
            .into_response(),
    }
}

async fn api_saved_starred_notes(State(st): State<StudioState>) -> Response {
    match saved::starred_notes(&st.workspace_dir) {
        Ok(notes) => (StatusCode::OK, Json(notes)).into_response(),
        Err(e) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(json!({ "error": e.to_string() })),
        )
            .into_response(),
    }
}

async fn api_promote_saved(
    State(st): State<StudioState>,
    AxumPath(id): AxumPath<String>,
    Json(req): Json<saved::PromoteRequest>,
) -> Response {
    match saved::promote_saved(&st.workspace_dir, &id, &req) {
        Ok(res) => (StatusCode::OK, Json(res)).into_response(),
        Err(e) => (
            StatusCode::BAD_REQUEST,
            Json(json!({ "error": e.to_string() })),
        )
            .into_response(),
    }
}

async fn api_saved_media(
    State(st): State<StudioState>,
    AxumPath(filename): AxumPath<String>,
) -> Response {
    let Ok(path) = saved::saved_media_path(&st.workspace_dir, &filename) else {
        return (StatusCode::BAD_REQUEST, "invalid saved media filename").into_response();
    };
    let Ok(bytes) = tokio::fs::read(&path).await else {
        return (StatusCode::NOT_FOUND, "saved media not found").into_response();
    };
    let mut mime = oru_format::mime_for_path(&filename);
    if mime == "application/octet-stream" {
        if let Some(sniffed) = oru_format::sniff_media_mime(&bytes[..bytes.len().min(16)]) {
            mime = sniffed;
        }
    }
    Response::builder()
        .status(StatusCode::OK)
        .header(header::CONTENT_TYPE, mime)
        .header(header::CACHE_CONTROL, "public, max-age=31536000, immutable")
        .body(axum::body::Body::from(bytes))
        .unwrap_or_else(|_| StatusCode::INTERNAL_SERVER_ERROR.into_response())
}

// ── CALM DISCOVERY, UNIFIED STREAM, GLOBAL SEARCH & CATALOGS ────────────────

async fn api_explore_stream(
    State(st): State<StudioState>,
    Query(q): Query<explore::StreamQuery>,
) -> impl IntoResponse {
    let ws = st.workspace_dir.clone();
    let res = tokio::task::spawn_blocking(move || explore::build_unified_stream(&ws, &q))
        .await
        .unwrap_or_else(|_| explore::UnifiedStreamResponse {
            lens: "chronological".to_string(),
            total: 0,
            unread_total: 0,
            items: Vec::new(),
            tags: Vec::new(),
            sources: Vec::new(),
            languages: Vec::new(),
            interest_tags: Vec::new(),
        });
    Json(res)
}

async fn api_global_search(
    State(st): State<StudioState>,
    Query(q): Query<explore::GlobalSearchQuery>,
) -> impl IntoResponse {
    let ws = st.workspace_dir.clone();
    let res = tokio::task::spawn_blocking(move || explore::unified_search(&ws, &q))
        .await
        .unwrap_or_else(|_| explore::GlobalSearchResponse {
            query: String::new(),
            scope: "all".to_string(),
            total: 0,
            counts: explore::GlobalSearchCounts::default(),
            results: Vec::new(),
        });
    Json(res)
}

async fn api_explore_directory(State(st): State<StudioState>) -> impl IntoResponse {
    let ws = st.workspace_dir.clone();
    let res = tokio::task::spawn_blocking(move || explore::list_explore_directory(&ws))
        .await
        .unwrap_or_else(|_| explore::ExploreDirectoryResponse {
            catalogs: Vec::new(),
            webring: Vec::new(),
        });
    Json(res)
}

#[derive(Deserialize)]
struct AddCatalogRequest {
    source: String,
}

async fn api_add_catalog(
    State(st): State<StudioState>,
    Json(req): Json<AddCatalogRequest>,
) -> Response {
    match explore::add_catalog(&st.workspace_dir, &req.source).await {
        Ok(cat) => (StatusCode::CREATED, Json(cat)).into_response(),
        Err(e) => (
            StatusCode::BAD_REQUEST,
            Json(json!({ "error": e.to_string() })),
        )
            .into_response(),
    }
}

async fn api_refresh_catalog(
    State(st): State<StudioState>,
    AxumPath(id): AxumPath<String>,
) -> Response {
    match explore::refresh_catalog(&st.workspace_dir, &id).await {
        Ok(cat) => (StatusCode::OK, Json(cat)).into_response(),
        Err(e) => (
            StatusCode::BAD_REQUEST,
            Json(json!({ "error": e.to_string() })),
        )
            .into_response(),
    }
}

async fn api_delete_catalog(
    State(st): State<StudioState>,
    AxumPath(id): AxumPath<String>,
) -> Response {
    match explore::remove_catalog(&st.workspace_dir, &id) {
        Ok(()) => (StatusCode::OK, Json(json!({ "ok": true }))).into_response(),
        Err(e) => (
            StatusCode::NOT_FOUND,
            Json(json!({ "error": e.to_string() })),
        )
            .into_response(),
    }
}

#[derive(Deserialize, Default)]
struct ExportPackQuery {
    #[serde(default)]
    format: Option<String>,
    #[serde(default)]
    title: Option<String>,
    #[serde(default)]
    curator: Option<String>,
    #[serde(default)]
    description: Option<String>,
}

async fn api_export_pack(
    State(st): State<StudioState>,
    Query(q): Query<ExportPackQuery>,
) -> Response {
    let fmt = q
        .format
        .as_deref()
        .unwrap_or("oru")
        .trim()
        .to_ascii_lowercase();
    if fmt == "opml" {
        let xml = explore::export_opml(&st.workspace_dir, q.title.as_deref());
        let mut h = HeaderMap::new();
        h.insert(
            header::CONTENT_TYPE,
            HeaderValue::from_static("text/x-opml+xml; charset=utf-8"),
        );
        h.insert(
            header::CONTENT_DISPOSITION,
            HeaderValue::from_static("attachment; filename=\"oru-subscriptions.opml\""),
        );
        return (StatusCode::OK, h, xml).into_response();
    }
    let cat = explore::export_personal_catalog(
        &st.workspace_dir,
        q.title.as_deref(),
        q.curator.as_deref(),
        q.description.as_deref(),
    );
    match serde_json::to_vec_pretty(&cat) {
        Ok(bytes) => {
            let mut h = HeaderMap::new();
            h.insert(
                header::CONTENT_TYPE,
                HeaderValue::from_static("application/json; charset=utf-8"),
            );
            h.insert(
                header::CONTENT_DISPOSITION,
                HeaderValue::from_static("attachment; filename=\"oru-catalog.json\""),
            );
            (StatusCode::OK, h, bytes).into_response()
        }
        Err(e) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(json!({ "error": e.to_string() })),
        )
            .into_response(),
    }
}

#[derive(Deserialize)]
struct ParsePackRequest {
    content: String,
}

async fn api_parse_pack(
    State(st): State<StudioState>,
    Json(req): Json<ParsePackRequest>,
) -> Response {
    match explore::parse_import_pack(&st.workspace_dir, &req.content) {
        Ok(parsed) => (StatusCode::OK, Json(parsed)).into_response(),
        Err(e) => (
            StatusCode::BAD_REQUEST,
            Json(json!({ "error": e.to_string() })),
        )
            .into_response(),
    }
}

async fn api_list_subscriptions(State(st): State<StudioState>) -> impl IntoResponse {
    Json(list_subscriptions(&st.workspace_dir))
}

async fn api_preview_subscription(
    State(st): State<StudioState>,
    Json(req): Json<PreviewSubscriptionRequest>,
) -> Response {
    match preview_subscription(&st.workspace_dir, &req.source).await {
        Ok(preview) => (StatusCode::OK, Json(preview)).into_response(),
        Err(e) => (
            StatusCode::BAD_REQUEST,
            Json(json!({ "error": e.to_string() })),
        )
            .into_response(),
    }
}

async fn api_get_network_settings(State(st): State<StudioState>) -> impl IntoResponse {
    Json(network::load_network_settings(&st.workspace_dir))
}

async fn api_put_network_settings(
    State(st): State<StudioState>,
    Json(settings): Json<network::NetworkSettings>,
) -> Response {
    match network::save_network_settings(&st.workspace_dir, &settings) {
        Ok(saved) => (StatusCode::OK, Json(saved)).into_response(),
        Err(e) => (
            StatusCode::BAD_REQUEST,
            Json(json!({ "error": e.to_string() })),
        )
            .into_response(),
    }
}

async fn api_test_network_settings(
    State(st): State<StudioState>,
    Json(req): Json<network::NetworkTestRequest>,
) -> Response {
    match network::test_network_settings(&st.workspace_dir, &req).await {
        Ok(result) => (StatusCode::OK, Json(result)).into_response(),
        Err(e) => (
            StatusCode::BAD_REQUEST,
            Json(json!({ "error": e.to_string() })),
        )
            .into_response(),
    }
}

#[derive(Deserialize, Default)]
struct UploadStaticSiteQuery {
    #[serde(default)]
    filename: Option<String>,
    #[serde(default)]
    title: Option<String>,
    #[serde(default)]
    author: Option<String>,
    #[serde(default)]
    description: Option<String>,
    #[serde(default)]
    replace_id: Option<String>,
}

async fn api_upload_static_site(
    State(st): State<StudioState>,
    Query(q): Query<UploadStaticSiteQuery>,
    body: axum::body::Bytes,
) -> Response {
    let ws = st.workspace_dir.clone();
    let filename = q
        .filename
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| "static-site.zip".to_string());
    let title = q.title;
    let author = q.author;
    let description = q.description;
    let replace_id = q.replace_id;

    let res = tokio::task::spawn_blocking(move || {
        upload_static_site_archive(
            &ws,
            &filename,
            &body,
            title.as_deref(),
            author.as_deref(),
            description.as_deref(),
            replace_id.as_deref(),
        )
    })
    .await;

    match res {
        Ok(Ok(sub)) => {
            st.archive_cache
                .write()
                .await
                .remove(&format!("received:{}", sub.id));
            (StatusCode::CREATED, Json(sub)).into_response()
        }
        Ok(Err(e)) => (
            StatusCode::BAD_REQUEST,
            Json(json!({ "error": e.to_string() })),
        )
            .into_response(),
        Err(e) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(json!({ "error": format!("upload worker failed: {e}") })),
        )
            .into_response(),
    }
}

async fn api_download_subscription_oru(
    State(st): State<StudioState>,
    AxumPath(id): AxumPath<String>,
) -> Response {
    let Ok(sub) = get_subscription(&st.workspace_dir, &id) else {
        return (StatusCode::NOT_FOUND, "subscription not found").into_response();
    };
    let Ok(oru_path) = received_oru_path(&st.workspace_dir, &sub.id) else {
        return (StatusCode::BAD_REQUEST, "invalid subscription id").into_response();
    };
    let Ok(bytes) = tokio::fs::read(&oru_path).await else {
        return (StatusCode::NOT_FOUND, "offline .oru archive not installed yet").into_response();
    };
    let safe_base: String = sub
        .book_id
        .chars()
        .chain(if sub.book_id.is_empty() {
            sub.id.chars().collect::<Vec<_>>()
        } else {
            Vec::new()
        })
        .filter(|c| c.is_ascii_alphanumeric() || *c == '-' || *c == '_')
        .take(64)
        .collect();
    let filename = if safe_base.is_empty() {
        format!("{}.oru", sub.id)
    } else {
        format!("{safe_base}.oru")
    };
    let mut h = HeaderMap::new();
    h.insert(
        header::CONTENT_TYPE,
        HeaderValue::from_static("application/vnd.oru+zip"),
    );
    if let Ok(cd) = HeaderValue::from_str(&format!("attachment; filename=\"{filename}\"")) {
        h.insert(header::CONTENT_DISPOSITION, cd);
    }
    h.insert(
        header::X_CONTENT_TYPE_OPTIONS,
        HeaderValue::from_static("nosniff"),
    );
    (StatusCode::OK, h, bytes).into_response()
}

// ── FOLDER-BASED STATIC SITE BUILDER HANDLERS ───────────────────────────────

#[derive(Deserialize)]
struct StaticSiteFileQuery {
    path: String,
}

async fn api_create_static_site_folder(
    State(st): State<StudioState>,
    Json(req): Json<CreateStaticSiteFolderRequest>,
) -> Response {
    let ws = st.workspace_dir.clone();
    let res = tokio::task::spawn_blocking(move || create_static_site_folder(&ws, &req)).await;
    match res {
        Ok(Ok(sub)) => {
            st.archive_cache
                .write()
                .await
                .remove(&format!("received:{}", sub.id));
            (StatusCode::CREATED, Json(sub)).into_response()
        }
        Ok(Err(e)) => (
            StatusCode::BAD_REQUEST,
            Json(json!({ "error": e.to_string() })),
        )
            .into_response(),
        Err(e) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(json!({ "error": format!("create site failed: {e}") })),
        )
            .into_response(),
    }
}

async fn api_list_static_site_files(
    State(st): State<StudioState>,
    AxumPath(id): AxumPath<String>,
) -> Response {
    let ws = st.workspace_dir.clone();
    let res = tokio::task::spawn_blocking(move || list_static_site_files(&ws, &id)).await;
    match res {
        Ok(Ok(files)) => (StatusCode::OK, Json(json!({ "files": files }))).into_response(),
        Ok(Err(e)) => (
            StatusCode::NOT_FOUND,
            Json(json!({ "error": e.to_string() })),
        )
            .into_response(),
        Err(e) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(json!({ "error": format!("list files failed: {e}") })),
        )
            .into_response(),
    }
}

async fn api_read_static_site_file(
    State(st): State<StudioState>,
    AxumPath(id): AxumPath<String>,
    Query(q): Query<StaticSiteFileQuery>,
) -> Response {
    let ws = st.workspace_dir.clone();
    let rel = q.path.clone();
    let res = tokio::task::spawn_blocking(move || read_static_site_file(&ws, &id, &rel)).await;
    match res {
        Ok(Ok(content)) => (StatusCode::OK, Json(json!({ "path": q.path, "content": content }))).into_response(),
        Ok(Err(e)) => (
            StatusCode::BAD_REQUEST,
            Json(json!({ "error": e.to_string() })),
        )
            .into_response(),
        Err(e) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(json!({ "error": format!("read file failed: {e}") })),
        )
            .into_response(),
    }
}

async fn api_put_static_site_file(
    State(st): State<StudioState>,
    AxumPath(id): AxumPath<String>,
    Query(q): Query<StaticSiteFileQuery>,
    body: axum::body::Bytes,
) -> Response {
    let ws = st.workspace_dir.clone();
    let id_clone = id.clone();
    let rel = q.path.clone();
    let res = tokio::task::spawn_blocking(move || put_static_site_file(&ws, &id_clone, &rel, &body)).await;
    match res {
        Ok(Ok(sub)) => {
            st.archive_cache
                .write()
                .await
                .remove(&format!("received:{id}"));
            (StatusCode::OK, Json(sub)).into_response()
        }
        Ok(Err(e)) => (
            StatusCode::BAD_REQUEST,
            Json(json!({ "error": e.to_string() })),
        )
            .into_response(),
        Err(e) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(json!({ "error": format!("save file failed: {e}") })),
        )
            .into_response(),
    }
}

async fn api_delete_static_site_file(
    State(st): State<StudioState>,
    AxumPath(id): AxumPath<String>,
    Query(q): Query<StaticSiteFileQuery>,
) -> Response {
    let ws = st.workspace_dir.clone();
    let id_clone = id.clone();
    let rel = q.path.clone();
    let res = tokio::task::spawn_blocking(move || delete_static_site_file(&ws, &id_clone, &rel)).await;
    match res {
        Ok(Ok(sub)) => {
            st.archive_cache
                .write()
                .await
                .remove(&format!("received:{id}"));
            (StatusCode::OK, Json(sub)).into_response()
        }
        Ok(Err(e)) => (
            StatusCode::BAD_REQUEST,
            Json(json!({ "error": e.to_string() })),
        )
            .into_response(),
        Err(e) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(json!({ "error": format!("delete file failed: {e}") })),
        )
            .into_response(),
    }
}

async fn api_download_static_site_zip(
    State(st): State<StudioState>,
    AxumPath(id): AxumPath<String>,
) -> Response {
    let ws = st.workspace_dir.clone();
    let id_clone = id.clone();
    let res = tokio::task::spawn_blocking(move || export_static_site_zip(&ws, &id_clone)).await;
    match res {
        Ok(Ok(bytes)) => {
            let mut h = HeaderMap::new();
            h.insert(header::CONTENT_TYPE, HeaderValue::from_static("application/zip"));
            if let Ok(cd) = HeaderValue::from_str(&format!("attachment; filename=\"{id}.zip\"")) {
                h.insert(header::CONTENT_DISPOSITION, cd);
            }
            (StatusCode::OK, h, bytes).into_response()
        }
        Ok(Err(e)) => (
            StatusCode::NOT_FOUND,
            Json(json!({ "error": e.to_string() })),
        )
            .into_response(),
        Err(e) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(json!({ "error": format!("export zip failed: {e}") })),
        )
            .into_response(),
    }
}

async fn api_add_subscription(
    State(st): State<StudioState>,
    Json(req): Json<AddSubscriptionRequest>,
) -> Response {
    match add_subscription(&st.workspace_dir, &req).await {
        Ok(sub) => {
            if req.receive_now {
                st.archive_cache
                    .write()
                    .await
                    .remove(&format!("received:{}", sub.id));
            }
            (StatusCode::CREATED, Json(sub)).into_response()
        }
        Err(e) => (
            StatusCode::BAD_REQUEST,
            Json(json!({ "error": e.to_string() })),
        )
            .into_response(),
    }
}

async fn api_check_all_subscriptions(State(st): State<StudioState>) -> impl IntoResponse {
    Json(check_all_subscriptions(&st.workspace_dir).await)
}

async fn api_check_subscription(
    State(st): State<StudioState>,
    AxumPath(id): AxumPath<String>,
) -> Response {
    match check_subscription(&st.workspace_dir, &id).await {
        Ok(sub) => (StatusCode::OK, Json(sub)).into_response(),
        Err(e) => (
            StatusCode::BAD_REQUEST,
            Json(json!({ "error": e.to_string() })),
        )
            .into_response(),
    }
}

async fn api_receive_subscription(
    State(st): State<StudioState>,
    AxumPath(id): AxumPath<String>,
) -> Response {
    match receive_subscription(&st.workspace_dir, &id).await {
        Ok(report) => {
            st.archive_cache
                .write()
                .await
                .remove(&format!("received:{id}"));
            (StatusCode::OK, Json(report)).into_response()
        }
        Err(e) => (
            StatusCode::BAD_REQUEST,
            Json(json!({ "error": e.to_string() })),
        )
            .into_response(),
    }
}

async fn api_update_subscription_settings(
    State(st): State<StudioState>,
    AxumPath(id): AxumPath<String>,
    Json(req): Json<UpdateSubscriptionSettingsRequest>,
) -> Response {
    match update_subscription_settings(&st.workspace_dir, &id, req.auto_update) {
        Ok(sub) => (StatusCode::OK, Json(sub)).into_response(),
        Err(e) => (
            StatusCode::BAD_REQUEST,
            Json(json!({ "error": e.to_string() })),
        )
            .into_response(),
    }
}

async fn api_delete_subscription(
    State(st): State<StudioState>,
    AxumPath(id): AxumPath<String>,
) -> Response {
    match remove_subscription(&st.workspace_dir, &id) {
        Ok(()) => {
            st.archive_cache
                .write()
                .await
                .remove(&format!("received:{id}"));
            (StatusCode::OK, Json(json!({ "ok": true }))).into_response()
        }
        Err(e) => (
            StatusCode::BAD_REQUEST,
            Json(json!({ "error": e.to_string() })),
        )
            .into_response(),
    }
}

async fn api_subscription_feed(
    State(st): State<StudioState>,
    AxumPath(id): AxumPath<String>,
) -> Response {
    let Ok(sub) = get_subscription(&st.workspace_dir, &id) else {
        return (
            StatusCode::NOT_FOUND,
            Json(json!({ "error": "subscription not found" })),
        )
            .into_response();
    };
    // Serve the persistent offline cache whenever available (works with zero internet).
    if let Some(mut cache) = storage::load_feed_cache(&st.workspace_dir, &sub.id) {
        if cache.interactions.is_none() {
            cache.interactions = sub.interactions.clone();
        }
        return (StatusCode::OK, Json(cache)).into_response();
    }
    match subscriptions::refresh_subscription_feed(&st.workspace_dir, &sub.id).await {
        Ok(Some(mut cache)) => {
            if cache.interactions.is_none() {
                cache.interactions = sub.interactions.clone();
            }
            (StatusCode::OK, Json(cache)).into_response()
        }
        Ok(None) => (
            StatusCode::BAD_REQUEST,
            Json(json!({ "error": "This book does not expose an RSS/Atom notification feed." })),
        )
            .into_response(),
        Err(e) => (
            StatusCode::BAD_GATEWAY,
            Json(json!({ "error": e.to_string() })),
        )
            .into_response(),
    }
}

async fn api_refresh_subscription_feed(
    State(st): State<StudioState>,
    AxumPath(id): AxumPath<String>,
) -> Response {
    let Ok(sub) = get_subscription(&st.workspace_dir, &id) else {
        return (
            StatusCode::NOT_FOUND,
            Json(json!({ "error": "subscription not found" })),
        )
            .into_response();
    };
    match subscriptions::refresh_subscription_feed(&st.workspace_dir, &sub.id).await {
        Ok(Some(mut cache)) => {
            if cache.interactions.is_none() {
                cache.interactions = sub.interactions.clone();
            }
            (StatusCode::OK, Json(cache)).into_response()
        }
        Ok(None) => (
            StatusCode::BAD_REQUEST,
            Json(json!({ "error": "This book does not expose an RSS/Atom notification feed." })),
        )
            .into_response(),
        Err(e) => (
            StatusCode::BAD_GATEWAY,
            Json(json!({ "error": e.to_string() })),
        )
            .into_response(),
    }
}

async fn open_cached_oru_at(
    st: &StudioState,
    cache_key: &str,
    oru_path: PathBuf,
) -> std::result::Result<(Arc<OruArchive>, u64), String> {
    let meta = tokio::fs::metadata(&oru_path)
        .await
        .map_err(|e| format!("book .oru not available yet: {e}"))?;
    let mtime = meta.modified().unwrap_or(UNIX_EPOCH);
    let size_bytes = meta.len();

    {
        let cache = st.archive_cache.read().await;
        if let Some(hit) = cache.get(cache_key) {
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
        cache_key.to_string(),
        CachedOruArchive {
            mtime,
            size_bytes,
            archive: arc.clone(),
        },
    );
    Ok((arc, size_bytes))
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
    open_cached_oru_at(st, slug, oru_path).await
}

async fn api_received_viewer_info(
    State(st): State<StudioState>,
    AxumPath(id): AxumPath<String>,
) -> Response {
    let Ok(sub) = get_subscription(&st.workspace_dir, &id) else {
        return (
            StatusCode::NOT_FOUND,
            Json(json!({ "error": "subscription not found" })),
        )
            .into_response();
    };
    let Ok(oru_path) = received_oru_path(&st.workspace_dir, &sub.id) else {
        return (StatusCode::BAD_REQUEST, "invalid subscription id").into_response();
    };
    let key = format!("received:{}", sub.id);
    match open_cached_oru_at(&st, &key, oru_path).await {
        Ok((arc, size_bytes)) => (
            StatusCode::OK,
            Json(json!({
                "ok": true,
                "readonly": true,
                "has_astro_source": false,
                "subscription": sub,
                "entry": arc.manifest().entry,
                "manifest": arc.manifest(),
                "sha256": sub.installed_sha256,
                "size_bytes": size_bytes,
            })),
        )
            .into_response(),
        Err(e) => (StatusCode::NOT_FOUND, Json(json!({ "error": e }))).into_response(),
    }
}

async fn serve_received_oru_entry(
    State(st): State<StudioState>,
    AxumPath((id, req_path)): AxumPath<(String, String)>,
    headers: HeaderMap,
) -> Response {
    let Ok(oru_path) = received_oru_path(&st.workspace_dir, &id) else {
        return (StatusCode::BAD_REQUEST, "invalid subscription id").into_response();
    };
    let key = format!("received:{id}");
    let Ok((archive, _)) = open_cached_oru_at(&st, &key, oru_path).await else {
        return (
            StatusCode::NOT_FOUND,
            "Subscribed book has not been downloaded yet — click Receive first.",
        )
            .into_response();
    };
    serve_oru_archive_entry(archive, &req_path, &headers).await
}

async fn api_viewer_info(
    State(st): State<StudioState>,
    AxumPath(slug): AxumPath<String>,
) -> Response {
    let Ok(slug) = sanitize_slug(&slug) else {
        return (StatusCode::BAD_REQUEST, "invalid slug").into_response();
    };
    let has_astro_source = workspace::book_has_astro_source(&st.workspace_dir.join(&slug));
    match open_cached_oru(&st, &slug).await {
        Ok((arc, size_bytes)) => (
            StatusCode::OK,
            Json(json!({
                "ok": true,
                "readonly": !has_astro_source,
                "has_astro_source": has_astro_source,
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
    let Ok(slug) = sanitize_slug(&slug) else {
        return (StatusCode::BAD_REQUEST, "invalid slug").into_response();
    };
    let Ok((archive, _)) = open_cached_oru(&st, &slug).await else {
        return (StatusCode::NOT_FOUND, "book .oru not built yet").into_response();
    };
    serve_oru_archive_entry(archive, &req_path, &headers).await
}

async fn serve_oru_archive_entry(
    archive: Arc<OruArchive>,
    req_path: &str,
    headers: &HeaderMap,
) -> Response {
    const MAX_RANGE_CHUNK: u64 = 2 * 1024 * 1024;

    let lookup_path = if archive.manifest().cover.as_deref() == Some(req_path) {
        req_path.to_string()
    } else {
        match resolve_site_path(req_path) {
            Ok(p) => p,
            Err(_) => return (StatusCode::BAD_REQUEST, "unsafe path").into_response(),
        }
    };

    let meta = if let Some(m) = archive.lookup(&lookup_path).cloned() {
        m
    } else if let Some(m) = archive
        .lookup(&format!("{}/index.html", lookup_path.trim_end_matches('/')))
        .cloned()
    {
        m
    } else {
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

async fn ensure_lan_listener_running(st: &StudioState) -> std::result::Result<lan::LanStatus, String> {
    let mut handle_guard = st.lan_server_handle.write().await;
    if handle_guard.is_none() {
        let preferred_port = st.lan.status().port;
        match bind_lan_with_fallback(preferred_port).await {
            Ok((listener, actual_port)) => {
                st.lan.set_bound_port(actual_port);
                let lan_router = build_lan_router(st.clone());
                let jh = tokio::spawn(async move {
                    let _ = axum::serve(listener, lan_router).await;
                });
                *handle_guard = Some(jh.abort_handle());
            }
            Err(e) => {
                return Err(format!("failed to bind LAN listener: {e}"));
            }
        }
    }
    Ok(st.lan.status())
}

async fn maybe_stop_lan_listener(st: &StudioState) {
    if !st.lan.needs_listener() {
        let mut handle_guard = st.lan_server_handle.write().await;
        if let Some(h) = handle_guard.take() {
            h.abort();
        }
    }
}

async fn api_lan_enable(State(st): State<StudioState>) -> Response {
    let _ = st.lan.enable();
    match ensure_lan_listener_running(&st).await {
        Ok(status) => (StatusCode::OK, Json(status)).into_response(),
        Err(msg) => {
            st.lan.disable();
            (StatusCode::INTERNAL_SERVER_ERROR, Json(json!({ "error": msg }))).into_response()
        }
    }
}

async fn api_lan_disable(State(st): State<StudioState>) -> impl IntoResponse {
    let status = st.lan.disable();
    maybe_stop_lan_listener(&st).await;
    Json(status)
}

async fn api_lan_readonly_enable(State(st): State<StudioState>) -> Response {
    let _ = st.lan.enable_readonly_share();
    match ensure_lan_listener_running(&st).await {
        Ok(status) => (StatusCode::OK, Json(status)).into_response(),
        Err(msg) => {
            st.lan.disable_readonly_share();
            (StatusCode::INTERNAL_SERVER_ERROR, Json(json!({ "error": msg }))).into_response()
        }
    }
}

async fn api_lan_readonly_disable(State(st): State<StudioState>) -> impl IntoResponse {
    let status = st.lan.disable_readonly_share();
    maybe_stop_lan_listener(&st).await;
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
    state.set_loopback_port(actual_port);

    if cli.lan {
        rt.block_on(async {
            let _ = state.lan.enable();
            if let Ok(lan_status) = ensure_lan_listener_running(&state).await {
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

    // Background auto-update worker for subscriptions with auto_update = true, honoring the
    // user's sync cadence (default every 30 minutes; manual only = 0 skips automatic downloads).
    {
        let sub_state = state.clone();
        rt.spawn(async move {
            tokio::time::sleep(Duration::from_secs(8)).await;
            let mut last_run: Option<tokio::time::Instant> = None;
            let mut ticker = tokio::time::interval(Duration::from_secs(30));
            ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
            loop {
                tokio::select! {
                    _ = sub_state.lifecycle.shutdown.notified() => break,
                    _ = ticker.tick() => {
                        let cfg = storage::load_storage_config(&sub_state.workspace_dir);
                        let interval_secs = (cfg.sync_interval_minutes as u64).saturating_mul(60);
                        if interval_secs == 0 { continue; }
                        let due = match last_run {
                            None => true,
                            Some(t) => t.elapsed().as_secs() >= interval_secs,
                        };
                        if due {
                            last_run = Some(tokio::time::Instant::now());
                            let updated = run_auto_updates(&sub_state.workspace_dir).await;
                            if !updated.is_empty() {
                                let mut cache = sub_state.archive_cache.write().await;
                                for id in &updated {
                                    cache.remove(&format!("received:{id}"));
                                }
                                println!("Auto-updated {} opted-in subscription(s).", updated.len());
                            }
                            let _ = storage::cleanup_storage(&sub_state.workspace_dir, chrono::Utc::now());
                        }
                    }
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
                if watch_state.lan.needs_listener() {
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
    state.set_loopback_port(actual_port);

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

    // Background auto-update worker for subscriptions with auto_update = true (sync cadence aware).
    {
        let sub_state = state.clone();
        rt.spawn(async move {
            tokio::time::sleep(Duration::from_secs(8)).await;
            let mut last_run: Option<tokio::time::Instant> = None;
            let mut ticker = tokio::time::interval(Duration::from_secs(30));
            ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
            loop {
                tokio::select! {
                    _ = sub_state.lifecycle.shutdown.notified() => break,
                    _ = ticker.tick() => {
                        let cfg = storage::load_storage_config(&sub_state.workspace_dir);
                        let interval_secs = (cfg.sync_interval_minutes as u64).saturating_mul(60);
                        if interval_secs == 0 { continue; }
                        let due = match last_run {
                            None => true,
                            Some(t) => t.elapsed().as_secs() >= interval_secs,
                        };
                        if due {
                            last_run = Some(tokio::time::Instant::now());
                            let updated = run_auto_updates(&sub_state.workspace_dir).await;
                            if !updated.is_empty() {
                                let mut cache = sub_state.archive_cache.write().await;
                                for id in &updated {
                                    cache.remove(&format!("received:{id}"));
                                }
                            }
                            let _ = storage::cleanup_storage(&sub_state.workspace_dir, chrono::Utc::now());
                        }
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
                shutdown_state.lan.disable_all();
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

    state.lan.disable_all();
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

    #[tokio::test]
    async fn author_publish_readonly_lan_and_explicit_vs_auto_receive_e2e() {
        let author_ws = TempDir::new().unwrap();
        let reader_ws = TempDir::new().unwrap();

        let book = create_book(
            author_ws.path(),
            "Field Guide",
            Some("field-guide"),
            Some("Seyal"),
            Some("en"),
        )
        .unwrap();
        seed_entry(author_ws.path(), &book.meta.slug, "notes");
        push(
            author_ws.path(),
            &book.meta.slug,
            "notes",
            "Edition 1 launch note.",
            Some("2026-01-01T10:00:00Z"),
        );

        // Start Author loopback + Read-Only LAN servers (Mobile Companion stays DISABLED!)
        let author_state = StudioState::new(author_ws.path().to_path_buf(), 0);
        author_state.lan.enable_readonly_share();

        let author_loopback = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let author_addr = author_loopback.local_addr().unwrap();
        author_state.set_loopback_port(author_addr.port());

        let author_lan = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let lan_addr = author_lan.local_addr().unwrap();
        author_state.lan.set_bound_port(lan_addr.port());

        let s1 = author_state.clone();
        tokio::spawn(async move {
            let _ = axum::serve(author_loopback, build_app_router(s1)).await;
        });
        let s2 = author_state.clone();
        tokio::spawn(async move {
            let _ = axum::serve(author_lan, build_lan_router(s2)).await;
        });

        // Start Recipient Studio on a completely separate workspace!
        let reader_state = StudioState::new(reader_ws.path().to_path_buf(), 0);
        let reader_loopback = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let reader_addr = reader_loopback.local_addr().unwrap();
        reader_state.set_loopback_port(reader_addr.port());
        let rs = reader_state.clone();
        tokio::spawn(async move {
            let _ = axum::serve(reader_loopback, build_app_router(rs)).await;
        });

        let client = reqwest::Client::new();
        let author_base = format!("http://{author_addr}");
        let lan_base = format!("http://{lan_addr}");
        let reader_base = format!("http://{reader_addr}");

        // 1. Author clicks "Publish New Release" (bumps 0.1.0 -> 0.1.1)
        let pub1: serde_json::Value = client
            .post(format!("{author_base}/api/books/field-guide/publish"))
            .json(&json!({
                "mode": "instant",
                "sync_remote": false,
                "bump_edition": true,
                "changelog": "First release"
            }))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(pub1["edition"], "0.1.1");

        // 2. Strict Read-Only Security on LAN:
        //    - `/published/field-guide/oru-feed.json` succeeds (200 OK)
        //    - Raw source / editing / sync APIs on LAN are FORBIDDEN (403)
        //    - POST to `/published/...` is METHOD_NOT_ALLOWED (405)
        let lan_feed_url = format!("{lan_base}/published/field-guide/oru-feed.json");
        let feed_resp = client.get(&lan_feed_url).send().await.unwrap();
        assert_eq!(feed_resp.status(), StatusCode::OK);
        let feed_json: serde_json::Value = feed_resp.json().await.unwrap();
        assert_eq!(feed_json["items"][0]["edition"], "0.1.1");
        assert!(feed_json["items"][0]["download_url"]
            .as_str()
            .unwrap()
            .starts_with(&lan_base));

        assert_eq!(
            client
                .get(format!("{lan_base}/api/books"))
                .send()
                .await
                .unwrap()
                .status(),
            StatusCode::FORBIDDEN
        );
        assert_eq!(
            client
                .get(format!("{lan_base}/api/books/field-guide"))
                .send()
                .await
                .unwrap()
                .status(),
            StatusCode::FORBIDDEN
        );
        assert_eq!(
            client
                .get(format!("{lan_base}/api/sync/manifest"))
                .send()
                .await
                .unwrap()
                .status(),
            StatusCode::FORBIDDEN
        );
        assert_eq!(
            client
                .post(&lan_feed_url)
                .send()
                .await
                .unwrap()
                .status(),
            StatusCode::METHOD_NOT_ALLOWED
        );

        // 3. Recipient subscribes with default settings (`auto_update: false`, `receive_now: false`)
        let sub_resp: serde_json::Value = client
            .post(format!("{reader_base}/api/subscriptions"))
            .json(&json!({ "source": lan_feed_url, "auto_update": false }))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        let sub_id = sub_resp["id"].as_str().unwrap().to_string();
        assert_eq!(sub_resp["auto_update"], false);
        assert_eq!(sub_resp["has_update"], true);
        assert!(sub_resp["installed_edition"].is_null());
        assert_eq!(sub_resp["available_edition"], "0.1.1");

        // Auto-update runner MUST NOT download books with `auto_update: false`!
        let auto_ran = run_auto_updates(reader_ws.path()).await;
        assert!(auto_ran.is_empty());
        assert!(get_subscription(reader_ws.path(), &sub_id)
            .unwrap()
            .installed_edition
            .is_none());

        // 4. Recipient explicitly clicks Receive -> downloads v0.1.1 & opens in Read-Only Viewer!
        let rec1: serde_json::Value = client
            .post(format!("{reader_base}/api/subscriptions/{sub_id}/receive"))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(rec1["updated"], true);
        assert_eq!(rec1["strategy"], "cas_delta");
        assert_eq!(rec1["subscription"]["installed_edition"], "0.1.1");
        assert_eq!(rec1["subscription"]["has_update"], false);

        let vinfo: serde_json::Value = client
            .get(format!("{reader_base}/api/received-viewer/{sub_id}/info"))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(vinfo["readonly"], true);
        assert_eq!(vinfo["has_astro_source"], false);
        assert_eq!(vinfo["manifest"]["edition"], "0.1.1");

        // Author's own summary & viewer info MUST report `has_astro_source: true` / `readonly: false`
        let author_summary: serde_json::Value = client
            .get(format!("{author_base}/api/books/field-guide/summary"))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(author_summary["has_astro_source"], true);
        assert_eq!(author_summary["editable"], true);

        let author_vinfo: serde_json::Value = client
            .get(format!("{author_base}/api/viewer/field-guide/info"))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(author_vinfo["readonly"], false);
        assert_eq!(author_vinfo["has_astro_source"], true);

        let entry_path = vinfo["entry"].as_str().unwrap();
        let viewer_html = client
            .get(format!("{reader_base}/received-viewer/{sub_id}/{entry_path}"))
            .send()
            .await
            .unwrap();
        assert_eq!(viewer_html.status(), StatusCode::OK);
        assert!(viewer_html.text().await.unwrap().contains("Field Guide"));

        // Recipient workspace must contain ZERO editable source book folders for `field-guide`!
        assert!(list_books(reader_ws.path()).unwrap().is_empty());

        // 5. Author adds a new note and publishes v0.1.2
        push(
            author_ws.path(),
            &book.meta.slug,
            "notes",
            "Edition 2 update note!",
            Some("2026-01-02T10:00:00Z"),
        );
        let pub2: serde_json::Value = client
            .post(format!("{author_base}/api/books/field-guide/publish"))
            .json(&json!({
                "mode": "instant",
                "sync_remote": false,
                "bump_edition": true,
                "changelog": "Second release"
            }))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(pub2["edition"], "0.1.2");

        // Check detects v0.1.2 WITHOUT auto-downloading it!
        let checked: serde_json::Value = client
            .post(format!("{reader_base}/api/subscriptions/{sub_id}/check"))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(checked["installed_edition"], "0.1.1");
        assert_eq!(checked["available_edition"], "0.1.2");
        assert_eq!(checked["has_update"], true);

        // Background auto-update STILL does not download while `auto_update: false`
        assert!(run_auto_updates(reader_ws.path()).await.is_empty());

        // Explicit click on Receive Update -> delta-syncs reusing unchanged blobs!
        let rec2: serde_json::Value = client
            .post(format!("{reader_base}/api/subscriptions/{sub_id}/receive"))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(rec2["updated"], true);
        assert_eq!(rec2["strategy"], "cas_delta");
        assert!(rec2["reused_files"].as_u64().unwrap() > 0);
        assert_eq!(rec2["subscription"]["installed_edition"], "0.1.2");

        // 6. Recipient opts this book into `auto_update: true`, Author publishes v0.1.3 -> auto-updates!
        let upd_set: serde_json::Value = client
            .put(format!("{reader_base}/api/subscriptions/{sub_id}/settings"))
            .json(&json!({ "auto_update": true }))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(upd_set["auto_update"], true);

        push(
            author_ws.path(),
            &book.meta.slug,
            "notes",
            "Edition 3 auto-update note!",
            Some("2026-01-03T10:00:00Z"),
        );
        let pub3: serde_json::Value = client
            .post(format!("{author_base}/api/books/field-guide/publish"))
            .json(&json!({
                "mode": "instant",
                "sync_remote": false,
                "bump_edition": true,
                "changelog": "Third release"
            }))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(pub3["edition"], "0.1.3");

        let auto_updated = run_auto_updates(reader_ws.path()).await;
        assert_eq!(auto_updated, vec![sub_id.clone()]);
        let after_auto = get_subscription(reader_ws.path(), &sub_id).unwrap();
        assert_eq!(after_auto.installed_edition.as_deref(), Some("0.1.3"));
        assert!(!after_auto.has_update);
    }

    #[tokio::test]
    async fn local_folder_release_and_delta_receive_e2e() {
        let author_ws = TempDir::new().unwrap();
        let shared_dir = TempDir::new().unwrap();
        let reader_ws = TempDir::new().unwrap();

        let mut book = create_book(
            author_ws.path(),
            "Local Handbook",
            Some("local-handbook"),
            Some("Author"),
            Some("en"),
        )
        .unwrap();
        book.meta.publish.transport = "local_folder".to_string();
        book.meta.publish.local_target_dir = shared_dir.path().to_string_lossy().to_string();
        save_book_meta(author_ws.path(), &book.meta).unwrap();

        let req1 = PublishRequest {
            mode: "instant".to_string(),
            single_html: false,
            sync_remote: true,
            bump_edition: Some(true),
            changelog: Some("v1 local".to_string()),
            include_upcoming: false,
        };
        let out1 = export_and_publish(author_ws.path(), "local-handbook", &req1, 3350, None).unwrap();
        assert_eq!(out1.edition, "0.1.1");
        assert!(shared_dir.path().join("oru-feed.json").is_file());
        assert!(shared_dir.path().join("oru-sync.json").is_file());
        assert!(shared_dir.path().join("local-handbook.oru").is_file());

        // Subscribe to the local folder path (manual receive by default)
        let sub = add_subscription(
            reader_ws.path(),
            &AddSubscriptionRequest {
                source: shared_dir.path().to_string_lossy().to_string(),
                auto_update: false,
                receive_now: false,
            },
        )
        .await
        .unwrap();
        assert_eq!(sub.source_kind, "local");
        assert_eq!(sub.available_edition.as_deref(), Some("0.1.1"));
        assert!(sub.installed_edition.is_none());

        let rep1 = receive_subscription(reader_ws.path(), &sub.id).await.unwrap();
        assert!(rep1.updated);
        assert_eq!(rep1.strategy, "local_cas_delta");
        assert_eq!(rep1.subscription.installed_edition.as_deref(), Some("0.1.1"));

        // Publish v2 to local folder -> recipient explicitly receives delta update!
        let req2 = PublishRequest {
            changelog: Some("v2 local".to_string()),
            ..req1
        };
        let out2 = export_and_publish(author_ws.path(), "local-handbook", &req2, 3350, None).unwrap();
        assert_eq!(out2.edition, "0.1.2");

        let checked = check_subscription(reader_ws.path(), &sub.id).await.unwrap();
        assert!(checked.has_update);
        assert_eq!(checked.installed_edition.as_deref(), Some("0.1.1"));
        assert_eq!(checked.available_edition.as_deref(), Some("0.1.2"));

        let rep2 = receive_subscription(reader_ws.path(), &sub.id).await.unwrap();
        assert!(rep2.updated);
        assert_eq!(rep2.strategy, "local_cas_delta");
        assert!(rep2.reused_files > 0);
        assert_eq!(rep2.subscription.installed_edition.as_deref(), Some("0.1.2"));
    }

    #[test]
    fn parent_child_topic_cycle_guard_and_delete_promotion() {
        let tmp = TempDir::new().unwrap();
        let book = create_book(tmp.path(), "Tree Book", Some("tree-book"), None, Some("en")).unwrap();
        let slug = &book.meta.slug;

        let make_doc = |s: &str, title: &str, parent: Option<&str>| EntryDoc {
            slug: s.to_string(),
            title: title.to_string(),
            locale: "en".to_string(),
            pinned: false,
            icon: "📓".to_string(),
            folder: Some("Projects".to_string()),
            parent_slug: parent.map(String::from),
            color: None,
            archived: false,
            order: None,
            tags: vec![],
            messages: vec![],
            created_at: String::new(),
            updated_at: String::new(),
        };

        save_entry(tmp.path(), slug, &make_doc("root-a", "Root A", None)).unwrap();
        save_entry(tmp.path(), slug, &make_doc("child-b", "Child B", Some("root-a"))).unwrap();
        save_entry(tmp.path(), slug, &make_doc("grand-c", "Grand C", Some("child-b"))).unwrap();

        // Self-parenting must be rejected
        assert!(save_entry(tmp.path(), slug, &make_doc("root-a", "Root A", Some("root-a"))).is_err());

        // Multi-hop circular parenting (root-a -> grand-c -> child-b -> root-a) must be rejected
        assert!(update_entry_meta(
            tmp.path(),
            slug,
            "root-a",
            EntryMetaPatch {
                parent_slug: Some(Some("grand-c".to_string())),
                ..Default::default()
            }
        )
        .is_err());

        // Deleting middle parent `child-b` promotes `grand-c` up to `root-a` (no orphans!)
        delete_entry(tmp.path(), slug, "child-b").unwrap();
        let reloaded = load_book(tmp.path(), slug).unwrap();
        let grand = reloaded.entries.iter().find(|e| e.slug == "grand-c").unwrap();
        assert_eq!(grand.parent_slug.as_deref(), Some("root-a"));
    }

    #[tokio::test]
    async fn qr_share_readonly_default_and_optin_source_import_e2e() {
        let author_ws = TempDir::new().unwrap();
        let reader_ws = TempDir::new().unwrap();

        let book = create_book(
            author_ws.path(),
            "QR Book",
            Some("qr-book"),
            Some("Author"),
            Some("en"),
        )
        .unwrap();
        seed_entry(author_ws.path(), &book.meta.slug, "notes");
        push(
            author_ws.path(),
            &book.meta.slug,
            "notes",
            "Shared via QR!",
            Some("2026-01-05T10:00:00Z"),
        );

        let author_state = StudioState::new(author_ws.path().to_path_buf(), 0);
        let author_loop = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let author_addr = author_loop.local_addr().unwrap();
        author_state.set_loopback_port(author_addr.port());

        let author_lan = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let lan_addr = author_lan.local_addr().unwrap();
        author_state.lan.set_bound_port(lan_addr.port());
        let s1 = author_state.clone();
        tokio::spawn(async move {
            let _ = axum::serve(author_loop, build_app_router(s1)).await;
        });
        let s2 = author_state.clone();
        let lan_jh = tokio::spawn(async move {
            let _ = axum::serve(author_lan, build_lan_router(s2)).await;
        });
        *author_state.lan_server_handle.write().await = Some(lan_jh.abort_handle());

        let reader_state = StudioState::new(reader_ws.path().to_path_buf(), 0);
        let reader_loop = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let reader_addr = reader_loop.local_addr().unwrap();
        reader_state.set_loopback_port(reader_addr.port());
        let rs = reader_state.clone();
        tokio::spawn(async move {
            let _ = axum::serve(reader_loop, build_app_router(rs)).await;
        });

        let client = reqwest::Client::new();
        let author_base = format!("http://{author_addr}");
        let lan_base = format!("http://{lan_addr}");
        let reader_base = format!("http://{reader_addr}");

        // 1. Default QR share (`include_source: false`) -> strictly Read-Only & advises same Wi-Fi/LAN!
        let qr_ro: serde_json::Value = client
            .post(format!("{author_base}/api/share/book/qr-book/qr"))
            .json(&json!({ "include_source": false }))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(qr_ro["mode"], "readonly");
        assert_eq!(qr_ro["can_include_source"], true);
        assert_eq!(qr_ro["same_network_required"], true);
        assert!(qr_ro["notice"]
            .as_str()
            .unwrap()
            .to_ascii_lowercase()
            .contains("same"));

        // 1b. Explicitly requesting `transport: "remote"` before setting a public URL guides to setup.
        let qr_remote_unconfigured: serde_json::Value = client
            .post(format!("{author_base}/api/share/book/qr-book/qr"))
            .json(&json!({ "include_source": false, "transport": "remote" }))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(qr_remote_unconfigured["ok"], false);
        assert_eq!(qr_remote_unconfigured["needs_remote_setup"], true);
        assert_eq!(qr_remote_unconfigured["has_remote_link"], false);

        // 2. When a public HTTPS URL IS set -> QR encodes network subscription without LAN requirement!
        let mut meta = load_book(author_ws.path(), "qr-book").unwrap().meta;
        meta.publish.public_base_url = "https://books.example.org/qr-book".to_string();
        save_book_meta(author_ws.path(), &meta).unwrap();

        let qr_net: serde_json::Value = client
            .post(format!("{author_base}/api/share/book/qr-book/qr"))
            .json(&json!({ "include_source": false }))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(qr_net["has_remote_link"], true);

        // 2b. Even when a public URL is configured, user can explicitly choose instant Local Wi-Fi (`transport: "lan"`).
        let qr_lan_explicit: serde_json::Value = client
            .post(format!("{author_base}/api/share/book/qr-book/qr"))
            .json(&json!({ "include_source": false, "transport": "lan" }))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(qr_lan_explicit["transport"], "lan");
        assert_eq!(qr_lan_explicit["has_remote_link"], true);
        assert_eq!(qr_net["ok"], true);
        assert_eq!(qr_net["mode"], "readonly");
        assert_eq!(qr_net["transport"], "network");
        assert_eq!(qr_net["same_network_required"], false);
        assert!(qr_net["share_url"]
            .as_str()
            .unwrap()
            .starts_with("oru://subscribe?url="));
        assert!(qr_net["qr_svg"].as_str().unwrap().contains("<svg"));

        // 3. Opt-in source sharing (`include_source: true`) + Recipient importing full Astro source!
        let _ = author_state.lan.enable();
        let pair_url = author_state.lan.status().pair_url;
        let token = pair_url
            .as_deref()
            .and_then(|u| u.split("pair=").nth(1))
            .map(String::from)
            .unwrap_or_else(|| {
                // In isolated CI containers without a private IPv4 route, extract token via enable + header test
                "unused".to_string()
            });
        if token != "unused" {
            let source_link = format!(
                "oru://import-source?url={}&slug=qr-book&pair={}",
                url_encode_query_val(&lan_base),
                url_encode_query_val(&token),
            );
            let imp: serde_json::Value = client
                .post(format!("{reader_base}/api/books/import-source"))
                .json(&json!({ "source_link": source_link }))
                .send()
                .await
                .unwrap()
                .json()
                .await
                .unwrap();
            assert_eq!(imp["ok"], true);
            assert_eq!(imp["slug"], "qr-book");
            assert!(imp["files_imported"].as_u64().unwrap() >= 3);
            assert!(workspace::book_has_astro_source(
                &reader_ws.path().join("qr-book")
            ));
        }

        // 4. Re-sharing a received Read-Only subscription over `/published-received/{id}/oru-feed.json`
        let lan_feed = format!("{lan_base}/published/qr-book/oru-feed.json");
        let sub: serde_json::Value = client
            .post(format!("{reader_base}/api/subscriptions"))
            .json(&json!({ "source": lan_feed, "receive_now": true }))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        let sub_id = sub["id"].as_str().unwrap();

        let sub_qr: serde_json::Value = client
            .post(format!("{reader_base}/api/share/subscription/{sub_id}/qr"))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(sub_qr["mode"], "readonly");
        assert_eq!(sub_qr["can_include_source"], false);
        assert_eq!(sub_qr["same_network_required"], true);

        let reshare_feed: serde_json::Value = client
            .get(format!(
                "{reader_base}/published-received/{sub_id}/oru-feed.json"
            ))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(reshare_feed["items"][0]["title"], "QR Book");
    }

    #[tokio::test]
    async fn web_site_native_oru_discovery_and_rss_reader_e2e() {
        let ws = TempDir::new().unwrap();
        let st = StudioState::new(ws.path().to_path_buf(), 0);
        let app_listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let app_addr = app_listener.local_addr().unwrap();
        st.set_loopback_port(app_addr.port());
        let st_clone = st.clone();
        tokio::spawn(async move {
            let _ = axum::serve(app_listener, build_app_router(st_clone)).await;
        });

        // 1. Level 1: Standard RSS/Atom static website (Read-Only Reader fallback)
        let rss_router = Router::new()
            .route(
                "/",
                get(|| async {
                    (
                        [(header::CONTENT_TYPE, "text/html; charset=utf-8")],
                        r#"<!doctype html><html lang="fa" dir="rtl"><head>
                        <title>سی‌نوشت</title>
                        <meta name="description" content="یادداشت‌ها و ایده‌ها">
                        <link rel="alternate" type="application/rss+xml" href="/rss.xml">
                        </head><body><main><h1>سی‌نوشت</h1></main></body></html>"#,
                    )
                }),
            )
            .route(
                "/rss.xml",
                get(|| async {
                    (
                        [(header::CONTENT_TYPE, "application/rss+xml; charset=utf-8")],
                        r#"<?xml version="1.0" encoding="UTF-8"?>
                        <rss version="2.0"><channel>
                          <title>سی‌نوشت</title>
                          <description>یادداشت‌ها و ایده‌ها</description>
                          <language>fa</language>
                          <item>
                            <title>اولین نوشته</title>
                            <link>/posts/hello/</link>
                            <description>خلاصهٔ کوتاه</description>
                            <pubDate>Tue, 15 Dec 2026 10:00:00 GMT</pubDate>
                            <category>آسترو</category>
                          </item>
                        </channel></rss>"#,
                    )
                }),
            )
            .route(
                "/threads.xml",
                get(|| async {
                    (
                        [(header::CONTENT_TYPE, "application/rss+xml; charset=utf-8")],
                        r#"<?xml version="1.0" encoding="UTF-8"?>
                        <rss version="2.0" xmlns:content="http://purl.org/rss/1.0/modules/content/"><channel>
                          <title>رشته‌ها | سی‌نوشت</title>
                          <item>
                            <title>رشته ۱</title>
                            <link>/threads/1/</link>
                            <description>سلام دنیا</description>
                            <content:encoded><![CDATA[<p>سلام از رشته‌های <strong>آسترو</strong>!</p>]]></content:encoded>
                            <pubDate>Tue, 15 Dec 2026 11:00:00 GMT</pubDate>
                          </item>
                        </channel></rss>"#,
                    )
                }),
            )
            .route(
                "/posts/hello/",
                get(|| async {
                    (
                        [(header::CONTENT_TYPE, "text/html; charset=utf-8")],
                        r#"<!doctype html><html lang="fa" dir="rtl"><body><main><article>
                        <h1>اولین نوشته</h1><p>متن کامل مقاله داخل صفحهٔ استاتیک آسترو.</p>
                        </article></main></body></html>"#,
                    )
                }),
            );

        let rss_listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let rss_addr = rss_listener.local_addr().unwrap();
        tokio::spawn(async move {
            let _ = axum::serve(rss_listener, rss_router).await;
        });

        let client = reqwest::Client::new();
        let base = format!("http://{app_addr}");

        let sub: serde_json::Value = client
            .post(format!("{base}/api/subscriptions"))
            .json(&json!({
                "source": format!("http://{rss_addr}/"),
                "receive_now": true
            }))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(sub["site_kind"], "rss_site");
        assert_eq!(sub["title"], "سی‌نوشت");
        assert!(sub["installed_edition"].as_str().is_some());

        let sub_id = sub["id"].as_str().unwrap();
        let info: serde_json::Value = client
            .get(format!("{base}/api/received-viewer/{sub_id}/info"))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(info["manifest"]["title"], "سی‌نوشت");
        assert_eq!(info["manifest"]["default_locale"], "fa");

        // 2. Level 2: Native Oru-Compatible Astro Website advertising `<link rel="alternate" type="application/oru+json" href="...">`
        let book = create_book(
            ws.path(),
            "Native Astro Edition",
            Some("native-astro"),
            Some("Seyal"),
            Some("en"),
        )
        .unwrap();
        seed_entry(ws.path(), &book.meta.slug, "home");
        push(
            ws.path(),
            &book.meta.slug,
            "home",
            "Full fidelity native .oru site!",
            Some("2026-12-15T10:00:00Z"),
        );
        let pub_req = PublishRequest {
            mode: "instant".into(),
            single_html: false,
            sync_remote: false,
            bump_edition: Some(false),
            changelog: None,
            include_upcoming: false,
        };
        export_and_publish(ws.path(), &book.meta.slug, &pub_req, app_addr.port(), None).unwrap();

        let native_feed_url = format!("{base}/published/native-astro/oru-feed.json");
        let native_router = Router::new().route(
            "/",
            get(move || {
                let feed_href = native_feed_url.clone();
                async move {
                    (
                        [(header::CONTENT_TYPE, "text/html; charset=utf-8")],
                        format!(
                            r#"<!doctype html><html lang="en"><head>
                            <title>Native Astro Site</title>
                            <link rel="alternate" type="application/oru+json" href="{feed_href}" />
                            </head><body><h1>Hello</h1></body></html>"#
                        ),
                    )
                }
            }),
        );
        let native_listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let native_addr = native_listener.local_addr().unwrap();
        tokio::spawn(async move {
            let _ = axum::serve(native_listener, native_router).await;
        });

        let native_sub: serde_json::Value = client
            .post(format!("{base}/api/subscriptions"))
            .json(&json!({
                "source": format!("http://{native_addr}/"),
                "receive_now": true
            }))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        // Level 2 resolves directly as a native `.oru` book (site_kind = "oru"), never falling back to RSS!
        assert_eq!(native_sub["site_kind"], "oru");
        assert_eq!(native_sub["title"], "Native Astro Edition");
        assert!(native_sub["installed_edition"].as_str().is_some());
    }

    #[tokio::test]
    async fn subscription_preview_metadata_and_compat_deserialization() {
        // 1. Legacy subscriptions.json entries lacking additive fields still deserialize cleanly.
        let legacy_json = json!({
            "id": "sub-legacy001",
            "source": "https://example.org/oru-feed.json",
            "source_kind": "network",
            "title": "Legacy Book",
            "oru_filename": "sub-legacy001.oru",
            "added_at": "2026-12-01T00:00:00Z"
        });
        let parsed: subscriptions::ReceivedSubscription =
            serde_json::from_value(legacy_json).expect("legacy subscription must deserialize");
        assert_eq!(parsed.site_kind, "oru");
        assert!(parsed.language.is_none());
        assert!(parsed.dir.is_none());
        assert!(parsed.favicon_url.is_none());

        // 2. Spin up Studio app + mock RSS site & native Oru site.
        let ws = TempDir::new().unwrap();
        let state = StudioState::new(ws.path().to_path_buf(), 0);
        let app_listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let app_addr = app_listener.local_addr().unwrap();
        state.set_loopback_port(app_addr.port());
        let router = build_app_router(state.clone());
        tokio::spawn(async move {
            let _ = axum::serve(app_listener, router).await;
        });
        let base = format!("http://{app_addr}");
        let client = reqwest::Client::new();

        // Publish a native book to preview
        let book = create_book(
            ws.path(),
            "Preview Native Book",
            Some("preview-native"),
            Some("Seyal"),
            Some("fa"),
        )
        .unwrap();
        seed_entry(ws.path(), &book.meta.slug, "intro");
        push(
            ws.path(),
            &book.meta.slug,
            "intro",
            "سلام دنیا",
            Some("2026-12-16T08:00:00Z"),
        );
        let pub_req = PublishRequest {
            mode: "instant".into(),
            single_html: false,
            sync_remote: false,
            bump_edition: Some(false),
            changelog: Some("Initial Persian preview".into()),
            include_upcoming: false,
        };
        export_and_publish(ws.path(), &book.meta.slug, &pub_req, app_addr.port(), None).unwrap();

        let feed_url = format!("{base}/published/preview-native/oru-feed.json");
        let native_site = Router::new().route(
            "/",
            get(move || {
                let fh = feed_url.clone();
                async move {
                    (
                        [(header::CONTENT_TYPE, "text/html; charset=utf-8")],
                        format!(
                            r#"<!doctype html><html lang="fa" dir="rtl"><head>
                            <title>Preview Native Book</title>
                            <link rel="icon" href="/brand/icon.png" />
                            <link rel="alternate" type="application/oru+json" href="{fh}" />
                            </head><body>Hi</body></html>"#
                        ),
                    )
                }
            }),
        );
        let nl = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let na = nl.local_addr().unwrap();
        tokio::spawn(async move {
            let _ = axum::serve(nl, native_site).await;
        });

        let preview: serde_json::Value = client
            .post(format!("{base}/api/subscriptions/preview"))
            .json(&json!({ "source": format!("http://{na}/") }))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(preview["site_kind"], "oru");
        assert_eq!(preview["title"], "Preview Native Book");
        assert_eq!(preview["author"], "Seyal");
        assert_eq!(preview["favicon_url"], format!("http://{na}/brand/icon.png"));
        assert!(preview["size_bytes"].as_u64().unwrap_or(0) > 0);
        // Preview must NOT add any subscription!
        assert!(list_subscriptions(ws.path()).is_empty());

        // 3. RSS-only site preview
        let rss_site = Router::new()
            .route(
                "/",
                get(|| async {
                    (
                        [(header::CONTENT_TYPE, "text/html; charset=utf-8")],
                        r#"<!doctype html><html lang="en"><head>
                        <title>Calm Blog</title>
                        <meta name="description" content="Essays on offline tools" />
                        <link rel="icon" href="/favicon.svg" />
                        <link rel="alternate" type="application/rss+xml" href="/rss.xml" />
                        </head><body></body></html>"#,
                    )
                }),
            )
            .route(
                "/rss.xml",
                get(|| async {
                    (
                        [(header::CONTENT_TYPE, "application/rss+xml; charset=utf-8")],
                        r#"<?xml version="1.0"?><rss version="2.0"><channel>
                        <title>Calm Blog</title><description>Essays</description><language>en</language>
                        <item><title>First Essay</title><link>/p/1</link><pubDate>Tue, 15 Dec 2026 10:00:00 GMT</pubDate><description>Hello</description></item>
                        </channel></rss>"#,
                    )
                }),
            );
        let rl = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let ra = rl.local_addr().unwrap();
        tokio::spawn(async move {
            let _ = axum::serve(rl, rss_site).await;
        });

        let rss_preview: serde_json::Value = client
            .post(format!("{base}/api/subscriptions/preview"))
            .json(&json!({ "source": format!("http://{ra}/") }))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(rss_preview["site_kind"], "rss_site");
        assert_eq!(rss_preview["title"], "Calm Blog");
        assert_eq!(rss_preview["language"], "en");
        assert_eq!(rss_preview["dir"], "ltr");
        assert_eq!(rss_preview["favicon_url"], format!("http://{ra}/favicon.svg"));

        // 4. Empty source returns 400 with clean error
        let bad_resp = client
            .post(format!("{base}/api/subscriptions/preview"))
            .json(&json!({ "source": "   " }))
            .send()
            .await
            .unwrap();
        assert_eq!(bad_resp.status(), StatusCode::BAD_REQUEST);
    }
    #[tokio::test]
    async fn saved_archive_api_toggle_media_cache_immunity_promote_and_starred_notes_e2e() {
        let dir = TempDir::new().unwrap();
        let ws = dir.path();
        let state = StudioState::new(ws.to_path_buf(), 0);
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move {
            axum::serve(listener, build_app_router(state)).await.unwrap();
        });
        let base = format!("http://{addr}");
        let client = reqwest::Client::new();

        // Seed an offline Feed cache + source subscription with local cached image.
        let sub_id = "sub-savedapi";
        let item_id = "post-savedapi";
        std::fs::create_dir_all(ws.join(".oru-received/books")).unwrap();
        let reg = json!({"subscriptions":[{
            "id": sub_id, "source": "https://site.example", "source_kind": "network",
            "title": "Example Site", "author": "Author", "oru_filename": format!("{sub_id}.oru"),
            "added_at": "2026-12-18T00:00:00Z", "site_kind": "oru", "site_url": "https://site.example",
            "language": "en", "dir": "ltr"
        }]});
        std::fs::write(ws.join(".oru-received/subscriptions.json"), serde_json::to_vec_pretty(&reg).unwrap()).unwrap();
        let cache_path = storage::feed_cache_path(ws, sub_id);
        std::fs::create_dir_all(cache_path.parent().unwrap()).unwrap();
        let cache = json!({
            "title": "Example Site", "site_url": "https://site.example", "author": "Author",
            "description": "Desc", "lang": "en", "dir": "ltr", "fetched_at": "2026-12-18T00:00:00Z",
            "items": [{
                "id": item_id, "title": "API Offline Article", "summary": "Summary",
                "link": "https://site.example/posts/api/", "published_at": "2026-12-18T00:00:00Z",
                "kind": "article", "tags": ["guide"],
                "content_html": "<p>Body copy</p><img src=\"/api/subscriptions/sub-savedapi/feed-media/pic.png\">",
                "has_full_content": true
            }], "omitted": [],
            "media": [{"filename":"pic.png","path":"feed-media/pic.png","object_url":"https://site.example/pic.png","size_bytes":4,"mime":"image/png","category":"image","sha256":null}]
        });
        std::fs::write(&cache_path, serde_json::to_vec_pretty(&cache).unwrap()).unwrap();
        let feed_media = storage::feed_media_path(ws, sub_id, "pic.png");
        std::fs::create_dir_all(feed_media.parent().unwrap()).unwrap();
        std::fs::write(&feed_media, b"PNG1").unwrap();
        storage::set_feed_note(ws, sub_id, item_id, "Private feed note").unwrap();

        // 1. One-click toggle saves the post with full snapshot + copied media.
        let toggle: serde_json::Value = client
            .post(format!("{base}/api/saved/toggle"))
            .json(&json!({"kind":"article","source_key":format!("feed:{sub_id}:{item_id}"),"source_sub_id":sub_id,"source_item_id":item_id}))
            .send().await.unwrap().json().await.unwrap();
        assert_eq!(toggle["saved"], true);
        let saved_id = toggle["item"]["id"].as_str().unwrap().to_string();
        assert_eq!(toggle["item"]["title"], "API Offline Article");
        assert_eq!(toggle["item"]["note"], "Private feed note");
        assert!(toggle["item"]["content_html"].as_str().unwrap().contains("/api/saved/media/"));
        let media_name = toggle["item"]["media_files"][0].as_str().unwrap().to_string();

        // 2. GET list supports q/kind/tag/source filters and returns tags/sources/total/saved_keys.
        let list: serde_json::Value = client
            .get(format!("{base}/api/saved?q=offline&kind=article&tag=guide&source=sub:{sub_id}"))
            .send().await.unwrap().json().await.unwrap();
        assert_eq!(list["total"], 1);
        assert!(list["tags"].as_array().unwrap().iter().any(|t| t == "guide"));
        assert!(list["sources"].as_array().unwrap().iter().any(|s| s["key"] == format!("sub:{sub_id}")));
        assert!(list["saved_keys"].as_array().unwrap().iter().any(|k| k == &format!("feed:{sub_id}:{item_id}")));

        // 3. Saved media is served safely.
        let media_resp = client.get(format!("{base}/api/saved/media/{media_name}")).send().await.unwrap();
        assert_eq!(media_resp.status(), StatusCode::OK);
        assert_eq!(media_resp.bytes().await.unwrap().as_ref(), b"PNG1");

        // 4. Cache reset + subscription deletion must NOT harm Saved item or media.
        assert!(client.post(format!("{base}/api/settings/storage/reset")).json(&json!({})).send().await.unwrap().status().is_success());
        assert!(client.delete(format!("{base}/api/subscriptions/{sub_id}")).send().await.unwrap().status().is_success());
        let after_reset: serde_json::Value = client.get(format!("{base}/api/saved")).send().await.unwrap().json().await.unwrap();
        assert_eq!(after_reset["total"], 1);
        assert_eq!(after_reset["items"][0]["content_html"], toggle["item"]["content_html"]);
        let media_again = client.get(format!("{base}/api/saved/media/{media_name}")).send().await.unwrap();
        assert_eq!(media_again.status(), StatusCode::OK);
        assert_eq!(media_again.bytes().await.unwrap().as_ref(), b"PNG1");

        // 5. PATCH note/tags/pinned/title.
        let patched: serde_json::Value = client
            .patch(format!("{base}/api/saved/{saved_id}"))
            .json(&json!({"note":"Patched note","tags":["reading","#api"],"pinned":true,"title":"Renamed API"}))
            .send().await.unwrap().json().await.unwrap();
        assert_eq!(patched["note"], "Patched note");
        assert_eq!(patched["pinned"], true);
        assert_eq!(patched["title"], "Renamed API");
        assert_eq!(patched["tags"], json!(["reading", "api"]));

        // 6. Quick memo create via POST /api/saved and delete.
        let memo: serde_json::Value = client
            .post(format!("{base}/api/saved"))
            .json(&json!({"kind":"memo","summary":"Quick thought from messenger", "tags":["memo"]}))
            .send().await.unwrap().json().await.unwrap();
        let memo_id = memo["id"].as_str().unwrap().to_string();
        assert_eq!(memo["kind"], "memo");
        assert!(memo["content_html"].as_str().unwrap().contains("Quick thought"));
        let del = client.delete(format!("{base}/api/saved/{memo_id}")).send().await.unwrap();
        assert!(del.status().is_success());

        // 7. Promote to an authored Topic copies Markdown + first image into public/media.
        let book = create_book(ws, "Saved Promote Book", Some("saved-promote"), Some("Author"), Some("en")).unwrap();
        seed_entry(ws, &book.meta.slug, "inbox");
        let promote: serde_json::Value = client
            .post(format!("{base}/api/saved/{saved_id}/promote"))
            .json(&json!({"book_slug":book.meta.slug,"entry_slug":"inbox","include_full_text":true}))
            .send().await.unwrap().json().await.unwrap();
        assert_eq!(promote["ok"], true);
        assert_eq!(promote["entry_title"], "Timeline");
        assert!(promote["media_url"].is_string());
        let entry = load_entry(ws, &book.meta.slug, "inbox").unwrap();
        let saved_msg = entry.messages.iter().find(|m| m.id == promote["message_id"].as_str().unwrap()).unwrap();
        assert!(saved_msg.body.contains("Renamed API"));
        assert!(saved_msg.body.contains("Patched note"));
        assert!(saved_msg.body.contains("Body copy"));
        assert!(ws.join(&book.meta.slug).join("public/media").join(&media_name).is_file());

        // 8. Starred-notes endpoint lists starred authored messages.
        crate::workspace::toggle_message_star(ws, &book.meta.slug, "inbox", promote["message_id"].as_str().unwrap()).unwrap();
        let starred: serde_json::Value = client.get(format!("{base}/api/saved/starred-notes")).send().await.unwrap().json().await.unwrap();
        assert!(starred.as_array().unwrap().iter().any(|n| n["book_slug"] == book.meta.slug && n["entry_slug"] == "inbox"));

        // 9. Toggle removes saved item and GC removes now-unreferenced media.
        let off: serde_json::Value = client
            .post(format!("{base}/api/saved/toggle"))
            .json(&json!({"kind":"article","source_key":format!("feed:{sub_id}:{item_id}")}))
            .send().await.unwrap().json().await.unwrap();
        assert_eq!(off["saved"], false);
        let gone = client.get(format!("{base}/api/saved/media/{media_name}")).send().await.unwrap();
        assert_eq!(gone.status(), StatusCode::NOT_FOUND);
    }

    fn make_test_static_site_zip(title: &str, heading: &str) -> Vec<u8> {
        use std::io::Write;
        let mut buf = std::io::Cursor::new(Vec::new());
        {
            let mut zw = zip::ZipWriter::new(&mut buf);
            let opts = zip::write::SimpleFileOptions::default()
                .compression_method(zip::CompressionMethod::Deflated);
            zw.start_file("dist/index.html", opts).unwrap();
            let html = format!(
                r#"<!doctype html><html lang="en" dir="ltr"><head><meta charset="utf-8"><title>{title}</title><meta name="description" content="My offline static site"><meta name="author" content="Site Author"><link rel="stylesheet" href="/assets/app.css"></head><body><h1>{heading}</h1><a href="/about/">About</a></body></html>"#
            );
            zw.write_all(html.as_bytes()).unwrap();

            zw.start_file("dist/about/index.html", opts).unwrap();
            zw.write_all(
                b"<!doctype html><html><head><title>About</title></head><body><p>About page</p></body></html>",
            )
            .unwrap();

            zw.start_file("dist/assets/app.css", opts).unwrap();
            zw.write_all(b"@font-face { src: url('/fonts/main.woff2'); } body { color: #eee; }")
                .unwrap();

            zw.start_file("dist/fonts/main.woff2", opts).unwrap();
            zw.write_all(b"WOFF2DUMMY").unwrap();

            zw.finish().unwrap();
        }
        buf.into_inner()
    }

    #[tokio::test]
    async fn static_site_zip_upload_replace_and_http_subscription_flow() {
        let tmp = tempfile::tempdir().unwrap();
        let ws = tmp.path();
        let state = StudioState::new(ws.to_path_buf(), 0);
        let app = build_app_router(state);
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        let base = format!("http://{addr}");
        let client = reqwest::Client::new();

        // 1. Direct upload of a wrapped static website `.zip` (Netlify Drop style).
        let zip_v1 = make_test_static_site_zip("Portfolio V1", "Hello Static V1");
        let upload_resp = client
            .post(format!(
                "{base}/api/subscriptions/upload?filename=my-portfolio.zip&author=Seyal"
            ))
            .header("content-type", "application/octet-stream")
            .body(zip_v1)
            .send()
            .await
            .unwrap();
        assert_eq!(upload_resp.status(), StatusCode::CREATED);
        let uploaded: serde_json::Value = upload_resp.json().await.unwrap();
        let sub_id = uploaded["id"].as_str().unwrap().to_string();
        assert_eq!(uploaded["source_kind"], "upload");
        assert_eq!(uploaded["site_kind"], "static_zip");
        assert_eq!(uploaded["title"], "Portfolio V1");
        assert_eq!(uploaded["author"], "Seyal");
        assert_eq!(uploaded["pinned_offline"], true);

        // Viewer info & served HTML + rewritten CSS work seamlessly.
        let info: serde_json::Value = client
            .get(format!("{base}/api/received-viewer/{sub_id}/info"))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(info["manifest"]["title"], "Portfolio V1");
        let index_html = client
            .get(format!("{base}/received-viewer/{sub_id}/site/index.html"))
            .send()
            .await
            .unwrap()
            .text()
            .await
            .unwrap();
        assert!(index_html.contains("Hello Static V1"));
        assert!(index_html.contains(r#"href="./assets/app.css""#));
        let css_body = client
            .get(format!("{base}/received-viewer/{sub_id}/site/assets/app.css"))
            .send()
            .await
            .unwrap()
            .text()
            .await
            .unwrap();
        assert!(css_body.contains(r#"url("../fonts/main.woff2")"#));

        // Export/download compiled `.oru` succeeds and is a valid `.oru` archive.
        let dl_resp = client
            .get(format!("{base}/api/subscriptions/{sub_id}/download-oru"))
            .send()
            .await
            .unwrap();
        assert_eq!(dl_resp.status(), StatusCode::OK);
        let exported_oru_bytes = dl_resp.bytes().await.unwrap();
        assert!(exported_oru_bytes.starts_with(b"PK\x03\x04"));

        // `check-all` succeeds cleanly without erroring on `upload://` entries.
        let checked_all: serde_json::Value = client
            .post(format!("{base}/api/subscriptions/check-all"))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        let checked_entry = checked_all
            .as_array()
            .unwrap()
            .iter()
            .find(|s| s["id"] == sub_id)
            .unwrap();
        assert!(checked_entry["last_error"].is_null());

        // 2. Re-upload replacement (`replace_id`) updates content in place & evicts viewer cache.
        let zip_v2 = make_test_static_site_zip("Portfolio V2", "Hello Static V2 Updated");
        let replace_resp = client
            .post(format!(
                "{base}/api/subscriptions/upload?filename=my-portfolio-v2.zip&replace_id={sub_id}"
            ))
            .header("content-type", "application/octet-stream")
            .body(zip_v2)
            .send()
            .await
            .unwrap();
        assert_eq!(replace_resp.status(), StatusCode::CREATED);
        let replaced: serde_json::Value = replace_resp.json().await.unwrap();
        assert_eq!(replaced["id"], sub_id);
        assert_eq!(replaced["title"], "Portfolio V2");
        let index_v2 = client
            .get(format!("{base}/received-viewer/{sub_id}/site/index.html"))
            .send()
            .await
            .unwrap()
            .text()
            .await
            .unwrap();
        assert!(index_v2.contains("Hello Static V2 Updated"));

        // 3. Uploading a native `.oru` file directly works as a passthrough (`site_kind == "oru"`).
        let native_resp = client
            .post(format!(
                "{base}/api/subscriptions/upload?filename=exported-book.oru"
            ))
            .header("content-type", "application/octet-stream")
            .body(exported_oru_bytes)
            .send()
            .await
            .unwrap();
        assert_eq!(native_resp.status(), StatusCode::CREATED);
        let native_sub: serde_json::Value = native_resp.json().await.unwrap();
        assert_eq!(native_sub["source_kind"], "upload");
        assert_eq!(native_sub["site_kind"], "oru");

        // 4. Remote HTTP `.zip` subscription with HEAD ETag update detection + auto-conversion.
        let zip_remote_state = Arc::new(Mutex::new((
            "\"etag-v1\"".to_string(),
            make_test_static_site_zip("Remote Docs V1", "Remote Zip V1"),
        )));
        let remote_state_get = zip_remote_state.clone();
        let remote_router = Router::new().route(
            "/releases/docs-site.zip",
            get({
                let st = remote_state_get.clone();
                move || {
                    let (etag, bytes) = st.lock().unwrap().clone();
                    async move {
                        let mut h = HeaderMap::new();
                        h.insert(header::CONTENT_TYPE, HeaderValue::from_static("application/zip"));
                        h.insert(header::ETAG, HeaderValue::from_str(&etag).unwrap());
                        h.insert(
                            header::CONTENT_LENGTH,
                            HeaderValue::from_str(&bytes.len().to_string()).unwrap(),
                        );
                        (StatusCode::OK, h, bytes)
                    }
                }
            }),
        );
        let remote_listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let remote_addr = remote_listener.local_addr().unwrap();
        tokio::spawn(async move { axum::serve(remote_listener, remote_router).await.unwrap() });
        let remote_zip_url = format!("http://{remote_addr}/releases/docs-site.zip");

        // Preview recognizes `.zip` static site without downloading the whole body.
        let preview: serde_json::Value = client
            .post(format!("{base}/api/subscriptions/preview"))
            .json(&json!({ "source": remote_zip_url }))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(preview["site_kind"], "static_zip");
        assert_eq!(preview["title"], "docs-site");

        // Subscribe + receive immediately converts `.zip` -> `.oru`.
        let sub_resp = client
            .post(format!("{base}/api/subscriptions"))
            .json(&json!({ "source": remote_zip_url, "receive_now": true }))
            .send()
            .await
            .unwrap();
        assert_eq!(sub_resp.status(), StatusCode::CREATED);
        let remote_sub: serde_json::Value = sub_resp.json().await.unwrap();
        let remote_sub_id = remote_sub["id"].as_str().unwrap().to_string();
        assert_eq!(remote_sub["site_kind"], "static_zip");
        assert_eq!(remote_sub["title"], "Remote Docs V1");
        assert_eq!(remote_sub["has_update"], false);

        let remote_html_v1 = client
            .get(format!("{base}/received-viewer/{remote_sub_id}/site/index.html"))
            .send()
            .await
            .unwrap()
            .text()
            .await
            .unwrap();
        assert!(remote_html_v1.contains("Remote Zip V1"));

        // Publish v2 on the remote server with a new ETag -> check detects update -> receive installs v2!
        {
            let mut guard = zip_remote_state.lock().unwrap();
            *guard = (
                "\"etag-v2\"".to_string(),
                make_test_static_site_zip("Remote Docs V2", "Remote Zip V2"),
            );
        }
        let checked: serde_json::Value = client
            .post(format!("{base}/api/subscriptions/{remote_sub_id}/check"))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(checked["has_update"], true);

        let received_v2: serde_json::Value = client
            .post(format!("{base}/api/subscriptions/{remote_sub_id}/receive"))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(received_v2["updated"], true);
        assert_eq!(received_v2["subscription"]["title"], "Remote Docs V2");
        assert_eq!(received_v2["subscription"]["has_update"], false);
        let remote_html_v2 = client
            .get(format!("{base}/received-viewer/{remote_sub_id}/site/index.html"))
            .send()
            .await
            .unwrap()
            .text()
            .await
            .unwrap();
        assert!(remote_html_v2.contains("Remote Zip V2"));
    }

    #[tokio::test]
    async fn explore_unified_stream_global_search_catalogs_and_packs_e2e() {
        let tmp = tempfile::tempdir().unwrap();
        let ws = tmp.path();
        let state = StudioState::new(ws.to_path_buf(), 0);
        let app = build_app_router(state);
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        let base = format!("http://{addr}");
        let client = reqwest::Client::new();

        // 1. Seed a personal notebook + upload a static site so global search spans scopes.
        let book = create_book(ws, "Architecture Notes", Some("arch-notes"), Some("Author"), Some("en")).unwrap();
        seed_entry(ws, &book.meta.slug, "notes");
        let zip_bytes = make_test_static_site_zip("Calm Web Guide", "Decentralized Reading Guide");
        let up = client
            .post(format!("{base}/api/subscriptions/upload?filename=calm-web.zip"))
            .header("content-type", "application/octet-stream")
            .body(zip_bytes)
            .send()
            .await
            .unwrap();
        assert_eq!(up.status(), StatusCode::CREATED);

        // 2. Unified stream includes the uploaded offline static site under Deep Reads.
        let stream: serde_json::Value = client
            .get(format!("{base}/api/explore/stream?lens=deep"))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(stream["lens"], "deep");
        assert!(stream["items"]
            .as_array()
            .unwrap()
            .iter()
            .any(|it| it["title"] == "Calm Web Guide"));

        // 3. Global offline search finds the uploaded `.oru` book AND notebook.
        let gsearch: serde_json::Value = client
            .get(format!("{base}/api/search/global?q=Calm"))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert!(gsearch["counts"]["books"].as_u64().unwrap() >= 1);

        // 4. Explore directory ships with the starter catalog; adding a static HTTP `oru-catalog.json` works.
        let dir0: serde_json::Value = client
            .get(format!("{base}/api/explore/directory"))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert!(!dir0["catalogs"].as_array().unwrap().is_empty());

        let remote_cat = json!({
            "oru_catalog_version": "1.0",
            "catalog_id": "indie-test-shelf",
            "title": "Indie Tech & Design",
            "description": "Curated static blogs",
            "icon": "🌿",
            "updated_at": "2026-12-29T00:00:00Z",
            "entries": [{
                "title": "Example Independent Blog",
                "url": "https://indie.example.org",
                "kind": "oru",
                "language": "en",
                "dir": "ltr",
                "tags": ["design", "indieweb"]
            }]
        });
        let cat_body = serde_json::to_vec(&remote_cat).unwrap();
        let cat_router = Router::new().route(
            "/oru-catalog.json",
            get(move || {
                let b = cat_body.clone();
                async move { ([(header::CONTENT_TYPE, "application/json")], b) }
            }),
        );
        let cat_listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let cat_addr = cat_listener.local_addr().unwrap();
        tokio::spawn(async move { axum::serve(cat_listener, cat_router).await.unwrap() });
        let cat_url = format!("http://{cat_addr}/oru-catalog.json");

        let add_cat = client
            .post(format!("{base}/api/explore/catalogs"))
            .json(&json!({ "source": cat_url }))
            .send()
            .await
            .unwrap();
        assert_eq!(add_cat.status(), StatusCode::CREATED);
        let added_cat: serde_json::Value = add_cat.json().await.unwrap();
        let cat_id = added_cat["id"].as_str().unwrap().to_string();

        let dir1: serde_json::Value = client
            .get(format!("{base}/api/explore/directory"))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert!(dir1["catalogs"]
            .as_array()
            .unwrap()
            .iter()
            .any(|c| c["id"] == cat_id && c["title"] == "Indie Tech & Design"));

        // 5. Pack export (JSON + OPML) & pack parse work seamlessly.
        let exp_json = client
            .get(format!("{base}/api/explore/packs/export?format=oru"))
            .send()
            .await
            .unwrap();
        assert_eq!(exp_json.status(), StatusCode::OK);
        let exp_opml = client
            .get(format!("{base}/api/explore/packs/export?format=opml"))
            .send()
            .await
            .unwrap()
            .text()
            .await
            .unwrap();
        assert!(exp_opml.contains("<opml version=\"2.0\">"));

        let parsed: serde_json::Value = client
            .post(format!("{base}/api/explore/packs/parse"))
            .json(&json!({ "content": serde_json::to_string(&remote_cat).unwrap() }))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(parsed["format"], "oru_catalog");
        assert_eq!(parsed["entries"].as_array().unwrap().len(), 1);
    }

    #[tokio::test]
    async fn folder_static_site_builder_and_media_reveal_e2e() {
        let tmp = tempfile::tempdir().unwrap();
        let ws = tmp.path();
        let state = StudioState::new(ws.to_path_buf(), 0);
        let app = build_app_router(state);
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        let base = format!("http://{addr}");
        let client = reqwest::Client::new();

        // 1. Create a folder-based static site (zero ZIP / zero Astro / Android friendly!).
        let created: serde_json::Value = client
            .post(format!("{base}/api/static-sites"))
            .json(&json!({
                "title": "سایت موبایلی من",
                "author": "Seyal",
                "language": "fa"
            }))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        let site_id = created["id"].as_str().unwrap().to_string();
        assert_eq!(created["source_kind"], "site_folder");
        assert_eq!(created["dir"], "rtl");

        // 2. Upload/paste individual AI-generated files (`style.css` + updated `index.html`) — auto-packs `.oru`!
        let put_css = client
            .put(format!("{base}/api/static-sites/{site_id}/file?path=css/style.css"))
            .body("body { background: #101522; }")
            .send()
            .await
            .unwrap();
        assert_eq!(put_css.status(), StatusCode::OK);

        let put_html = client
            .put(format!("{base}/api/static-sites/{site_id}/file?path=index.html"))
            .body(r#"<!doctype html><html lang="fa" dir="rtl"><head><title>سایت جدید</title><link rel="stylesheet" href="/css/style.css"></head><body><h1>ساخته‌شده روی اندروید</h1></body></html>"#)
            .send()
            .await
            .unwrap();
        assert_eq!(put_html.status(), StatusCode::OK);

        // 3. List files, read text file back, verify rendered `.oru` viewer + `.zip` export!
        let files: serde_json::Value = client
            .get(format!("{base}/api/static-sites/{site_id}/files"))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        let paths: Vec<&str> = files["files"]
            .as_array()
            .unwrap()
            .iter()
            .map(|f| f["path"].as_str().unwrap())
            .collect();
        assert!(paths.contains(&"index.html"));
        assert!(paths.contains(&"css/style.css"));

        let read_back: serde_json::Value = client
            .get(format!("{base}/api/static-sites/{site_id}/file?path=css/style.css"))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert!(read_back["content"].as_str().unwrap().contains("#101522"));

        let viewer_html = client
            .get(format!("{base}/received-viewer/{site_id}/site/index.html"))
            .send()
            .await
            .unwrap()
            .text()
            .await
            .unwrap();
        assert!(viewer_html.contains("ساخته‌شده روی اندروید"));
        assert!(viewer_html.contains(r#"href="./css/style.css""#));

        let zip_dl = client
            .get(format!("{base}/api/static-sites/{site_id}/download-zip"))
            .send()
            .await
            .unwrap()
            .bytes()
            .await
            .unwrap();
        assert!(zip_dl.starts_with(b"PK\x03\x04"));

        // 4. Deleting a file repacks cleanly; path traversal is rejected!
        let bad = client
            .put(format!("{base}/api/static-sites/{site_id}/file?path=../escape.html"))
            .body("bad")
            .send()
            .await
            .unwrap();
        assert_eq!(bad.status(), StatusCode::BAD_REQUEST);

        let del = client
            .delete(format!("{base}/api/static-sites/{site_id}/file?path=css/style.css"))
            .send()
            .await
            .unwrap();
        assert_eq!(del.status(), StatusCode::OK);
    }

    #[tokio::test]
    async fn native_astro_free_source_zip_export_import_and_custom_css_e2e() {
        let tmp = tempfile::tempdir().unwrap();
        let state = StudioState::new(tmp.path().to_path_buf(), 0);
        let app = build_app_router(state);
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let base = format!("http://{addr}");
        tokio::spawn(async move {
            axum::serve(listener, app).await.unwrap();
        });
        let client = reqwest::Client::new();

        // 1. Newly created book is 100% pure Oru Native Source — ZERO Astro/npm boilerplate!
        let created: serde_json::Value = client
            .post(format!("{base}/api/books"))
            .json(&json!({ "title": "Android Native Notebook", "slug": "native-notes" }))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(created["meta"]["slug"], "native-notes");
        assert!(!tmp.path().join("native-notes/package.json").exists());
        assert!(!tmp.path().join("native-notes/astro.config.mjs").exists());
        assert!(workspace::book_has_astro_source(&tmp.path().join("native-notes")));

        // 2. Save optional custom.css and verify it compiles into the .oru book's style.css
        let css_res = client
            .put(format!("{base}/api/books/native-notes/custom-css"))
            .json(&json!({ "css": "body { letter-spacing: 0.015em; /* oru-custom-marker */ }" }))
            .send()
            .await
            .unwrap();
        assert_eq!(css_res.status(), StatusCode::OK);

        let build_res = client
            .post(format!("{base}/api/books/native-notes/build-viewer"))
            .json(&json!({}))
            .send()
            .await
            .unwrap();
        assert_eq!(build_res.status(), StatusCode::OK);

        let style_css = client
            .get(format!("{base}/viewer/native-notes/site/style.css"))
            .send()
            .await
            .unwrap()
            .text()
            .await
            .unwrap();
        assert!(style_css.contains("oru-custom-marker"));

        // 3. Export portable .oru-source.zip (contains book.studio.json, entries, custom.css — zero out/ or astro files)
        let src_zip = client
            .get(format!("{base}/api/books/native-notes/export-source"))
            .send()
            .await
            .unwrap()
            .bytes()
            .await
            .unwrap();
        assert!(src_zip.starts_with(b"PK\x03\x04"));

        // 4. Import .oru-source.zip back into workspace — auto-dedupes slug and stays fully editable!
        let imp_res = client
            .post(format!("{base}/api/books/import-source-zip"))
            .body(src_zip.to_vec())
            .send()
            .await
            .unwrap();
        assert_eq!(imp_res.status(), StatusCode::CREATED);
        let imp: serde_json::Value = imp_res.json().await.unwrap();
        let imported_slug = imp["slug"].as_str().unwrap();
        assert_eq!(imported_slug, "native-notes-2");
        assert!(tmp.path().join(imported_slug).join("custom.css").is_file());
        assert!(!tmp.path().join(imported_slug).join("package.json").exists());
    }

    #[tokio::test]
    async fn bundled_vazirmatn_and_custom_fonts_crud_e2e() {
        let tmp = tempfile::tempdir().unwrap();
        let state = StudioState::new(tmp.path().to_path_buf(), 0);
        let app = build_app_router(state);
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move {
            let _ = axum::serve(listener, app).await;
        });

        let client = reqwest::Client::new();
        let base = format!("http://{addr}");

        // 1. Bundled Inter & Vazirmatn WOFF2 serve offline with wOF2 magic bytes
        let inter = client
            .get(format!("{base}/fonts/inter-vf.woff2"))
            .send()
            .await
            .unwrap();
        assert_eq!(inter.status(), StatusCode::OK);
        assert_eq!(
            inter.headers().get(header::CONTENT_TYPE).unwrap(),
            "font/woff2"
        );
        assert!(inter.bytes().await.unwrap().starts_with(b"wOF2"));

        let vazir = client
            .get(format!("{base}/fonts/vazirmatn-vf.woff2"))
            .send()
            .await
            .unwrap();
        assert_eq!(vazir.status(), StatusCode::OK);
        assert_eq!(
            vazir.headers().get(header::CONTENT_TYPE).unwrap(),
            "font/woff2"
        );
        let vazir_bytes = vazir.bytes().await.unwrap();
        assert!(vazir_bytes.starts_with(b"wOF2"));

        // 2. Reject invalid (non-font) upload
        let bad = client
            .post(format!("{base}/api/fonts?name=Fake"))
            .body(b"not-a-font-file".to_vec())
            .send()
            .await
            .unwrap();
        assert_eq!(bad.status(), StatusCode::BAD_REQUEST);

        // 3. Upload valid WOFF2 custom font
        let up = client
            .post(format!("{base}/api/fonts?name=My%20Persian&filename=my.woff2"))
            .body(vazir_bytes.to_vec())
            .send()
            .await
            .unwrap();
        assert_eq!(up.status(), StatusCode::CREATED);
        let created: serde_json::Value = up.json().await.unwrap();
        let id = created["id"].as_str().unwrap().to_string();
        assert_eq!(created["name"], "My Persian");
        assert_eq!(created["format"], "woff2");

        // 4. List & serve custom font
        let list: serde_json::Value = client
            .get(format!("{base}/api/fonts"))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(list["fonts"].as_array().unwrap().len(), 1);

        let served = client
            .get(format!("{base}/api/fonts/{id}"))
            .send()
            .await
            .unwrap();
        assert_eq!(served.status(), StatusCode::OK);
        assert!(served.bytes().await.unwrap().starts_with(b"wOF2"));

        // 5. Delete custom font
        let del = client
            .delete(format!("{base}/api/fonts/{id}"))
            .send()
            .await
            .unwrap();
        assert_eq!(del.status(), StatusCode::OK);
        let list2: serde_json::Value = client
            .get(format!("{base}/api/fonts"))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert!(list2["fonts"].as_array().unwrap().is_empty());
    }

}
