use crate::{is_valid_https_origin, validate_archive_path, FormatError, Result};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

pub const ORU_FORMAT_VERSION: &str = "1.0";

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct Manifest {
    pub oru_version: String,
    pub id: String,
    pub title: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub subtitle: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub authors: Vec<Author>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub license: Option<String>,
    pub edition: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub published_at: Option<String>,
    pub default_locale: String,
    #[serde(default)]
    pub reading_mode: ReadingMode,
    pub entry: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cover: Option<String>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub locales: BTreeMap<String, LocaleEntry>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub search: Option<SearchConfig>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub toc: Vec<TocEntry>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub subscription: Option<SubscriptionHint>,
    #[serde(default)]
    pub permissions: Permissions,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub generator: Option<GeneratorInfo>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct Author {
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
}

#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum ReadingMode {
    #[default]
    Continuous,
    Paged,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct LocaleEntry {
    pub label: String,
    pub dir: String,
    pub entry: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct SearchConfig {
    pub engine: String,
    pub path: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct TocEntry {
    pub title: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub locale: Option<String>,
    pub path: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub children: Vec<TocEntry>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct SubscriptionHint {
    pub feed_url: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct Permissions {
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub network: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct GeneratorInfo {
    pub name: String,
    pub version: String,
}

impl Manifest {
    /// Validates required v1 schema fields, entry paths, locale directions, and network allowlists.
    pub fn validate(&self) -> Result<()> {
        if !self.oru_version.starts_with("1.") {
            return Err(FormatError::InvalidManifest(format!(
                "unsupported oru_version '{}'; expected 1.x",
                self.oru_version
            )));
        }
        if self.id.trim().is_empty() || self.id.len() > 256 {
            return Err(FormatError::InvalidManifest(
                "manifest.id must be a non-empty string (<= 256 chars)".to_string(),
            ));
        }
        if self.title.trim().is_empty() {
            return Err(FormatError::InvalidManifest(
                "manifest.title must not be empty".to_string(),
            ));
        }
        if self.edition.trim().is_empty() {
            return Err(FormatError::InvalidManifest(
                "manifest.edition must not be empty".to_string(),
            ));
        }
        if self.default_locale.trim().is_empty() {
            return Err(FormatError::InvalidManifest(
                "manifest.default_locale must not be empty".to_string(),
            ));
        }

        validate_archive_path(&self.entry)?;
        if !self.entry.starts_with("site/") {
            return Err(FormatError::InvalidManifest(format!(
                "manifest.entry '{}' must reside under site/",
                self.entry
            )));
        }

        if let Some(cover) = &self.cover {
            validate_archive_path(cover)?;
        }

        for (code, locale) in &self.locales {
            if code.trim().is_empty() || locale.label.trim().is_empty() {
                return Err(FormatError::InvalidManifest(format!(
                    "invalid locale entry '{code}'"
                )));
            }
            if !matches!(locale.dir.as_str(), "rtl" | "ltr" | "auto") {
                return Err(FormatError::InvalidManifest(format!(
                    "locale '{code}' has invalid dir '{}'; expected rtl|ltr|auto",
                    locale.dir
                )));
            }
            validate_archive_path(&locale.entry)?;
            if !locale.entry.starts_with("site/") {
                return Err(FormatError::InvalidManifest(format!(
                    "locale '{code}' entry '{}' must reside under site/",
                    locale.entry
                )));
            }
        }

        for entry in &self.toc {
            validate_toc_entry(entry)?;
        }

        for origin in &self.permissions.network {
            if !is_valid_https_origin(origin) {
                return Err(FormatError::InvalidManifest(format!(
                    "permissions.network entry '{origin}' must be a valid https:// origin (no path or wildcard)"
                )));
            }
        }

        Ok(())
    }
}

fn validate_toc_entry(entry: &TocEntry) -> Result<()> {
    if entry.title.trim().is_empty() {
        return Err(FormatError::InvalidManifest(
            "toc entry title must not be empty".to_string(),
        ));
    }
    validate_archive_path(&entry.path)?;
    for child in &entry.children {
        validate_toc_entry(child)?;
    }
    Ok(())
}
