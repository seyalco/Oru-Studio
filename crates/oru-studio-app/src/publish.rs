//! One-click `.oru` export + Content-Addressed Delta Sync (`oru-sync.json` + `objects/`),
//! `oru-feed.json` subscription update, and host-agnostic remote sync (`rclone` to Dropbox,
//! Google Drive, Cloudflare R2, S3, Nextcloud/WebDAV, SFTP, or local synced folders such as
//! Dropbox Desktop, Google Drive Desktop, Syncthing, Nextcloud, and GitHub Pages).
//!
//! Raw book sources remain strictly private on the creator's desktop; ONLY compiled outputs
//! (`objects/` immutable delta blobs, `oru-sync.json`, `oru-feed.json`, and optional `<slug>.oru`)
//! are synced to the configured target.

use crate::renderer::render_instant_dist;
use crate::workspace::{bump_patch_edition, load_book, save_book_meta, Result, StudioError};
use oru_maker_core::{
    export_sync_tree, feed_update, pack_astro_project, pack_dist_directory, subscribe_deep_link,
    FeedUpdateOptions, PackOptions, PackResult, SyncExportReport,
};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::process::Command;

#[derive(Debug, Clone, Deserialize)]
pub struct PublishRequest {
    /// `"instant"` (zero-Node built-in renderer) or `"astro"` (full `astro build`).
    #[serde(default = "default_mode")]
    pub mode: String,
    #[serde(default)]
    pub single_html: bool,
    /// If true, run configured transport (`rclone` / `local_folder`) after packaging.
    #[serde(default = "default_true")]
    pub sync_remote: bool,
    pub changelog: Option<String>,
    /// Publish notes that are still waiting for their scheduled moment instead
    /// of embargoing them from the compiled `.oru`.
    #[serde(default)]
    pub include_upcoming: bool,
}

fn default_mode() -> String {
    "instant".to_string()
}

fn default_true() -> bool {
    true
}

#[derive(Debug, Clone, Serialize)]
pub struct PublishOutcome {
    pub pack: PackResult,
    pub edition: String,
    pub feed_path: Option<PathBuf>,
    pub feed_url: Option<String>,
    pub subscribe_link: Option<String>,
    pub delta_sync: Option<SyncExportReport>,
    pub sync_transport: String,
    pub sync_status: String,
}

/// Builds `.oru`, optionally exports content-addressed delta sync objects (`oru-sync.json` +
/// `objects/`), updates `oru-feed.json`, and incrementally syncs ONLY changed blobs via `rclone`
/// or a local synced folder.
pub fn export_and_publish(
    workspace_dir: &Path,
    slug: &str,
    req: &PublishRequest,
) -> Result<PublishOutcome> {
    let mut book = load_book(workspace_dir, slug)?;

    // Optional semantic edition bump on publish (keeps subscription feeds monotonically versioned).
    if req.sync_remote && book.meta.publish.auto_bump_edition {
        book.meta.edition = bump_patch_edition(&book.meta.edition);
        save_book_meta(workspace_dir, &book.meta)?;
        book = load_book(workspace_dir, slug)?;
    }

    let out_dir = book.path.join("out");
    std::fs::create_dir_all(&out_dir)?;
    let output_oru = out_dir.join(format!("{}.oru", book.meta.slug));
    let single_html_out = req
        .single_html
        .then(|| out_dir.join(format!("{}.html", book.meta.slug)));

    let pack_opts = PackOptions {
        project_dir: book.path.clone(),
        output_oru: output_oru.clone(),
        skip_build: req.mode != "astro",
        single_html_out,
        allow_origins: book.meta.allowed_origins.clone(),
        deterministic_timestamp: None,
    };

    let pack = if req.mode == "astro" {
        pack_astro_project(&pack_opts)?
    } else {
        let dist_dir = render_instant_dist(&book, req.include_upcoming)?;
        pack_dist_directory(&book.path, &dist_dir, &pack_opts)?
    };

    // Content-addressed delta sync tree (`out/oru-sync.json` + `out/objects/<ab>/<sha256>`).
    let delta_sync = if book.meta.publish.delta_sync {
        Some(export_sync_tree(&output_oru, &out_dir)?)
    } else {
        None
    };

    let feed_url = book.meta.publish.feed_url();
    let download_url = book.meta.publish.oru_download_url(&book.meta.slug);
    let sync_manifest_url = delta_sync
        .as_ref()
        .and_then(|_| book.meta.publish.sync_manifest_url());
    let sync_manifest_sha256 = delta_sync.as_ref().map(|d| d.sync_manifest_sha256.clone());
    let mut feed_path: Option<PathBuf> = None;

    if let Some(dl_url) = download_url {
        let fp = out_dir.join("oru-feed.json");
        feed_update(&FeedUpdateOptions {
            feed_path: fp.clone(),
            oru_path: output_oru.clone(),
            download_url: dl_url,
            changelog: req.changelog.clone(),
            force: true,
            sync_manifest_url,
            sync_manifest_sha256,
        })?;
        feed_path = Some(fp);
    }

    let subscribe_link = feed_url.as_deref().map(subscribe_deep_link);
    let transport = book.meta.publish.transport.clone();
    let upload_full_oru = book.meta.publish.upload_full_oru || delta_sync.is_none();

    let sync_status = if !req.sync_remote || transport == "none" {
        if let Some(ref d) = delta_sync {
            format!(
                "Local export only — delta sync ready ({} new / {} reused objects, {} new bytes).",
                d.new_objects, d.reused_objects, d.new_bytes
            )
        } else {
            "Local export only (no remote sync configured).".to_string()
        }
    } else if transport == "local_folder" {
        let target = book.meta.publish.local_target_dir.trim();
        if target.is_empty() {
            return Err(StudioError::Publish(
                "local_target_dir is empty in Publish settings".into(),
            ));
        }
        let target_dir = PathBuf::from(target);
        std::fs::create_dir_all(&target_dir)?;

        let mut copied_objects = 0usize;
        if let Some(ref d) = delta_sync {
            copied_objects = copy_objects_incrementally(&d.objects_dir, &target_dir.join("objects"))?;
            std::fs::copy(&d.sync_manifest_path, target_dir.join("oru-sync.json"))?;
        }
        if upload_full_oru {
            std::fs::copy(
                &output_oru,
                target_dir.join(format!("{}.oru", book.meta.slug)),
            )?;
        }
        if let Some(fp) = &feed_path {
            std::fs::copy(fp, target_dir.join("oru-feed.json"))?;
        }
        format!(
            "Incrementally synced to {} (delta objects copied: {}, full .oru uploaded: {}).",
            target_dir.display(),
            copied_objects,
            upload_full_oru
        )
    } else if transport == "rclone" {
        let remote = book.meta.publish.rclone_remote.trim().trim_end_matches('/');
        if remote.is_empty() {
            return Err(StudioError::Publish(
                "rclone_remote is empty in Publish settings (e.g. dropbox:OruBooks/notebook, gdrive:OruBooks/notebook, r2:bucket/notebook)".into(),
            ));
        }
        if let Some(ref d) = delta_sync {
            // Immutable content-addressed blobs: `--ignore-existing` ensures ONLY brand-new files upload!
            run_rclone_copy_dir_ignore_existing(&d.objects_dir, &format!("{remote}/objects"))?;
            run_rclone_copy(&d.sync_manifest_path, remote)?;
        }
        if upload_full_oru {
            run_rclone_copy(&output_oru, remote)?;
        }
        if let Some(fp) = &feed_path {
            run_rclone_copy(fp, remote)?;
        }
        format!(
            "Delta-synced via rclone to {remote} (delta objects: {}, full .oru: {}).",
            delta_sync.is_some(),
            upload_full_oru
        )
    } else {
        return Err(StudioError::Publish(format!(
            "unsupported publish transport '{transport}'"
        )));
    };

    Ok(PublishOutcome {
        pack,
        edition: book.meta.edition,
        feed_path,
        feed_url,
        subscribe_link,
        delta_sync,
        sync_transport: transport,
        sync_status,
    })
}

