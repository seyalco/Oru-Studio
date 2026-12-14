use crate::{validate_archive_path, FormatError, Manifest, Result};
use std::collections::BTreeMap;
use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use zip::CompressionMethod;
use zip::ZipArchive;

/// Default maximum uncompressed size permitted for a single `Deflate`-compressed entry (32 MiB).
pub const DEFAULT_MAX_DEFLATE_BYTES: u64 = 32 * 1024 * 1024;

/// Compression policy defined by `.oru` v1.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CompressionClass {
    /// Compressible markup, code, styles, SVG, JSON, WASM (`Deflate`).
    Deflate,
    /// Pre-compressed media and fonts (`STORE`, method = 0) for instant byte-range streaming.
    Store,
}

impl CompressionClass {
    pub fn for_path(path: &str) -> Self {
        let ext = Path::new(path)
            .extension()
            .and_then(|s| s.to_str())
            .map(|s| s.to_ascii_lowercase())
            .unwrap_or_default();

        match ext.as_str() {
            "woff2" | "woff" | "ttf" | "otf" | "webp" | "avif" | "png" | "jpg" | "jpeg" | "gif"
            | "mp4" | "webm" | "mkv" | "mp3" | "opus" | "ogg" | "m4a" | "pdf" | "zip" | "br"
            | "gz" => Self::Store,
            _ => Self::Deflate,
        }
    }

    pub fn zip_method(self) -> CompressionMethod {
        match self {
            Self::Deflate => CompressionMethod::Deflated,
            Self::Store => CompressionMethod::Stored,
        }
    }
}

/// Metadata indexed from the ZIP Central Directory without extracting any files to disk.
#[derive(Debug, Clone)]
pub struct EntryMeta {
    pub path: String,
    pub index: usize,
    pub data_offset: u64,
    pub compressed_size: u64,
    pub uncompressed_size: u64,
    pub is_stored: bool,
    pub mime_type: &'static str,
}

/// Complete entry payload returned for non-range requests.
#[derive(Debug, Clone)]
pub struct EntryPayload {
    pub bytes: Vec<u8>,
    pub mime_type: &'static str,
    pub total_size: u64,
    pub is_stored: bool,
}

/// Byte-range slice returned for `HTTP 206 Partial Content` streaming.
#[derive(Debug, Clone)]
pub struct RangeSlice {
    pub bytes: Vec<u8>,
    pub start: u64,
    pub end_inclusive: u64,
    pub total_size: u64,
    pub mime_type: &'static str,
}

/// Zero-extraction random-access reader for immutable `.oru` archives.
#[derive(Debug, Clone)]
pub struct OruArchive {
    file_path: PathBuf,
    manifest: Manifest,
    entries: BTreeMap<String, EntryMeta>,
    max_deflate_bytes: u64,
}

impl OruArchive {
    /// Opens an `.oru` archive, validates its paths and `manifest.json`, and builds an in-memory
    /// central-directory index without extracting any files to disk.
    pub fn open(path: impl AsRef<Path>) -> Result<Self> {
        Self::open_with_limit(path, DEFAULT_MAX_DEFLATE_BYTES)
    }

    pub fn open_with_limit(path: impl AsRef<Path>, max_deflate_bytes: u64) -> Result<Self> {
        let file_path = path.as_ref().to_path_buf();
        let file = File::open(&file_path)?;
        let mut zip = ZipArchive::new(file)?;

        let mut entries = BTreeMap::new();
        for i in 0..zip.len() {
            let entry = zip.by_index_raw(i)?;
            let name = entry.name().to_string();
            if name.ends_with('/') {
                continue;
            }
            validate_archive_path(&name)?;

            // Reject UNIX symbolic links (0120000 in upper 16 bits of external attributes)
            if let Some(mode) = entry.unix_mode() {
                if (mode & 0o170000) == 0o120000 {
                    return Err(FormatError::UnsafePath(format!("symlink rejected: {name}")));
                }
            }

            let is_stored = entry.compression() == CompressionMethod::Stored;
            let meta = EntryMeta {
                mime_type: mime_for_path(&name),
                path: name.clone(),
                index: i,
                data_offset: entry.data_start(),
                compressed_size: entry.compressed_size(),
                uncompressed_size: entry.size(),
                is_stored,
            };
            entries.insert(name, meta);
        }

        let manifest_meta = entries
            .get("manifest.json")
            .ok_or_else(|| FormatError::MissingEntry("manifest.json".to_string()))?
            .clone();

        let manifest_bytes = read_entry_bytes(&file_path, &manifest_meta, max_deflate_bytes)?;
        let manifest: Manifest = serde_json::from_slice(&manifest_bytes)?;
        manifest.validate()?;

        if !entries.contains_key(&manifest.entry) {
            return Err(FormatError::MissingEntry(manifest.entry.clone()));
        }
        for locale in manifest.locales.values() {
            if !entries.contains_key(&locale.entry) {
                return Err(FormatError::MissingEntry(locale.entry.clone()));
            }
        }
        if let Some(cover) = &manifest.cover {
            if !entries.contains_key(cover) {
                return Err(FormatError::MissingEntry(cover.clone()));
            }
        }

        Ok(Self {
            file_path,
            manifest,
            entries,
            max_deflate_bytes,
        })
    }

