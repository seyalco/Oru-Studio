use crate::{MakerError, Result};
use chrono::Utc;
use oru_format::{
    is_valid_https_origin, Author, GeneratorInfo, LocaleEntry, Manifest, Permissions, ReadingMode,
    SearchConfig, SubscriptionHint, TocEntry, ORU_FORMAT_VERSION,
};
use regex::Regex;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use walkdir::WalkDir;

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum AuditSeverity {
    Info,
    Warning,
    Error,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AuditDiagnostic {
    pub severity: AuditSeverity,
    pub code: String,
    pub file: Option<String>,
    pub message: String,
    pub hint: Option<String>,
}

/// Optional author-provided metadata file (`oru.manifest.json`) in the Astro project root.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct ManifestOverride {
    pub id: Option<String>,
    pub title: Option<String>,
    pub subtitle: Option<String>,
    pub description: Option<String>,
    pub authors: Option<Vec<Author>>,
    pub license: Option<String>,
    pub edition: Option<String>,
    pub default_locale: Option<String>,
    pub reading_mode: Option<ReadingMode>,
    pub entry: Option<String>,
    pub cover: Option<String>,
    pub locales: Option<BTreeMap<String, LocaleEntry>>,
    pub toc: Option<Vec<TocEntry>>,
    pub subscription: Option<SubscriptionHint>,
    pub permissions: Option<Permissions>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AuditReport {
    pub manifest: Manifest,
    pub file_count: usize,
    pub rewritten_html_files: usize,
    pub detected_external_origins: Vec<String>,
    pub unapproved_external_origins: Vec<String>,
    pub diagnostics: Vec<AuditDiagnostic>,
}

/// Copies a compiled `dist/` directory into `staged_site_dir`, normalizes root-absolute asset
/// references into relative paths (for offline & custom-protocol portability), audits links and
/// external origins, and synthesizes a validated `Manifest`.
pub fn audit_and_prepare_site(
    project_root: &Path,
    dist_dir: &Path,
    staged_site_dir: &Path,
    extra_allowed_origins: &[String],
) -> Result<AuditReport> {
    if !dist_dir.is_dir() {
        return Err(MakerError::Audit(format!(
            "dist directory '{}' does not exist",
            dist_dir.display()
        )));
    }
    std::fs::create_dir_all(staged_site_dir)?;

    // 1. Copy compiled output into staged_site_dir cleanly.
    let mut site_files: BTreeSet<String> = BTreeSet::new();
    for entry in WalkDir::new(dist_dir).follow_links(false) {
        let entry = entry.map_err(|e| MakerError::Audit(format!("walk error: {e}")))?;
        let rel = entry
            .path()
            .strip_prefix(dist_dir)
            .map_err(|e| MakerError::Audit(e.to_string()))?;
        if rel.as_os_str().is_empty() {
            continue;
        }
        let target = staged_site_dir.join(rel);
        if entry.file_type().is_dir() {
            std::fs::create_dir_all(&target)?;
        } else if entry.file_type().is_file() {
            if let Some(parent) = target.parent() {
                std::fs::create_dir_all(parent)?;
            }
            std::fs::copy(entry.path(), &target)?;
            let posix = rel.to_string_lossy().replace('\\', "/");
            site_files.insert(posix);
        }
    }

    // 2. Load optional oru.manifest.json override.
    let override_path = project_root.join("oru.manifest.json");
    let overrides: ManifestOverride = if override_path.is_file() {
        let raw = std::fs::read_to_string(&override_path)?;
        serde_json::from_str(&raw)?
    } else {
        ManifestOverride::default()
    };

    // 3. Scan & normalize HTML and CSS files.
    let attr_re = Regex::new(r#"(?i)\b(href|src|poster)\s*=\s*"([^"]+)""#).unwrap();
    let css_url_re = Regex::new(r#"(?i)url\(\s*['"]?([^)'"\s]+)['"]?\s*\)"#).unwrap();
    let html_tag_re = Regex::new(r#"(?is)<html\b([^>]*)>"#).unwrap();
    let lang_re = Regex::new(r#"(?i)\blang\s*=\s*"([^"]+)""#).unwrap();
    let dir_re = Regex::new(r#"(?i)\bdir\s*=\s*"([^"]+)""#).unwrap();
    let title_re = Regex::new(r#"(?is)<title>\s*(.*?)\s*</title>"#).unwrap();

    let mut diagnostics: Vec<AuditDiagnostic> = Vec::new();
    let mut detected_external_origins: BTreeSet<String> = BTreeSet::new();
    let mut rewritten_html_files = 0usize;
    let mut discovered_locales: BTreeMap<String, LocaleEntry> = BTreeMap::new();
    let mut discovered_toc: Vec<TocEntry> = Vec::new();
    let mut inferred_title: Option<String> = None;
    let mut inferred_default_locale: Option<String> = None;

    for rel_posix in &site_files {
        let abs_path = staged_site_dir.join(rel_posix);
        if rel_posix.ends_with(".html") || rel_posix.ends_with(".htm") {
            let original = std::fs::read_to_string(&abs_path)?;
            let depth = rel_posix.matches('/').count();
            let prefix_to_root = if depth == 0 {
                "./".to_string()
            } else {
                "../".repeat(depth)
            };

            // Extract html lang, dir, and title for manifest synthesis.
            let mut page_lang = None;
            let mut page_dir = None;
            if let Some(caps) = html_tag_re.captures(&original) {
                let attrs = &caps[1];
                page_lang = lang_re.captures(attrs).map(|c| c[1].trim().to_string());
                page_dir = dir_re
                    .captures(attrs)
                    .map(|c| c[1].trim().to_ascii_lowercase());
            }
            let page_title = title_re
                .captures(&original)
                .map(|c| c[1].trim().to_string())
                .filter(|t| !t.is_empty());

            if rel_posix == "index.html" {
                if inferred_title.is_none() {
                    inferred_title = page_title.clone();
                }
                if inferred_default_locale.is_none() {
                    inferred_default_locale = page_lang.clone();
                }
            }

            // Detect top-level locale index pages like fa/index.html or en/index.html.
            if let Some(locale_code) = rel_posix.strip_suffix("/index.html") {
                if !locale_code.contains('/') && locale_code.len() <= 8 {
                    let dir = page_dir.clone().unwrap_or_else(|| {
                        if matches!(locale_code, "fa" | "ar" | "he" | "ur") {
                            "rtl".to_string()
                        } else {
                            "ltr".to_string()
                        }
                    });
                    let label = match locale_code {
                        "fa" => "فارسی".to_string(),
                        "ar" => "العربية".to_string(),
                        "en" => "English".to_string(),
                        other => other.to_uppercase(),
                    };
                    discovered_locales.insert(
                        locale_code.to_string(),
                        LocaleEntry {
                            label,
                            dir,
                            entry: format!("site/{rel_posix}"),
                        },
                    );
                }
            }

            if let Some(title) = page_title {
                let locale = rel_posix.split('/').next().and_then(|seg| {
                    if discovered_locales.contains_key(seg) || matches!(seg, "fa" | "en" | "ar") {
                        Some(seg.to_string())
                    } else {
                        None
                    }
                });
                discovered_toc.push(TocEntry {
                    title,
                    locale,
                    path: format!("site/{rel_posix}"),
                    children: Vec::new(),
                });
            }

            // Audit & rewrite root-absolute internal links to relative paths.
            let mut changed = false;
            let rewritten = attr_re.replace_all(&original, |caps: &regex::Captures| {
                let attr = &caps[1];
                let val = &caps[2];

                if let Some(origin) = extract_external_origin(val) {
                    if attr.eq_ignore_ascii_case("src") || val.ends_with(".css") {
                        detected_external_origins.insert(origin);
                    }
                    return caps[0].to_string();
                }

                // Rewrite root-absolute internal paths (`/foo/bar`) to relative paths.
                if val.starts_with('/') && !val.starts_with("//") {
                    let stripped = val.trim_start_matches('/');
                    let (target_rel, suffix) = split_path_suffix(stripped);
                    let normalized = normalize_target_in_site(target_rel, &site_files);
                    if let Some(resolved_file) = normalized {
                        changed = true;
                        let rel_url = format!("{prefix_to_root}{resolved_file}{suffix}");
                        return format!(r#"{attr}="{rel_url}""#);
                    } else if !target_rel.is_empty() {
                        diagnostics.push(AuditDiagnostic {
                            severity: AuditSeverity::Warning,
                            code: "ORU_BROKEN_INTERNAL_REF".to_string(),
                            file: Some(rel_posix.clone()),
                            message: format!("Root-absolute reference '{val}' does not match any file in dist/"),
                            hint: Some("Verify Astro static output paths or place the asset in public/.".to_string()),
                        });
                    }
                }
                caps[0].to_string()
            });

            if changed {
                rewritten_html_files += 1;
                std::fs::write(&abs_path, rewritten.as_ref())?;
            }
        } else if rel_posix.ends_with(".css") {
            let css = std::fs::read_to_string(&abs_path)?;
            let depth = rel_posix.matches('/').count();
            let prefix_to_root = if depth == 0 {
                "./".to_string()
            } else {
                "../".repeat(depth)
            };
            let mut css_changed = false;
            let rewritten_css = css_url_re.replace_all(&css, |caps: &regex::Captures| {
                let raw_val = &caps[1];
                if let Some(origin) = extract_external_origin(raw_val) {
                    detected_external_origins.insert(origin);
                    return caps[0].to_string();
                }
                if raw_val.starts_with('/') && !raw_val.starts_with("//") {
                    let stripped = raw_val.trim_start_matches('/');
                    let (target_rel, suffix) = split_path_suffix(stripped);
                    if let Some(resolved_file) = normalize_target_in_site(target_rel, &site_files) {
                        css_changed = true;
                        return format!(r#"url("{prefix_to_root}{resolved_file}{suffix}")"#);
                    }
                }
                caps[0].to_string()
            });
            if css_changed {
                std::fs::write(&abs_path, rewritten_css.as_ref())?;
            }
        }
    }

    // 4. Reconcile external network permissions.
    let mut approved_origins: BTreeSet<String> = BTreeSet::new();
    if let Some(perms) = &overrides.permissions {
        for o in &perms.network {
            approved_origins.insert(o.clone());
        }
    }
    for o in extra_allowed_origins {
        approved_origins.insert(o.clone());
    }

    let mut unapproved_external_origins = Vec::new();
    for origin in &detected_external_origins {
        if !approved_origins.contains(origin) {
            unapproved_external_origins.push(origin.clone());
            diagnostics.push(AuditDiagnostic {
                severity: AuditSeverity::Warning,
                code: "ORU_UNDECLARED_NETWORK_ORIGIN".to_string(),
                file: None,
                message: format!("External asset/embed origin '{origin}' is referenced in HTML/CSS but not listed in permissions.network"),
                hint: Some("Bundle the asset locally for offline use, or pass --allow-origin / add it to oru.manifest.json permissions.network.".to_string()),
            });
        }
    }

    // 5. Synthesize final Manifest.
    let locales = overrides.locales.unwrap_or(discovered_locales);
    let default_locale = overrides
        .default_locale
        .or(inferred_default_locale)
        .or_else(|| locales.keys().next().cloned())
        .unwrap_or_else(|| "en".to_string());

    let entry = overrides
        .entry
        .or_else(|| locales.get(&default_locale).map(|l| l.entry.clone()))
        .or_else(|| {
            if site_files.contains("index.html") {
                Some("site/index.html".to_string())
            } else {
                site_files
                    .iter()
                    .find(|f| f.ends_with(".html"))
                    .map(|f| format!("site/{f}"))
            }
        })
        .ok_or_else(|| {
            MakerError::Audit("no HTML entry file found in compiled site".to_string())
        })?;

    let cover = overrides.cover.or_else(|| {
        for cand in ["cover.webp", "cover.png", "cover.jpg", "cover.svg"] {
            if project_root.join(cand).is_file() {
                return Some(cand.to_string());
            }
            if site_files.contains(cand) {
                return Some(format!("site/{cand}"));
            }
        }
        None
    });

    let search = if site_files.iter().any(|f| f.starts_with("pagefind/")) {
        Some(SearchConfig {
            engine: "pagefind".to_string(),
            path: "site/pagefind".to_string(),
        })
    } else if site_files.contains("search-index.json") {
        Some(SearchConfig {
            engine: "oru-json".to_string(),
            path: "site/search-index.json".to_string(),
        })
    } else {
        None
    };

    let folder_slug = project_root
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("book")
        .to_ascii_lowercase()
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '-' })
        .collect::<String>();

    let valid_network: Vec<String> = approved_origins
        .into_iter()
        .filter(|o| is_valid_https_origin(o))
        .collect();

    let manifest = Manifest {
        oru_version: ORU_FORMAT_VERSION.to_string(),
        id: overrides
            .id
            .unwrap_or_else(|| format!("org.oru.books.{folder_slug}")),
        title: overrides
            .title
            .or(inferred_title)
            .unwrap_or_else(|| folder_slug.clone()),
        subtitle: overrides.subtitle,
        description: overrides.description,
        authors: overrides.authors.unwrap_or_default(),
        license: overrides.license,
        edition: overrides.edition.unwrap_or_else(|| "0.1.0".to_string()),
        published_at: Some(Utc::now().format("%Y-%m-%dT%H:%M:%SZ").to_string()),
        default_locale,
        reading_mode: overrides.reading_mode.unwrap_or(ReadingMode::Continuous),
        entry,
        cover,
        locales,
        search,
        toc: overrides.toc.unwrap_or(discovered_toc),
        subscription: overrides.subscription,
        permissions: Permissions {
            network: valid_network,
        },
        generator: Some(GeneratorInfo {
            name: "oru-maker".to_string(),
            version: env!("CARGO_PKG_VERSION").to_string(),
        }),
    };

    manifest.validate()?;

    if rewritten_html_files > 0 {
        diagnostics.push(AuditDiagnostic {
            severity: AuditSeverity::Info,
            code: "ORU_PATHS_NORMALIZED".to_string(),
            file: None,
            message: format!("Normalized root-absolute internal paths in {rewritten_html_files} HTML file(s) for offline portability."),
            hint: None,
        });
    }

    Ok(AuditReport {
        manifest,
        file_count: site_files.len(),
        rewritten_html_files,
        detected_external_origins: detected_external_origins.into_iter().collect(),
        unapproved_external_origins,
        diagnostics,
    })
}

fn extract_external_origin(url: &str) -> Option<String> {
    let trimmed = url.trim();
    if let Some(rest) = trimmed.strip_prefix("https://") {
        let authority = rest.split('/').next()?;
        if !authority.is_empty() {
            return Some(format!("https://{authority}"));
        }
    } else if let Some(rest) = trimmed.strip_prefix("http://") {
        let authority = rest.split('/').next()?;
        if !authority.is_empty() {
            return Some(format!("http://{authority}"));
        }
    }
    None
}

fn split_path_suffix(path: &str) -> (&str, &str) {
    if let Some(idx) = path.find(['?', '#']) {
        (&path[..idx], &path[idx..])
    } else {
        (path, "")
    }
}

fn normalize_target_in_site(target_rel: &str, site_files: &BTreeSet<String>) -> Option<String> {
    if target_rel.is_empty() {
        return site_files
            .contains("index.html")
            .then(|| "index.html".to_string());
    }
    if site_files.contains(target_rel) {
        return Some(target_rel.to_string());
    }
    let trimmed = target_rel.trim_end_matches('/');
    let with_index = format!("{trimmed}/index.html");
    if site_files.contains(&with_index) {
        return Some(with_index);
    }
    None
}

pub fn copy_root_cover_if_needed(project_root: &Path, manifest: &Manifest) -> Option<PathBuf> {
    let cover = manifest.cover.as_deref()?;
    if cover.starts_with("site/") {
        return None;
    }
    let path = project_root.join(cover);
    path.is_file().then_some(path)
}