/// Copies only missing content-addressed blobs from `src_objects` into `dst_objects`, never
/// touching existing immutable files (keeps Dropbox/Google Drive/Syncthing delta sync silent).
fn copy_objects_incrementally(src_objects: &Path, dst_objects: &Path) -> Result<usize> {
    if !src_objects.is_dir() {
        return Ok(0);
    }
    std::fs::create_dir_all(dst_objects)?;
    let mut copied = 0usize;
    for shard in std::fs::read_dir(src_objects)? {
        let shard = shard?;
        if !shard.file_type()?.is_dir() {
            continue;
        }
        let dst_shard = dst_objects.join(shard.file_name());
        std::fs::create_dir_all(&dst_shard)?;
        for obj in std::fs::read_dir(shard.path())? {
            let obj = obj?;
            if !obj.file_type()?.is_file() {
                continue;
            }
            let target = dst_shard.join(obj.file_name());
            let src_len = obj.metadata()?.len();
            if target.is_file() && std::fs::metadata(&target).map(|m| m.len()).unwrap_or(0) == src_len {
                continue;
            }
            std::fs::copy(obj.path(), &target)?;
            copied += 1;
        }
    }
    Ok(copied)
}

fn run_rclone_copy(local_file: &Path, remote_dest: &str) -> Result<()> {
    let out = Command::new("rclone")
        .args(["copy", &local_file.to_string_lossy(), remote_dest])
        .output()
        .map_err(|e| {
            StudioError::Publish(format!(
                "failed to execute rclone (is rclone installed on PATH?): {e}"
            ))
        })?;
    if !out.status.success() {
        return Err(StudioError::Publish(format!(
            "rclone copy failed ({}): {}",
            out.status,
            String::from_utf8_lossy(&out.stderr).trim()
        )));
    }
    Ok(())
}

fn run_rclone_copy_dir_ignore_existing(local_dir: &Path, remote_dest: &str) -> Result<()> {
    let out = Command::new("rclone")
        .args([
            "copy",
            "--ignore-existing",
            &local_dir.to_string_lossy(),
            remote_dest,
        ])
        .output()
        .map_err(|e| {
            StudioError::Publish(format!(
                "failed to execute rclone (is rclone installed on PATH?): {e}"
            ))
        })?;
    if !out.status.success() {
        return Err(StudioError::Publish(format!(
            "rclone delta objects copy failed ({}): {}",
            out.status,
            String::from_utf8_lossy(&out.stderr).trim()
        )));
    }
    Ok(())
}