    pub fn file_path(&self) -> &Path {
        &self.file_path
    }

    pub fn manifest(&self) -> &Manifest {
        &self.manifest
    }

    pub fn entries(&self) -> &BTreeMap<String, EntryMeta> {
        &self.entries
    }

    /// Resolves a normalized archive path, falling back to `<path>/index.html` for directory routes.
    pub fn lookup(&self, archive_path: &str) -> Option<&EntryMeta> {
        if let Some(meta) = self.entries.get(archive_path) {
            return Some(meta);
        }
        let with_index = format!("{}/index.html", archive_path.trim_end_matches('/'));
        self.entries.get(&with_index)
    }

    /// Reads a complete entry into memory, enforcing decompression limits on `Deflate` entries.
    pub fn read_entry(&self, archive_path: &str) -> Result<EntryPayload> {
        let meta = self
            .lookup(archive_path)
            .ok_or_else(|| FormatError::MissingEntry(archive_path.to_string()))?;

        let bytes = read_entry_bytes(&self.file_path, meta, self.max_deflate_bytes)?;
        Ok(EntryPayload {
            total_size: meta.uncompressed_size,
            mime_type: meta.mime_type,
            is_stored: meta.is_stored,
            bytes,
        })
    }

    /// Reads an exact byte slice `[start, end_inclusive]` for `HTTP 206 Partial Content`.
    ///
    /// For `STORE` entries (media/fonts), seeks directly to `data_offset + start` on disk without
    /// reading surrounding bytes or decompressing anything. For `Deflate` entries, falls back to
    /// bounded decompression and slicing.
    pub fn read_range(
        &self,
        archive_path: &str,
        start: u64,
        end_inclusive: Option<u64>,
    ) -> Result<RangeSlice> {
        let meta = self
            .lookup(archive_path)
            .ok_or_else(|| FormatError::MissingEntry(archive_path.to_string()))?;

        if meta.uncompressed_size == 0 || start >= meta.uncompressed_size {
            return Err(FormatError::InvalidRange);
        }

        let end = end_inclusive
            .unwrap_or(meta.uncompressed_size - 1)
            .min(meta.uncompressed_size - 1);
        if end < start {
            return Err(FormatError::InvalidRange);
        }

        let len = (end - start + 1) as usize;
        if meta.is_stored {
            let mut file = File::open(&self.file_path)?;
            file.seek(SeekFrom::Start(meta.data_offset + start))?;
            let mut buf = vec![0u8; len];
            file.read_exact(&mut buf)?;
            Ok(RangeSlice {
                bytes: buf,
                start,
                end_inclusive: end,
                total_size: meta.uncompressed_size,
                mime_type: meta.mime_type,
            })
        } else {
            let full = read_entry_bytes(&self.file_path, meta, self.max_deflate_bytes)?;
            let slice = full[start as usize..=end as usize].to_vec();
            Ok(RangeSlice {
                bytes: slice,
                start,
                end_inclusive: end,
                total_size: meta.uncompressed_size,
                mime_type: meta.mime_type,
            })
        }
    }
}

