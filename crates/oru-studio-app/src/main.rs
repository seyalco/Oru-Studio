//! Standalone Desktop Studio executable (`oru-studio`) serving an embedded Studio UI on
//! `127.0.0.1:3350` over a managed local workspace (`~/OruBooks/`), powered by `oru-maker-core`.

mod renderer;
mod workspace;

use axum::extract::{DefaultBodyLimit, Path as AxumPath, State};
use axum::http::{header, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::{delete, get, post, put};
use axum::{Json, Router};
use base64::Engine;
use clap::Parser;
use oru_maker_core::{
    feed_update, pack_astro_project, pack_dist_directory, FeedUpdateOptions, PackOptions,
};
use serde::Deserialize;
use serde_json::json;
use std::net::SocketAddr;
use std::path::PathBuf;
use std::sync::Arc;
use workspace::{
    create_book, delete_chapter, delete_media, delete_note, list_books, load_book, save_book_meta,
    save_chapter, save_media, save_note, ChapterDoc, NoteDoc, StudioBookMeta,
};

const STUDIO_HTML: &str = include_str!("../../../ui/index.html");
const STUDIO_CSS: &str = include_str!("../../../ui/styles.css");
const STUDIO_JS: &str = include_str!("../../../ui/app.js");

#[derive(Parser)]
#[command(
    name = "oru-studio",
    version,
    about = "Oru Studio — Zero-friction standalone desktop authoring studio for .oru interactive books."
)]
struct Cli {
    /// Managed workspace directory holding book folders (defaults to ~/OruBooks).
    #[arg(long)]
    workspace: Option<PathBuf>,

    /// Loopback bind port (default 3350).
    #[arg(long, default_value_t = 3350)]
    port: u16,
}

#[derive(Clone)]
struct StudioState {
    workspace_dir: Arc<PathBuf>,
}

fn build_router(state: StudioState) -> Router {
    Router::new()
        .route("/", get(serve_html))
        .route("/styles.css", get(serve_css))
        .route("/app.js", get(serve_js))
        .route("/api/workspace", get(api_workspace_info))
        .route("/api/books", get(api_list_books).post(api_create_book))
        .route("/api/books/{slug}", get(api_get_book))
        .route("/api/books/{slug}/meta", put(api_save_meta))
        .route("/api/books/{slug}/chapters", post(api_save_chapter))
        .route("/api/books/{slug}/chapters/{ch}", delete(api_delete_chapter))
        .route("/api/books/{slug}/notes", post(api_save_note))
        .route("/api/books/{slug}/notes/{id}", delete(api_delete_note))
        .route(
            "/api/books/{slug}/media",
            post(api_upload_media).layer(DefaultBodyLimit::max(256 * 1024 * 1024)),
        )
        .route("/api/books/{slug}/media/{filename}", delete(api_delete_media))
        .route("/api/books/{slug}/render-preview", post(api_render_preview))
        .route("/api/books/{slug}/export", post(api_export_book))
        .route("/preview/{slug}/{*path}", get(serve_preview_file))
        .with_state(state)
}

async fn serve_html() -> impl IntoResponse {
    ([(header::CONTENT_TYPE, "text/html; charset=utf-8")], STUDIO_HTML)
}

async fn serve_css() -> impl IntoResponse {
    ([(header::CONTENT_TYPE, "text/css; charset=utf-8")], STUDIO_CSS)
}

async fn serve_js() -> impl IntoResponse {
    (
        [(header::CONTENT_TYPE, "application/javascript; charset=utf-8")],
        STUDIO_JS,
    )
}

async fn api_workspace_info(State(st): State<StudioState>) -> impl IntoResponse {
    Json(json!({
        "workspace_dir": st.workspace_dir.as_ref(),
        "version": env!("CARGO_PKG_VERSION"),
    }))
}

async fn api_list_books(State(st): State<StudioState>) -> Response {
    match list_books(&st.workspace_dir) {
        Ok(books) => (StatusCode::OK, Json(books)).into_response(),
        Err(e) => (StatusCode::INTERNAL_SERVER_ERROR, Json(json!({ "error": e.to_string() }))).into_response(),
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
        Err(e) => (StatusCode::BAD_REQUEST, Json(json!({ "error": e.to_string() }))).into_response(),
    }
}

