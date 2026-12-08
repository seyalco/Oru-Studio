//! One-click `.oru` export + `oru-feed.json` subscription update + remote sync (`rclone` or
//! local synced folder such as Syncthing / Nextcloud / GitHub Pages).
//!
//! Raw book sources remain strictly private on the creator's desktop; ONLY the compiled `.oru`
//! archive and `oru-feed.json` are synced to the configured target.

use crate::renderer::render_instant_dist;
use crate::workspace::{
    bump_patch_edition, load_book, save_book_meta, Result, StudioError,
};
use oru_maker_core::{
    feed_update, pack_astro_project, pack_dist_directory, subscribe_deep_link, FeedUpdateOptions,
    PackOptions, PackResult,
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
    pub sync_transport: String,
    pub sync_status: String,
}

/// Builds `.oru`, optionally updates `oru-feed.json`, and syncs artifacts via `rclone` or a
/// local synced folder so all user devices running `Oru-Viewer` can 1-click "Update Subscription".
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
        let dist_dir = render_instant_dist(&book)?;
        pack_dist_directory(&book.path, &dist_dir, &pack_opts)?
    };

    let feed_url = book.meta.publish.feed_url();
    let download_url = book.meta.publish.oru_download_url(&book.meta.slug);
    let mut feed_path: Option<PathBuf> = None;

    if let Some(dl_url) = download_url {
        let fp = out_dir.join("oru-feed.json");
        feed_update(&FeedUpdateOptions {
            feed_path: fp.clone(),
            oru_path: output_oru.clone(),
            download_url: dl_url,
            changelog: req.changelog.clone(),
            force: true,
        })?;
        feed_path = Some(fp);
    }

    let subscribe_link = feed_url.as_deref().map(subscribe_deep_link);
    let transport = book.meta.publish.transport.clone();

    let sync_status = if !req.sync_remote || transport == "none" {
        "Local export only (no remote sync configured).".to_string()
    } else if transport == "local_folder" {
        let target = book.meta.publish.local_target_dir.trim();
        if target.is_empty() {
            return Err(StudioError::Publish(
                "local_target_dir is empty in Publish settings".into(),
            ));
        }
        let target_dir = PathBuf::from(target);
        std::fs::create_dir_all(&target_dir)?;
        std::fs::copy(
            &output_oru,
            target_dir.join(format!("{}.oru", book.meta.slug)),
        )?;
        if let Some(fp) = &feed_path {
            std::fs::copy(fp, target_dir.join("oru-feed.json"))?;
        }
        format!("Synced .oru + oru-feed.json to {}", target_dir.display())
    } else if transport == "rclone" {
        let remote = book.meta.publish.rclone_remote.trim();
        if remote.is_empty() {
            return Err(StudioError::Publish(
                "rclone_remote is empty in Publish settings (e.g. r2:my-bucket/books)".into(),
            ));
        }
        run_rclone_copy(&output_oru, remote)?;
        if let Some(fp) = &feed_path {
            run_rclone_copy(fp, remote)?;
        }
        format!("Uploaded .oru + oru-feed.json via rclone to {remote}")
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
        sync_transport: transport,
        sync_status,
    })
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
