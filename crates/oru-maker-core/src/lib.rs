//! Shared core engine for Oru Maker's CLI, TUI, and GUI adapters.

pub mod astro;
pub mod audit;
pub mod feed;
pub mod packager;
pub mod scaffold;
pub mod sync;

pub use astro::{inspect_astro_project, run_astro_build, AstroProjectInfo, PackageManager};
pub use audit::{
    audit_and_prepare_site, AuditDiagnostic, AuditReport, AuditSeverity, ManifestOverride,
};
pub use feed::{
    feed_init, feed_set_discovery, feed_update, feed_verify, subscribe_deep_link, FeedInitOptions,
    FeedUpdateOptions, FeedVerifyReport,
};
pub use packager::{
    build_single_html, import_archive_to_oru, inspect_oru, pack_astro_project, pack_dist_directory,
    unpack_oru, ImportedArchiveResult, InspectReport, PackOptions, PackResult, SingleHtmlResult,
};
pub use scaffold::{scaffold_template, TemplateKind};
pub use sync::{export_sync_tree, SyncExportReport};

use thiserror::Error;

#[derive(Debug, Error)]
pub enum MakerError {
    #[error("format error: {0}")]
    Format(#[from] oru_format::FormatError),

    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),

    #[error("JSON error: {0}")]
    Json(#[from] serde_json::Error),

    #[error("ZIP error: {0}")]
    Zip(#[from] zip::result::ZipError),

    #[error("Astro project error: {0}")]
    Astro(String),

    #[error("audit failed: {0}")]
    Audit(String),

    #[error("feed error: {0}")]
    Feed(String),
}

pub type Result<T> = std::result::Result<T, MakerError>;
