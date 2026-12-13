use crate::astro::{inspect_astro_project, run_astro_build};
use crate::audit::{audit_and_prepare_site, copy_root_cover_if_needed, AuditReport};
use crate::{MakerError, Result};
use base64::Engine;
use oru_format::{
    mime_for_path, sha256_file, validate_archive_path, CompressionClass, Manifest, OruArchive,
};
use regex::Regex;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::fs::File;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use walkdir::WalkDir;
use zip::write::SimpleFileOptions;
use zip::{DateTime, ZipWriter};

const SINGLE_HTML_WARN_BYTES: usize = 15 * 1024 * 1024;

/// Distinguishes staging directories created by concurrent packs in one process.
///
/// `pid + timestamp` is not enough: parallel callers (the packager, feed and
/// sync tests all pack at once) can land in the same clock tick, share a
/// staging directory, and clobber each other's `site/` — which shows up as a
/// non-deterministic archive hash rather than an obvious error.
static STAGING_SEQ: AtomicU64 = AtomicU64::new(0);

#[derive(Debug, Clone)]
pub struct PackOptions {
    pub project_dir: PathBuf,
    pub output_oru: PathBuf,
    pub skip_build: bool,
    pub single_html_out: Option<PathBuf>,
    pub allow_origins: Vec<String>,
    /// Optional fixed timestamp for `manifest.published_at` (used for bit-exact reproducible tests).
    pub deterministic_timestamp: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PackResult {
    pub output_oru: PathBuf,
    pub sha256: String,
    pub size_bytes: u64,
    pub total_entries: usize,
    pub deflate_entries: usize,
    pub store_entries: usize,
    pub single_html: Option<SingleHtmlResult>,
    pub audit: AuditReport,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SingleHtmlResult {
    pub output_html: PathBuf,
    pub size_bytes: usize,
    pub inlined_assets: usize,
    pub size_warning: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct InspectReport {
    pub file: PathBuf,
    pub sha256: String,
    pub size_bytes: u64,
    pub manifest: Manifest,
    pub total_entries: usize,
    pub deflate_entries: usize,
    pub store_entries: usize,
}

/// Runs the complete Astro -> Audit -> Deterministic `.oru` (+ optional `--single-html`) pipeline.
pub fn pack_astro_project(opts: &PackOptions) -> Result<PackResult> {
    let info = inspect_astro_project(&opts.project_dir)?;
    let dist_dir = if opts.skip_build {
        if !info.dist_exists {
            return Err(MakerError::Astro(format!(
                "--skip-build specified but '{}' does not exist",
                info.dist_dir.display()
            )));
        }
        info.dist_dir.clone()
    } else if info.has_astro_config {
        run_astro_build(&info)?
    } else if info.dist_exists {
        info.dist_dir.clone()
    } else {
        return Err(MakerError::Astro(
            "directory has neither astro.config.* nor a built dist/ folder".to_string(),
        ));
    };

    pack_dist_directory(&info.root, &dist_dir, opts)
}

/// Audits and packages an already-compiled static directory into a deterministic `.oru` archive.
pub fn pack_dist_directory(
    project_root: &Path,
    dist_dir: &Path,
    opts: &PackOptions,
) -> Result<PackResult> {
    let staging = std::env::temp_dir().join(format!(
        "oru-maker-stage-{}-{}-{}",
        std::process::id(),
        chrono::Utc::now().timestamp_nanos_opt().unwrap_or(0),
        STAGING_SEQ.fetch_add(1, Ordering::Relaxed)
    ));
    let staged_site = staging.join("site");
    let res = (|| -> Result<PackResult> {
        let mut audit =
            audit_and_prepare_site(project_root, dist_dir, &staged_site, &opts.allow_origins)?;

        if let Some(ts) = &opts.deterministic_timestamp {
            audit.manifest.published_at = Some(ts.clone());
        }

        // Collect all files to pack in deterministic lexicographical order.
        let mut entries: BTreeMap<String, PathBuf> = BTreeMap::new();
        if let Some(cover_path) = copy_root_cover_if_needed(project_root, &audit.manifest) {
            if let Some(cover_name) = &audit.manifest.cover {
                validate_archive_path(cover_name)?;
                entries.insert(cover_name.clone(), cover_path);
            }
        }

        for entry in WalkDir::new(&staged_site).follow_links(false) {
            let entry = entry.map_err(|e| MakerError::Audit(e.to_string()))?;
            if entry.file_type().is_file() {
                let rel = entry
                    .path()
                    .strip_prefix(&staging)
                    .map_err(|e| MakerError::Audit(e.to_string()))?;
                let posix = rel.to_string_lossy().replace('\\', "/");
                validate_archive_path(&posix)?;
                entries.insert(posix, entry.path().to_path_buf());
            }
        }

        if let Some(parent) = opts.output_oru.parent() {
            if !parent.as_os_str().is_empty() {
                std::fs::create_dir_all(parent)?;
            }
        }

        let fixed_time = DateTime::from_date_and_time(1980, 1, 1, 0, 0, 0)
            .expect("valid DOS epoch timestamp");
        let deflate_opts = SimpleFileOptions::default()
            .compression_method(CompressionClass::Deflate.zip_method())
            .last_modified_time(fixed_time)
            .unix_permissions(0o644);
        let store_opts = SimpleFileOptions::default()
            .compression_method(CompressionClass::Store.zip_method())
            .last_modified_time(fixed_time)
            .unix_permissions(0o644);

        let manifest_bytes = serde_json::to_vec_pretty(&audit.manifest)?;

        let out_file = File::create(&opts.output_oru)?;
        let mut zw = ZipWriter::new(out_file);

        // Entry #0 is always manifest.json.
        zw.start_file("manifest.json", deflate_opts)?;
        zw.write_all(&manifest_bytes)?;

        let mut deflate_entries = 1usize;
        let mut store_entries = 0usize;

        for (archive_path, disk_path) in &entries {
            let class = CompressionClass::for_path(archive_path);
            let file_opts = match class {
                CompressionClass::Deflate => {
                    deflate_entries += 1;
                    deflate_opts
                }
                CompressionClass::Store => {
                    store_entries += 1;
                    store_opts
                }
            };
            zw.start_file(archive_path, file_opts)?;
            let data = std::fs::read(disk_path)?;
            zw.write_all(&data)?;
        }

        zw.finish()?;

        // Self-verify packaged archive immediately with OruArchive::open.
        let _verified = OruArchive::open(&opts.output_oru)?;

        let size_bytes = std::fs::metadata(&opts.output_oru)?.len();
        let sha256 = sha256_file(&opts.output_oru)?;

        let single_html = if let Some(html_out) = &opts.single_html_out {
            let entry_disk = staging.join(&audit.manifest.entry);
            Some(build_single_html(&entry_disk, html_out)?)
        } else {
            None
        };

        Ok(PackResult {
            output_oru: opts.output_oru.clone(),
            sha256,
            size_bytes,
            total_entries: deflate_entries + store_entries,
            deflate_entries,
            store_entries,
            single_html,
            audit,
        })
    })();

    let _ = std::fs::remove_dir_all(&staging);
    res
}

/// Bundles a single entry HTML file and its local CSS, JS, and image assets into one standalone
/// self-contained `.html` file openable directly in any browser.
pub fn build_single_html(entry_html: &Path, output_html: &Path) -> Result<SingleHtmlResult> {
    let base_dir = entry_html.parent().unwrap_or_else(|| Path::new("."));
    let mut html = std::fs::read_to_string(entry_html)?;
    let mut inlined_assets = 0usize;

    // Inline <link rel="stylesheet" href="...">
    let css_link_re =
        Regex::new(r#"(?is)<link\b[^>]*rel\s*=\s*"stylesheet"[^>]*href\s*=\s*"([^"]+)"[^>]*/?>"#)
            .unwrap();
    html = css_link_re
        .replace_all(&html, |caps: &regex::Captures| {
            let href = &caps[1];
            if href.starts_with("http://") || href.starts_with("https://") || href.starts_with("data:") {
                return caps[0].to_string();
            }
            let asset_path = base_dir.join(href.split(['?', '#']).next().unwrap_or(href));
            if let Ok(css) = std::fs::read_to_string(&asset_path) {
                inlined_assets += 1;
                format!("<style>\n{css}\n</style>")
            } else {
                caps[0].to_string()
            }
        })
        .into_owned();

    // Inline <script ... src="..."></script>
    let script_re =
        Regex::new(r#"(?is)<script\b([^>]*)src\s*=\s*"([^"]+)"([^>]*)>\s*</script>"#).unwrap();
    html = script_re
        .replace_all(&html, |caps: &regex::Captures| {
            let before = &caps[1];
            let src = &caps[2];
            let after = &caps[3];
            if src.starts_with("http://") || src.starts_with("https://") || src.starts_with("data:") {
                return caps[0].to_string();
            }
            let asset_path = base_dir.join(src.split(['?', '#']).next().unwrap_or(src));
            if let Ok(js) = std::fs::read_to_string(&asset_path) {
                inlined_assets += 1;
                format!("<script{before}{after}>\n{js}\n</script>")
            } else {
                caps[0].to_string()
            }
        })
        .into_owned();

    // Inline local <img src="..."> as data URI.
    let img_re = Regex::new(r#"(?is)(<img\b[^>]*\bsrc\s*=\s*")([^"]+)(")"#).unwrap();
    html = img_re
        .replace_all(&html, |caps: &regex::Captures| {
            let src = &caps[2];
            if src.starts_with("http://") || src.starts_with("https://") || src.starts_with("data:") {
                return caps[0].to_string();
            }
            let clean = src.split(['?', '#']).next().unwrap_or(src);
            let asset_path = base_dir.join(clean);
            if let Ok(bytes) = std::fs::read(&asset_path) {
                let mime = mime_for_path(clean);
                let b64 = base64::engine::general_purpose::STANDARD.encode(bytes);
                inlined_assets += 1;
                format!("{}data:{mime};base64,{b64}{}", &caps[1], &caps[3])
            } else {
                caps[0].to_string()
            }
        })
        .into_owned();

    if let Some(parent) = output_html.parent() {
        if !parent.as_os_str().is_empty() {
            std::fs::create_dir_all(parent)?;
        }
    }
    std::fs::write(output_html, html.as_bytes())?;

    let size_bytes = html.len();
    let size_warning = (size_bytes > SINGLE_HTML_WARN_BYTES).then(|| {
        format!(
            "Single-HTML output is {:.1} MiB (> 15 MiB). Prefer the .oru archive format for media-rich books.",
            size_bytes as f64 / (1024.0 * 1024.0)
        )
    });

    Ok(SingleHtmlResult {
        output_html: output_html.to_path_buf(),
        size_bytes,
        inlined_assets,
        size_warning,
    })
}

/// Inspects an `.oru` archive and reports manifest, entry compression counts, and SHA-256.
pub fn inspect_oru(oru_path: impl AsRef<Path>) -> Result<InspectReport> {
    let path = oru_path.as_ref().to_path_buf();
    let archive = OruArchive::open(&path)?;
    let size_bytes = std::fs::metadata(&path)?.len();
    let sha256 = sha256_file(&path)?;

    let store_entries = archive.entries().values().filter(|e| e.is_stored).count();
    let deflate_entries = archive.entries().len() - store_entries;

    Ok(InspectReport {
        file: path,
        sha256,
        size_bytes,
        manifest: archive.manifest().clone(),
        total_entries: archive.entries().len(),
        deflate_entries,
        store_entries,
    })
}

/// Safely extracts an `.oru` archive to `out_dir` (enforcing path safety via `OruArchive`).
pub fn unpack_oru(oru_path: impl AsRef<Path>, out_dir: impl AsRef<Path>) -> Result<usize> {
    let archive = OruArchive::open(&oru_path)?;
    let out_dir = out_dir.as_ref();
    std::fs::create_dir_all(out_dir)?;

    let mut extracted = 0usize;
    for path in archive.entries().keys() {
        validate_archive_path(path)?;
        let payload = archive.read_entry(path)?;
        let dest = out_dir.join(path);
        if let Some(parent) = dest.parent() {
            std::fs::create_dir_all(parent)?;
        }
        std::fs::write(dest, payload.bytes)?;
        extracted += 1;
    }
    Ok(extracted)
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::TempDir;

    #[test]
    fn pack_is_bit_for_bit_deterministic_and_classifies_compression() {
        let dir = TempDir::new().unwrap();
        let dist = dir.path().join("dist");
        std::fs::create_dir_all(dist.join("assets")).unwrap();
        std::fs::write(
            dist.join("index.html"),
            r#"<!doctype html><html lang="fa" dir="rtl"><head><title>کتاب نمونه</title><link rel="stylesheet" href="/assets/style.css"></head><body><img src="/assets/pic.webp" alt="x"></body></html>"#,
        )
        .unwrap();
        std::fs::write(dist.join("assets/style.css"), "body { color: #111; }").unwrap();
        std::fs::write(dist.join("assets/pic.webp"), b"RIFF0000WEBPVP8 ").unwrap();

        let out1 = dir.path().join("out1.oru");
        let out2 = dir.path().join("out2.oru");
        let html_out = dir.path().join("standalone.html");

        let opts1 = PackOptions {
            project_dir: dir.path().to_path_buf(),
            output_oru: out1.clone(),
            skip_build: true,
            single_html_out: Some(html_out.clone()),
            allow_origins: vec![],
            deterministic_timestamp: Some("2026-12-08T00:00:00Z".to_string()),
        };
        let opts2 = PackOptions {
            output_oru: out2.clone(),
            single_html_out: None,
            ..opts1.clone()
        };

        let r1 = pack_dist_directory(dir.path(), &dist, &opts1).unwrap();
        let r2 = pack_dist_directory(dir.path(), &dist, &opts2).unwrap();

        assert_eq!(r1.sha256, r2.sha256);
        assert_eq!(r1.store_entries, 1); // pic.webp
        assert_eq!(r1.deflate_entries, 3); // manifest.json, index.html, style.css
        assert_eq!(r1.audit.rewritten_html_files, 1);

        let standalone = std::fs::read_to_string(html_out).unwrap();
        assert!(standalone.contains("<style>"));
        assert!(standalone.contains("data:image/webp;base64,"));
    }
}
