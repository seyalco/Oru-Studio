use crate::astro::{inspect_astro_project, run_astro_build};
use crate::audit::{
    audit_and_prepare_site, copy_root_cover_if_needed, AuditReport, ManifestOverride,
};
use crate::{MakerError, Result};
use base64::Engine;
use oru_format::{
    mime_for_path, sha256_file, validate_archive_path, CompressionClass, LocaleEntry, Manifest,
    OruArchive,
};
use regex::Regex;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use std::fs::File;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use walkdir::WalkDir;
use zip::write::SimpleFileOptions;
use zip::{DateTime, ZipArchive, ZipWriter};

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

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ImportedArchiveResult {
    pub output_oru: PathBuf,
    pub sha256: String,
    pub size_bytes: u64,
    pub manifest: Manifest,
    pub was_native_oru: bool,
    pub file_count: usize,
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

/// Creates a unique staging directory inside a guaranteed-writable location.
/// Prefers `preferred_parent` (e.g. next to the destination `.oru` inside the app workspace)
/// so Android and sandboxed hosts never fail with `EACCES` on `/data/local/tmp`, falling back
/// to `std::env::temp_dir()`.
fn create_staging_dir(preferred_parent: Option<&Path>, prefix: &str) -> Result<PathBuf> {
    let unique = format!(
        ".{prefix}-{}-{}-{}",
        std::process::id(),
        chrono::Utc::now().timestamp_nanos_opt().unwrap_or(0),
        STAGING_SEQ.fetch_add(1, Ordering::Relaxed)
    );
    if let Some(parent) = preferred_parent.filter(|p| !p.as_os_str().is_empty()) {
        if std::fs::create_dir_all(parent).is_ok() {
            let candidate = parent.join(&unique);
            if std::fs::create_dir_all(&candidate).is_ok() {
                return Ok(candidate);
            }
        }
    }
    let fallback = std::env::temp_dir().join(&unique);
    std::fs::create_dir_all(&fallback)?;
    Ok(fallback)
}

/// Audits and packages an already-compiled static directory into a deterministic `.oru` archive.
pub fn pack_dist_directory(
    project_root: &Path,
    dist_dir: &Path,
    opts: &PackOptions,
) -> Result<PackResult> {
    let staging = create_staging_dir(opts.output_oru.parent(), "oru-maker-stage")?;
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

const MAX_STATIC_ZIP_FILES: usize = 20_000;
const MAX_STATIC_ZIP_BYTES: u64 = 512 * 1024 * 1024;

fn is_archive_noise_path(norm: &str) -> bool {
    let lower = norm.to_ascii_lowercase();
    if lower.starts_with("__macosx/") || lower == "__macosx" {
        return true;
    }
    for seg in lower.split('/') {
        if seg == ".ds_store" || seg == "thumbs.db" || seg == "desktop.ini" {
            return true;
        }
    }
    false
}

fn clean_static_zip_entry_path(raw: &str) -> Result<String> {
    let norm = raw.replace('\\', "/");
    let trimmed = norm.trim_start_matches("./");
    if trimmed.is_empty() || trimmed.ends_with('/') {
        return Ok(String::new());
    }
    if trimmed.starts_with('/') || trimmed.contains('\0') {
        return Err(MakerError::Audit(format!(
            "Unsafe absolute or null path inside archive: '{raw}'"
        )));
    }
    for seg in trimmed.split('/') {
        if seg.is_empty() || seg == "." || seg == ".." || seg.contains(':') {
            return Err(MakerError::Audit(format!(
                "Unsafe path traversal segment inside archive: '{raw}'"
            )));
        }
    }
    Ok(trimmed.to_string())
}

fn extract_html_meta_tag(html: &str, name_key: &str) -> Option<String> {
    let re = Regex::new(r#"(?is)<meta\b([^>]+)>"#).ok()?;
    let name_re = Regex::new(r#"(?i)\b(?:name|property)\s*=\s*["']([^"']+)["']"#).ok()?;
    let content_re = Regex::new(r#"(?i)\bcontent\s*=\s*["']([^"']+)["']"#).ok()?;
    for caps in re.captures_iter(html) {
        let attrs = &caps[1];
        if let Some(n) = name_re.captures(attrs).map(|c| c[1].trim().to_ascii_lowercase()) {
            if n == name_key {
                if let Some(val) = content_re.captures(attrs).map(|c| c[1].trim().to_string()) {
                    if !val.is_empty() {
                        return Some(val);
                    }
                }
            }
        }
    }
    None
}

fn clean_fallback_archive_title(raw: &str) -> String {
    let trimmed = raw
        .trim()
        .rsplit(['/', '\\'])
        .next()
        .unwrap_or("Static Website");
    let stripped = trimmed
        .strip_suffix(".oru")
        .or_else(|| trimmed.strip_suffix(".ORU"))
        .or_else(|| trimmed.strip_suffix(".zip"))
        .or_else(|| trimmed.strip_suffix(".ZIP"))
        .unwrap_or(trimmed);
    let clean = stripped.replace(['_', '-'], " ").trim().to_string();
    if clean.is_empty() {
        "Static Website".to_string()
    } else {
        clean
    }
}

/// Imports either an existing `.oru` archive OR a plain static-website `.zip` archive (such as a
/// Netlify Drop / Astro / Vite / HTML export) into a validated, deterministic `.oru` archive.
pub fn import_archive_to_oru(
    src_archive: impl AsRef<Path>,
    output_oru: impl AsRef<Path>,
    fallback_title: Option<&str>,
    overrides: Option<&ManifestOverride>,
) -> Result<ImportedArchiveResult> {
    let src_archive = src_archive.as_ref();
    let output_oru = output_oru.as_ref();

    // Fast path: if the file is already a valid `.oru` archive, preserve it verbatim.
    if let Ok(arc) = OruArchive::open(src_archive) {
        let manifest = arc.manifest().clone();
        let file_count = arc.entries().len();
        drop(arc);
        if let Some(parent) = output_oru.parent() {
            if !parent.as_os_str().is_empty() {
                std::fs::create_dir_all(parent)?;
            }
        }
        if src_archive != output_oru {
            std::fs::copy(src_archive, output_oru)?;
        }
        let sha256 = sha256_file(output_oru)?;
        let size_bytes = std::fs::metadata(output_oru)?.len();
        return Ok(ImportedArchiveResult {
            output_oru: output_oru.to_path_buf(),
            sha256,
            size_bytes,
            manifest,
            was_native_oru: true,
            file_count,
        });
    }

    // Plain static website `.zip` path: inspect, safely unwrap single root folder, audit & pack!
    let src_sha = sha256_file(src_archive)?;
    let file = File::open(src_archive)?;
    let mut zip = ZipArchive::new(file).map_err(|e| {
        MakerError::Audit(format!(
            "File is neither a valid .oru book nor a readable .zip archive ({e})"
        ))
    })?;

    // First pass: validate every entry path & decide whether to strip a single wrapper directory.
    let mut raw_entries: Vec<(usize, String)> = Vec::new();
    let mut total_uncompressed: u64 = 0;
    for idx in 0..zip.len() {
        let entry = zip.by_index(idx)?;
        if entry.is_dir() {
            continue;
        }
        let clean = clean_static_zip_entry_path(entry.name())?;
        if clean.is_empty() || is_archive_noise_path(&clean) {
            continue;
        }
        if raw_entries.len() >= MAX_STATIC_ZIP_FILES {
            return Err(MakerError::Audit(format!(
                "Archive exceeds maximum allowed file count ({MAX_STATIC_ZIP_FILES})"
            )));
        }
        total_uncompressed = total_uncompressed.saturating_add(entry.size());
        if total_uncompressed > MAX_STATIC_ZIP_BYTES {
            return Err(MakerError::Audit(format!(
                "Archive uncompressed size exceeds maximum allowed limit ({} MiB)",
                MAX_STATIC_ZIP_BYTES / (1024 * 1024)
            )));
        }
        raw_entries.push((idx, clean));
    }

    if raw_entries.is_empty() {
        return Err(MakerError::Audit(
            "This .zip archive is empty. Upload a compiled static website .zip containing index.html."
                .to_string(),
        ));
    }

    // If there is no root index.html and every file lives under one top-level folder (e.g. `dist/`
    // or `my-site/`), strip that wrapper prefix cleanly.
    let has_root_index = raw_entries
        .iter()
        .any(|(_, p)| p.eq_ignore_ascii_case("index.html") || p.eq_ignore_ascii_case("index.htm"));
    let wrapper_prefix: Option<String> = if !has_root_index {
        let mut first_segments: BTreeSet<&str> = BTreeSet::new();
        let mut all_nested = true;
        for (_, p) in &raw_entries {
            if let Some((top, _rest)) = p.split_once('/') {
                first_segments.insert(top);
            } else {
                all_nested = false;
                break;
            }
        }
        if all_nested && first_segments.len() == 1 {
            first_segments
                .into_iter()
                .next()
                .map(|top| format!("{top}/"))
        } else {
            None
        }
    } else {
        None
    };

    let staging = create_staging_dir(output_oru.parent(), "oru-static-zip")?;
    let staging_dist = staging.join("dist");

    let res = (|| -> Result<ImportedArchiveResult> {
        std::fs::create_dir_all(&staging_dist)?;
        let mut extracted_paths: Vec<String> = Vec::with_capacity(raw_entries.len());
        let mut written_bytes: u64 = 0;

        for (idx, orig_path) in &raw_entries {
            let rel = match &wrapper_prefix {
                Some(pref) => orig_path.strip_prefix(pref).unwrap_or(orig_path.as_str()),
                None => orig_path.as_str(),
            };
            if rel.is_empty() {
                continue;
            }
            validate_archive_path(&format!("site/{rel}"))?;
            let dest = staging_dist.join(rel);
            if let Some(parent) = dest.parent() {
                std::fs::create_dir_all(parent)?;
            }
            let mut entry = zip.by_index(*idx)?;
            let mut buf = Vec::new();
            let cap = MAX_STATIC_ZIP_BYTES.saturating_sub(written_bytes).saturating_add(1);
            entry.by_ref().take(cap).read_to_end(&mut buf)?;
            written_bytes = written_bytes.saturating_add(buf.len() as u64);
            if written_bytes > MAX_STATIC_ZIP_BYTES {
                return Err(MakerError::Audit(format!(
                    "Archive uncompressed size exceeds maximum allowed limit ({} MiB)",
                    MAX_STATIC_ZIP_BYTES / (1024 * 1024)
                )));
            }
            std::fs::write(&dest, &buf)?;
            extracted_paths.push(rel.to_string());
        }

        // Locate HTML entry point (`index.html` at root preferred, then root `.html`, then any `.html`).
        let entry_rel = extracted_paths
            .iter()
            .find(|p| p.eq_ignore_ascii_case("index.html"))
            .or_else(|| extracted_paths.iter().find(|p| p.eq_ignore_ascii_case("index.htm")))
            .or_else(|| {
                extracted_paths
                    .iter()
                    .find(|p| !p.contains('/') && (p.ends_with(".html") || p.ends_with(".htm")))
            })
            .or_else(|| {
                extracted_paths
                    .iter()
                    .find(|p| p.ends_with(".html") || p.ends_with(".htm"))
            })
            .cloned()
            .ok_or_else(|| {
                MakerError::Audit(
                    "This .zip does not contain an index.html (or any HTML page). Upload a compiled static website archive."
                        .to_string(),
                )
            })?;

        let entry_html = std::fs::read_to_string(staging_dist.join(&entry_rel)).unwrap_or_default();
        let html_tag_re = Regex::new(r#"(?is)<html\b([^>]*)>"#).unwrap();
        let lang_re = Regex::new(r#"(?i)\blang\s*=\s*["']([^"']+)["']"#).unwrap();
        let dir_re = Regex::new(r#"(?i)\bdir\s*=\s*["']([^"']+)["']"#).unwrap();
        let title_re = Regex::new(r#"(?is)<title[^>]*>\s*(.*?)\s*</title>"#).unwrap();

        let inferred_title = title_re
            .captures(&entry_html)
            .map(|c| c[1].trim().to_string())
            .filter(|s| !s.is_empty());
        let inferred_desc = extract_html_meta_tag(&entry_html, "description")
            .or_else(|| extract_html_meta_tag(&entry_html, "og:description"));
        let inferred_author = extract_html_meta_tag(&entry_html, "author");
        let (inferred_lang, inferred_dir) = html_tag_re
            .captures(&entry_html)
            .map(|c| {
                let a = &c[1];
                let l = lang_re.captures(a).map(|m| m[1].trim().to_string());
                let d = dir_re
                    .captures(a)
                    .map(|m| m[1].trim().to_ascii_lowercase());
                (l, d)
            })
            .unwrap_or((None, None));

        let mut merged = overrides.cloned().unwrap_or_default();
        if merged.title.as_deref().map(str::trim).unwrap_or("").is_empty() {
            merged.title = inferred_title.or_else(|| {
                fallback_title.map(clean_fallback_archive_title)
            });
        }
        if merged.description.as_deref().map(str::trim).unwrap_or("").is_empty() {
            merged.description = inferred_desc;
        }
        if merged.authors.as_ref().map(|v| v.is_empty()).unwrap_or(true) {
            if let Some(a) = inferred_author {
                merged.authors = Some(vec![oru_format::Author { name: a, url: None }]);
            }
        }
        let default_locale = merged
            .default_locale
            .clone()
            .or(inferred_lang)
            .filter(|s| !s.trim().is_empty())
            .unwrap_or_else(|| "en".to_string());
        merged.default_locale = Some(default_locale.clone());

        let entry_archive_path = format!("site/{entry_rel}");
        merged.entry = Some(entry_archive_path.clone());

        if merged.locales.is_none() {
            let dir = inferred_dir.unwrap_or_else(|| {
                let lower = default_locale.to_ascii_lowercase();
                if lower.starts_with("fa")
                    || lower.starts_with("ar")
                    || lower.starts_with("he")
                    || lower.starts_with("ur")
                {
                    "rtl".to_string()
                } else {
                    "ltr".to_string()
                }
            });
            let label = match default_locale.to_ascii_lowercase().as_str() {
                "fa" => "فارسی".to_string(),
                "ar" => "العربية".to_string(),
                "en" => "English".to_string(),
                other => other.to_uppercase(),
            };
            let mut loc_map = BTreeMap::new();
            loc_map.insert(
                default_locale.clone(),
                LocaleEntry {
                    label,
                    dir,
                    entry: entry_archive_path,
                },
            );
            merged.locales = Some(loc_map);
        }

        if merged.edition.as_deref().map(str::trim).unwrap_or("").is_empty() {
            let date = chrono::Utc::now().format("%Y-%m-%d");
            merged.edition = Some(format!("{date}-{}", &src_sha[..8]));
        }
        if merged.id.as_deref().map(str::trim).unwrap_or("").is_empty() {
            let base = merged
                .title
                .as_deref()
                .or(fallback_title)
                .unwrap_or("static-site");
            let slug: String = base
                .to_ascii_lowercase()
                .chars()
                .map(|c| if c.is_ascii_alphanumeric() { c } else { '-' })
                .collect::<String>()
                .trim_matches('-')
                .to_string();
            let clean_slug = if slug.is_empty() {
                format!("site-{}", &src_sha[..8])
            } else {
                slug.chars().take(64).collect()
            };
            merged.id = Some(clean_slug);
        }

        std::fs::write(
            staging.join("oru.manifest.json"),
            serde_json::to_vec_pretty(&merged)?,
        )?;

        let pack_opts = PackOptions {
            project_dir: staging.clone(),
            output_oru: output_oru.to_path_buf(),
            skip_build: true,
            single_html_out: None,
            allow_origins: Vec::new(),
            deterministic_timestamp: None,
        };
        let packed = pack_dist_directory(&staging, &staging_dist, &pack_opts)?;
        Ok(ImportedArchiveResult {
            output_oru: packed.output_oru,
            sha256: packed.sha256,
            size_bytes: packed.size_bytes,
            manifest: packed.audit.manifest,
            was_native_oru: false,
            file_count: packed.total_entries,
        })
    })();

    let _ = std::fs::remove_dir_all(&staging);
    res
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

    #[test]
    fn imports_wrapped_static_site_zip_rewriting_html_and_css_and_rejects_zip_slip() {
        let dir = TempDir::new().unwrap();
        let zip_path = dir.path().join("my-portfolio.zip");
        {
            let f = File::create(&zip_path).unwrap();
            let mut zw = ZipWriter::new(f);
            let opts = SimpleFileOptions::default();
            zw.start_file("__MACOSX/._index.html", opts).unwrap();
            zw.write_all(b"noise").unwrap();
            zw.start_file("dist/index.html", opts).unwrap();
            zw.write_all(
                r#"<!doctype html><html lang="fa" dir="rtl"><head><title>وبسایت نمونه</title><meta name="description" content="نمونه استاتیک"><link rel="stylesheet" href="/assets/app.css"></head><body><a href="/about/">درباره</a></body></html>"#.as_bytes(),
            )
            .unwrap();
            zw.start_file("dist/about/index.html", opts).unwrap();
            zw.write_all(
                r#"<!doctype html><html lang="fa" dir="rtl"><head><title>درباره ما</title></head><body><a href="/">خانه</a></body></html>"#.as_bytes(),
            )
            .unwrap();
            zw.start_file("dist/assets/app.css", opts).unwrap();
            zw.write_all(br#"body { background: url("/assets/bg.webp"); }"#)
                .unwrap();
            zw.start_file("dist/assets/bg.webp", opts).unwrap();
            zw.write_all(b"RIFF0000WEBPVP8 ").unwrap();
            zw.finish().unwrap();
        }

        let out_oru = dir.path().join("imported.oru");
        let imported =
            import_archive_to_oru(&zip_path, &out_oru, Some("my-portfolio.zip"), None).unwrap();
        assert!(!imported.was_native_oru);
        assert_eq!(imported.manifest.title, "وبسایت نمونه");
        assert_eq!(imported.manifest.description.as_deref(), Some("نمونه استاتیک"));
        assert_eq!(imported.manifest.default_locale, "fa");
        assert_eq!(imported.manifest.entry, "site/index.html");
        assert_eq!(imported.manifest.locales.len(), 1); // `about/` must NOT become a fake locale!

        let arc = OruArchive::open(&out_oru).unwrap();
        let idx_html = String::from_utf8(arc.read_entry("site/index.html").unwrap().bytes).unwrap();
        assert!(idx_html.contains("./assets/app.css"));
        assert!(idx_html.contains("./about/index.html"));
        let css = String::from_utf8(arc.read_entry("site/assets/app.css").unwrap().bytes).unwrap();
        assert!(css.contains("../assets/bg.webp"));

        // Re-importing the produced `.oru` takes the native passthrough path.
        let out_oru2 = dir.path().join("passthrough.oru");
        let pass = import_archive_to_oru(&out_oru, &out_oru2, None, None).unwrap();
        assert!(pass.was_native_oru);
        assert_eq!(pass.sha256, imported.sha256);

        // Zip-slip path must be rejected cleanly.
        let evil_zip = dir.path().join("evil.zip");
        {
            let f = File::create(&evil_zip).unwrap();
            let mut zw = ZipWriter::new(f);
            zw.start_file("../escape.html", SimpleFileOptions::default())
                .unwrap();
            zw.write_all(b"<h1>bad</h1>").unwrap();
            zw.finish().unwrap();
        }
        assert!(import_archive_to_oru(&evil_zip, dir.path().join("bad.oru"), None, None).is_err());
    }
}