async fn api_get_book(
    State(st): State<StudioState>,
    AxumPath(slug): AxumPath<String>,
) -> Response {
    match load_book(&st.workspace_dir, &slug) {
        Ok(book) => (StatusCode::OK, Json(book)).into_response(),
        Err(e) => (StatusCode::NOT_FOUND, Json(json!({ "error": e.to_string() }))).into_response(),
    }
}

async fn api_save_meta(
    State(st): State<StudioState>,
    AxumPath(slug): AxumPath<String>,
    Json(mut meta): Json<StudioBookMeta>,
) -> Response {
    meta.slug = slug;
    match save_book_meta(&st.workspace_dir, &meta) {
        Ok(()) => (StatusCode::OK, Json(json!({ "ok": true }))).into_response(),
        Err(e) => (StatusCode::BAD_REQUEST, Json(json!({ "error": e.to_string() }))).into_response(),
    }
}

async fn api_save_chapter(
    State(st): State<StudioState>,
    AxumPath(slug): AxumPath<String>,
    Json(ch): Json<ChapterDoc>,
) -> Response {
    match save_chapter(&st.workspace_dir, &slug, &ch) {
        Ok(saved) => (StatusCode::OK, Json(saved)).into_response(),
        Err(e) => (StatusCode::BAD_REQUEST, Json(json!({ "error": e.to_string() }))).into_response(),
    }
}

async fn api_delete_chapter(
    State(st): State<StudioState>,
    AxumPath((slug, ch)): AxumPath<(String, String)>,
) -> Response {
    match delete_chapter(&st.workspace_dir, &slug, &ch) {
        Ok(()) => (StatusCode::OK, Json(json!({ "ok": true }))).into_response(),
        Err(e) => (StatusCode::BAD_REQUEST, Json(json!({ "error": e.to_string() }))).into_response(),
    }
}

async fn api_save_note(
    State(st): State<StudioState>,
    AxumPath(slug): AxumPath<String>,
    Json(note): Json<NoteDoc>,
) -> Response {
    match save_note(&st.workspace_dir, &slug, &note) {
        Ok(saved) => (StatusCode::OK, Json(saved)).into_response(),
        Err(e) => (StatusCode::BAD_REQUEST, Json(json!({ "error": e.to_string() }))).into_response(),
    }
}

async fn api_delete_note(
    State(st): State<StudioState>,
    AxumPath((slug, id)): AxumPath<(String, String)>,
) -> Response {
    match delete_note(&st.workspace_dir, &slug, &id) {
        Ok(()) => (StatusCode::OK, Json(json!({ "ok": true }))).into_response(),
        Err(e) => (StatusCode::BAD_REQUEST, Json(json!({ "error": e.to_string() }))).into_response(),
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
        Ok(item) => (StatusCode::CREATED, Json(item)).into_response(),
        Err(e) => (StatusCode::BAD_REQUEST, Json(json!({ "error": e.to_string() }))).into_response(),
    }
}

async fn api_delete_media(
    State(st): State<StudioState>,
    AxumPath((slug, filename)): AxumPath<(String, String)>,
) -> Response {
    match delete_media(&st.workspace_dir, &slug, &filename) {
        Ok(()) => (StatusCode::OK, Json(json!({ "ok": true }))).into_response(),
        Err(e) => (StatusCode::BAD_REQUEST, Json(json!({ "error": e.to_string() }))).into_response(),
    }
}

async fn api_render_preview(
    State(st): State<StudioState>,
    AxumPath(slug): AxumPath<String>,
) -> Response {
    let book = match load_book(&st.workspace_dir, &slug) {
        Ok(b) => b,
        Err(e) => return (StatusCode::NOT_FOUND, Json(json!({ "error": e.to_string() }))).into_response(),
    };
    match renderer::render_instant_dist(&book) {
        Ok(_) => (
            StatusCode::OK,
            Json(json!({
                "ok": true,
                "preview_url": format!("/preview/{}/{}/index.html", book.meta.slug, book.meta.default_locale),
            })),
        )
            .into_response(),
        Err(e) => (StatusCode::INTERNAL_SERVER_ERROR, Json(json!({ "error": e.to_string() }))).into_response(),
    }
}

