//! Content-Addressed Static Sync Tree Exporter (`oru-sync.json` + `objects/<ab>/<sha256>`).
//!
//! Enables zero-backend incremental uploads (rclone, Dropbox, Google Drive, Syncthing, R2, S3,
//! GitHub Pages) and incremental, policy-filtered downloads in Oru Viewer.

use crate::Result;
use chrono::Utc;
use oru_format::{
    classify_sync_category, mime_for_path, sha256_hex, CompressionClass, OruArchive, SyncFileEntry,
    SyncManifest, ORU_SYNC_VERSION,
};
use serde::{Deserialize, Serialize};
use std::io::Read;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SyncExportReport {
    pub sync_manifest_path: PathBuf,
    pub sync_manifest_sha256: String,
    pub objects_dir: PathBuf,
    pub total_files: usize,
    pub new_objects: usize,
    pub reused_objects: usize,
    pub new_bytes: u64,
    pub total_bytes: u64,
}

/// Exports every entry inside `oru_path` into a deterministic content-addressed static tree under
/// `sync_root_dir`:
/// - `sync_root_dir/objects/<sha256[0..2]>/<sha256>` (immutable blobs; existing blobs are NEVER rewritten)
/// - `sync_root_dir/oru-sync.json` (file-level manifest with SHA-256, size, MIME, category, and STORE flag)
pub fn export_sync_tree(oru_path: &Path, sync_root_dir: &Path) -> Result<SyncExportReport> {
    let archive = OruArchive::open(oru_path)?;
    let manifest = archive.manifest().clone();

    let objects_dir = sync_root_dir.join("objects");
    std::fs::create_dir_all(&objects_dir)?;

    let file = std::fs::File::open(oru_path)?;
    let mut zip = zip::ZipArchive::new(file)?;

    let mut entries: Vec<SyncFileEntry> = Vec::with_capacity(zip.len());
    let mut new_objects = 0usize;
    let mut reused_objects = 0usize;
    let mut new_bytes = 0u64;
    let mut total_bytes = 0u64;

    for idx in 0..zip.len() {
        let mut entry = zip.by_index(idx)?;
        if entry.is_dir() {
            continue;
        }
        let path = entry.name().to_string();
        let mut bytes = Vec::with_capacity(entry.size() as usize);
        entry.read_to_end(&mut bytes)?;

        let size = bytes.len() as u64;
        let sha = sha256_hex(&bytes);
        let mime = mime_for_path(&path).to_string();
        let category = classify_sync_category(&path, &mime);
        let store = matches!(CompressionClass::for_path(&path), CompressionClass::Store);

        let shard_dir = objects_dir.join(&sha[..2]);
        let obj_path = shard_dir.join(&sha);
        if obj_path.is_file() && std::fs::metadata(&obj_path).map(|m| m.len()).unwrap_or(0) == size
        {
            reused_objects += 1;
        } else {
            std::fs::create_dir_all(&shard_dir)?;
            let tmp_path = shard_dir.join(format!("{sha}.tmp"));
            std::fs::write(&tmp_path, &bytes)?;
            std::fs::rename(&tmp_path, &obj_path)?;
            new_objects += 1;
            new_bytes += size;
        }

        total_bytes += size;
        entries.push(SyncFileEntry {
            path,
            sha256: sha,
            size,
            mime,
            category,
            store,
        });
    }

    entries.sort_by(|a, b| a.path.cmp(&b.path));

    let sync_manifest = SyncManifest {
        oru_sync_version: ORU_SYNC_VERSION.to_string(),
        book_id: manifest.id,
        edition: manifest.edition,
        published_at: manifest
            .published_at
            .unwrap_or_else(|| Utc::now().format("%Y-%m-%dT%H:%M:%SZ").to_string()),
        objects_base: "objects/".to_string(),
        total_bytes,
        files: entries,
    };
    sync_manifest.validate()?;

    let manifest_bytes = serde_json::to_vec_pretty(&sync_manifest)?;
    let sync_manifest_sha256 = sha256_hex(&manifest_bytes);
    let sync_manifest_path = sync_root_dir.join("oru-sync.json");
    let tmp = sync_root_dir.join("oru-sync.json.tmp");
    std::fs::write(&tmp, &manifest_bytes)?;
    std::fs::rename(&tmp, &sync_manifest_path)?;

    Ok(SyncExportReport {
        sync_manifest_path,
        sync_manifest_sha256,
        objects_dir,
        total_files: sync_manifest.files.len(),
        new_objects,
        reused_objects,
        new_bytes,
        total_bytes,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{pack_dist_directory, PackOptions};
    use tempfile::TempDir;

    #[test]
    fn export_sync_tree_reuses_unchanged_objects_across_editions() {
        let dir = TempDir::new().unwrap();
        let dist = dir.path().join("dist");
        std::fs::create_dir_all(dist.join("media")).unwrap();
        std::fs::write(
            dist.join("index.html"),
            r#"<!doctype html><html lang="en"><head><title>Delta Book</title></head><body>V1</body></html>"#,
        )
        .unwrap();
        std::fs::write(dist.join("media/large.webp"), vec![42u8; 8192]).unwrap();

        let oru_v1 = dir.path().join("book-v1.oru");
        pack_dist_directory(
            dir.path(),
            &dist,
            &PackOptions {
                project_dir: dir.path().to_path_buf(),
                output_oru: oru_v1.clone(),
                skip_build: true,
                single_html_out: None,
                allow_origins: vec![],
                deterministic_timestamp: Some("2026-12-08T00:00:00Z".into()),
            },
        )
        .unwrap();

        let sync_dir = dir.path().join("sync");
        let rep1 = export_sync_tree(&oru_v1, &sync_dir).unwrap();
        assert_eq!(rep1.reused_objects, 0);
        assert!(rep1.new_objects >= 3);

        // Edit only index.html; large.webp stays identical!
        std::fs::write(
            dist.join("index.html"),
            r#"<!doctype html><html lang="en"><head><title>Delta Book</title></head><body>V2 updated text</body></html>"#,
        )
        .unwrap();
        let oru_v2 = dir.path().join("book-v2.oru");
        pack_dist_directory(
            dir.path(),
            &dist,
            &PackOptions {
                project_dir: dir.path().to_path_buf(),
                output_oru: oru_v2.clone(),
                skip_build: true,
                single_html_out: None,
                allow_origins: vec![],
                deterministic_timestamp: Some("2026-12-08T00:05:00Z".into()),
            },
        )
        .unwrap();

        let rep2 = export_sync_tree(&oru_v2, &sync_dir).unwrap();
        assert!(rep2.reused_objects >= 1, "unchanged media blob must be reused");
        assert!(rep2.new_bytes < rep2.total_bytes, "only changed bytes should be newly written");
    }
}