fn read_entry_bytes(file_path: &Path, meta: &EntryMeta, max_deflate_bytes: u64) -> Result<Vec<u8>> {
    if meta.is_stored {
        let mut file = File::open(file_path)?;
        file.seek(SeekFrom::Start(meta.data_offset))?;
        let mut buf = vec![0u8; meta.uncompressed_size as usize];
        file.read_exact(&mut buf)?;
        return Ok(buf);
    }

    if meta.uncompressed_size > max_deflate_bytes {
        return Err(FormatError::DecompressionLimitExceeded {
            path: meta.path.clone(),
            limit: max_deflate_bytes,
        });
    }

    let file = File::open(file_path)?;
    let mut zip = ZipArchive::new(file)?;
    let entry = zip.by_index(meta.index)?;
    let mut limited = entry.take(max_deflate_bytes + 1);
    let mut buf = Vec::with_capacity(meta.uncompressed_size.min(max_deflate_bytes) as usize);
    limited.read_to_end(&mut buf)?;
    if (buf.len() as u64) > max_deflate_bytes {
        return Err(FormatError::DecompressionLimitExceeded {
            path: meta.path.clone(),
            limit: max_deflate_bytes,
        });
    }
    Ok(buf)
}

/// Parses an HTTP `Range: bytes=start-end` header into `(start, Option<end_inclusive>)`.
pub fn parse_http_range_header(header: &str, total_size: u64) -> Result<(u64, u64)> {
    let spec = header
        .trim()
        .strip_prefix("bytes=")
        .ok_or(FormatError::InvalidRange)?;
    let first_range = spec.split(',').next().ok_or(FormatError::InvalidRange)?.trim();
    let (start_str, end_str) = first_range
        .split_once('-')
        .ok_or(FormatError::InvalidRange)?;

    if total_size == 0 {
        return Err(FormatError::InvalidRange);
    }

    if start_str.is_empty() {
        // Suffix range: bytes=-500
        let suffix: u64 = end_str.parse().map_err(|_| FormatError::InvalidRange)?;
        if suffix == 0 {
            return Err(FormatError::InvalidRange);
        }
        let start = total_size.saturating_sub(suffix);
        return Ok((start, total_size - 1));
    }

    let start: u64 = start_str.parse().map_err(|_| FormatError::InvalidRange)?;
    if start >= total_size {
        return Err(FormatError::InvalidRange);
    }
    let end = if end_str.is_empty() {
        total_size - 1
    } else {
        let parsed: u64 = end_str.parse().map_err(|_| FormatError::InvalidRange)?;
        parsed.min(total_size - 1)
    };

    if end < start {
        return Err(FormatError::InvalidRange);
    }
    Ok((start, end))
}

pub fn mime_for_path(path: &str) -> &'static str {
    let ext = Path::new(path)
        .extension()
        .and_then(|s| s.to_str())
        .map(|s| s.to_ascii_lowercase())
        .unwrap_or_default();

    match ext.as_str() {
        "html" | "htm" => "text/html; charset=utf-8",
        "css" => "text/css; charset=utf-8",
        "js" | "mjs" => "application/javascript; charset=utf-8",
        "json" => "application/json; charset=utf-8",
        "svg" => "image/svg+xml",
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "webp" => "image/webp",
        "avif" => "image/avif",
        "gif" => "image/gif",
        "ico" => "image/x-icon",
        "woff2" => "font/woff2",
        "woff" => "font/woff",
        "ttf" => "font/ttf",
        "otf" => "font/otf",
        "mp4" => "video/mp4",
        "mov" => "video/quicktime",
        "mkv" => "video/x-matroska",
        "webm" => "video/webm",
        "mp3" => "audio/mpeg",
        "opus" => "audio/opus",
        "ogg" | "oga" => "audio/ogg",
        "wav" => "audio/wav",
        "aac" => "audio/aac",
        "flac" => "audio/flac",
        "m4a" => "audio/mp4",
        "vtt" => "text/vtt; charset=utf-8",
        "wasm" => "application/wasm",
        "txt" => "text/plain; charset=utf-8",
        "xml" => "application/xml; charset=utf-8",
        "pdf" => "application/pdf",
        _ => "application/octet-stream",
    }
}