#[derive(Deserialize)]
struct ExportBody {
    /// `"instant"` (zero-Node built-in base renderer) or `"astro"` (full `astro build`).
    #[serde(default = "default_mode")]
    mode: String,
    #[serde(default)]
    single_html: bool,
    feed_download_url: Option<String>,
    changelog: Option<String>,
}

fn default_mode() -> String {
    "instant".to_string()
}

async fn api_export_book(
    State(st): State<StudioState>,
    AxumPath(slug): AxumPath<String>,
    Json(body): Json<ExportBody>,
) -> Response {
    let book = match load_book(&st.workspace_dir, &slug) {
        Ok(b) => b,
        Err(e) => return (StatusCode::NOT_FOUND, Json(json!({ "error": e.to_string() }))).into_response(),
    };

    let out_dir = book.path.join("out");
    let _ = std::fs::create_dir_all(&out_dir);
    let output_oru = out_dir.join(format!("{}.oru", book.meta.slug));
    let single_html_out = body
        .single_html
        .then(|| out_dir.join(format!("{}.html", book.meta.slug)));

    let pack_opts = PackOptions {
        project_dir: book.path.clone(),
        output_oru: output_oru.clone(),
        skip_build: body.mode != "astro",
        single_html_out,
        allow_origins: book.meta.allowed_origins.clone(),
        deterministic_timestamp: None,
    };

    let pack_res = if body.mode == "astro" {
        pack_astro_project(&pack_opts)
    } else {
        match renderer::render_instant_dist(&book) {
            Ok(dist_dir) => pack_dist_directory(&book.path, &dist_dir, &pack_opts),
            Err(e) => {
                return (
                    StatusCode::INTERNAL_SERVER_ERROR,
                    Json(json!({ "error": e.to_string() })),
                )
                    .into_response()
            }
        }
    };

    let pack_res = match pack_res {
        Ok(r) => r,
        Err(e) => {
            return (
                StatusCode::BAD_REQUEST,
                Json(json!({ "error": e.to_string() })),
            )
                .into_response()
        }
    };

    let mut feed_path_out: Option<PathBuf> = None;
    if let Some(url) = body.feed_download_url.filter(|u| !u.trim().is_empty()) {
        let feed_path = out_dir.join("oru-feed.json");
        if let Err(e) = feed_update(&FeedUpdateOptions {
            feed_path: feed_path.clone(),
            oru_path: output_oru,
            download_url: url,
            changelog: body.changelog,
            force: true,
        }) {
            return (
                StatusCode::BAD_REQUEST,
                Json(json!({ "error": format!("packaged .oru succeeded, but feed update failed: {e}") })),
            )
                .into_response();
        }
        feed_path_out = Some(feed_path);
    }

    (
        StatusCode::OK,
        Json(json!({
            "pack": pack_res,
            "feed_path": feed_path_out,
        })),
    )
        .into_response()
}