/// Sniffs common audio/video/image MIME types from leading magic bytes when a
/// filename lacks an extension (e.g. imported Telegram attachments).
pub fn sniff_media_mime(prefix: &[u8]) -> Option<&'static str> {
    if prefix.len() >= 4 && &prefix[..4] == b"OggS" {
        return Some("audio/ogg");
    }
    if prefix.len() >= 12 && &prefix[..4] == b"RIFF" && &prefix[8..12] == b"WAVE" {
        return Some("audio/wav");
    }
    if prefix.len() >= 12 && &prefix[..4] == b"RIFF" && &prefix[8..12] == b"WEBP" {
        return Some("image/webp");
    }
    if prefix.len() >= 4 && &prefix[..4] == b"fLaC" {
        return Some("audio/flac");
    }
    if (prefix.len() >= 3 && &prefix[..3] == b"ID3")
        || (prefix.len() >= 2 && prefix[0] == 0xFF && (prefix[1] & 0xE0) == 0xE0)
    {
        return Some("audio/mpeg");
    }
    if prefix.len() >= 8 && &prefix[4..8] == b"ftyp" {
        return Some("video/mp4");
    }
    if prefix.len() >= 4 && prefix[..4] == [0x1A, 0x45, 0xDF, 0xA3] {
        return Some("video/webm");
    }
    if prefix.len() >= 8 && prefix[..8] == [0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A] {
        return Some("image/png");
    }
    if prefix.len() >= 3 && prefix[..3] == [0xFF, 0xD8, 0xFF] {
        return Some("image/jpeg");
    }
    if prefix.len() >= 6 && (&prefix[..6] == b"GIF87a" || &prefix[..6] == b"GIF89a") {
        return Some("image/gif");
    }
    if prefix.len() >= 4 && &prefix[..4] == b"%PDF" {
        return Some("application/pdf");
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Permissions, ReadingMode};
    use std::io::Write;
    use tempfile::NamedTempFile;
    use zip::write::SimpleFileOptions;
    use zip::ZipWriter;

    #[test]
    fn opens_and_streams_stored_byte_ranges_without_extraction() {
        let tmp = NamedTempFile::new().unwrap();
        {
            let mut zw = ZipWriter::new(tmp.reopen().unwrap());
            let manifest = Manifest {
                oru_version: "1.0".into(),
                id: "net.oru.range-test".into(),
                title: "Range Test".into(),
                subtitle: None,
                description: None,
                authors: vec![],
                license: None,
                edition: "1.0.0".into(),
                published_at: None,
                default_locale: "en".into(),
                reading_mode: ReadingMode::Continuous,
                entry: "site/index.html".into(),
                cover: None,
                locales: BTreeMap::new(),
                search: None,
                toc: vec![],
                subscription: None,
                permissions: Permissions::default(),
                generator: None,
            };
            let deflate = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);
            let store = SimpleFileOptions::default().compression_method(CompressionMethod::Stored);

            zw.start_file("manifest.json", deflate).unwrap();
            zw.write_all(&serde_json::to_vec(&manifest).unwrap()).unwrap();

            zw.start_file("site/index.html", deflate).unwrap();
            zw.write_all(b"<html><body>Hello Oru</body></html>").unwrap();

            zw.start_file("site/media/sample.mp4", store).unwrap();
            zw.write_all(b"0123456789ABCDEFGHIJKLMNOPQRSTUVWXYZ").unwrap();
            zw.finish().unwrap();
        }

        let archive = OruArchive::open(tmp.path()).unwrap();
        assert_eq!(archive.manifest().id, "net.oru.range-test");
        assert!(archive.entries().get("site/media/sample.mp4").unwrap().is_stored);
        assert!(!archive.entries().get("site/index.html").unwrap().is_stored);

        let range = archive.read_range("site/media/sample.mp4", 10, Some(15)).unwrap();
        assert_eq!(range.bytes, b"ABCDEF");
        assert_eq!(range.total_size, 36);
        assert_eq!(range.mime_type, "video/mp4");
    }

    #[test]
    fn rejects_zip_slip_paths() {
        let tmp = NamedTempFile::new().unwrap();
        {
            let mut zw = ZipWriter::new(tmp.reopen().unwrap());
            let opts = SimpleFileOptions::default().compression_method(CompressionMethod::Stored);
            zw.start_file("../evil.txt", opts).unwrap();
            zw.write_all(b"boom").unwrap();
            zw.finish().unwrap();
        }
        let err = OruArchive::open(tmp.path()).unwrap_err();
        assert!(matches!(err, FormatError::UnsafePath(_)));
    }
}