async fn serve_preview_file(
    State(st): State<StudioState>,
    AxumPath((slug, req_path)): AxumPath<(String, String)>,
) -> Response {
    let Ok(slug) = workspace::sanitize_slug(&slug) else {
        return (StatusCode::BAD_REQUEST, "invalid slug").into_response();
    };
    if req_path.contains("..") || req_path.contains('\\') {
        return (StatusCode::BAD_REQUEST, "unsafe path").into_response();
    }
    let dist_file = st.workspace_dir.join(&slug).join("dist").join(&req_path);
    let target = if dist_file.is_file() {
        dist_file
    } else {
        dist_file.join("index.html")
    };
    match std::fs::read(&target) {
        Ok(bytes) => {
            let mime = oru_format::mime_for_path(&target.to_string_lossy());
            ([(header::CONTENT_TYPE, mime)], bytes).into_response()
        }
        Err(_) => (StatusCode::NOT_FOUND, "preview file not built yet").into_response(),
    }
}

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let cli = Cli::parse();
    let workspace_dir = cli.workspace.unwrap_or_else(|| {
        dirs::home_dir()
            .unwrap_or_else(|| PathBuf::from("."))
            .join("OruBooks")
    });
    std::fs::create_dir_all(&workspace_dir)?;

    let state = StudioState {
        workspace_dir: Arc::new(workspace_dir.clone()),
    };

    let addr = SocketAddr::from(([127, 0, 0, 1], cli.port));
    let listener = tokio::net::TcpListener::bind(addr).await?;
    println!("Oru Studio running at http://{addr}");
    println!("Managed workspace: {}", workspace_dir.display());
    axum::serve(listener, build_router(state)).await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use oru_format::OruArchive;
    use tempfile::TempDir;

    #[tokio::test]
    async fn studio_end_to_end_create_upload_media_and_export_oru() {
        let dir = TempDir::new().unwrap();
        let state = StudioState {
            workspace_dir: Arc::new(dir.path().to_path_buf()),
        };

        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move {
            axum::serve(listener, build_router(state)).await.unwrap();
        });

        let client = reqwest::Client::new();

        // 1. Create a bilingual personal book.
        let created: serde_json::Value = client
            .post(format!("http://{addr}/api/books"))
            .json(&json!({
                "title": "دفترچه شخصی من",
                "slug": "my-archive",
                "author": "Seyal",
                "default_locale": "fa"
            }))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(created["meta"]["slug"], "my-archive");

        // 2. Upload local voice memo (.opus) and image (.webp) into Local Media Vault (no R2!).
        let b64 = base64::engine::general_purpose::STANDARD;
        client
            .post(format!("http://{addr}/api/books/my-archive/media"))
            .json(&json!({
                "filename": "voice-intro.opus",
                "bytes_base64": b64.encode(b"OggS-fake-opus-voice-note")
            }))
            .send()
            .await
            .unwrap()
            .error_for_status()
            .unwrap();

        client
            .post(format!("http://{addr}/api/books/my-archive/media"))
            .json(&json!({
                "filename": "diagram.webp",
                "bytes_base64": b64.encode(b"RIFF0000WEBPVP8 ")
            }))
            .send()
            .await
            .unwrap()
            .error_for_status()
            .unwrap();

        // 3. Save a Persian chapter referencing the local voice & image.
        client
            .post(format!("http://{addr}/api/books/my-archive/chapters"))
            .json(&json!({
                "slug": "lesson-2",
                "title": "فصل ۲: صدا و تصویر آفلاین",
                "locale": "fa",
                "order": 2,
                "body": "این یک ویس محلی است:\n\n![توضیح صوتی](media/voice-intro.opus)\n\n![نمودار](media/diagram.webp)",
                "updated_at": ""
            }))
            .send()
            .await
            .unwrap()
            .error_for_status()
            .unwrap();

        // 4. Export deterministic .oru + single-HTML + oru-feed.json via oru-maker-core!
        let exported: serde_json::Value = client
            .post(format!("http://{addr}/api/books/my-archive/export"))
            .json(&json!({
                "mode": "instant",
                "single_html": true,
                "feed_download_url": "https://example.org/my-archive.oru",
                "changelog": "Added voice note and diagram"
            }))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();

        let oru_path = PathBuf::from(exported["pack"]["output_oru"].as_str().unwrap());
        let arc = OruArchive::open(&oru_path).unwrap();
        assert_eq!(arc.manifest().id, "org.oru.studio.my-archive");
        assert!(arc.entries().get("site/media/voice-intro.opus").unwrap().is_stored);
        assert!(arc.entries().get("site/media/diagram.webp").unwrap().is_stored);
        assert!(!arc.entries().get("site/fa/lesson-2/index.html").unwrap().is_stored);

        let html = String::from_utf8(arc.read_entry("site/fa/lesson-2/index.html").unwrap().bytes).unwrap();
        assert!(html.contains("<audio controls"));
        assert!(html.contains("../../media/voice-intro.opus"));
        assert!(html.contains("<img src=\"../../media/diagram.webp\""));
    }
}
