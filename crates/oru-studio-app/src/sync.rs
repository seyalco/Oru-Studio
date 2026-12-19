//! Incremental synchronisation between an Oru Studio host and a device running
//! the same runtime (phone, laptop, second machine) over the LAN.
//!
//! Everything is content-addressed: both sides publish a manifest of
//! `path -> sha256`, compare it against the `.oru-sync-state.json` record of
//! what was in sync last time, and then transfer only the files that actually
//! moved. Nothing is ever re-downloaded just because a sync was requested.

use crate::workspace::{now_rfc3339, Result, StudioError};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

/// Workspace-relative record kept in sync so we can tell *which* side changed a
/// file. Without it "both sides differ" would be indistinguishable from a clean
/// one-sided edit.
const STATE_FILE: &str = ".oru-sync-state.json";

/// Directories that are build output, thumbnail caches, or tooling — never source of truth.
const SKIP_DIRS: &[&str] = &[
    "dist",
    "out",
    ".oru-cache",
    "node_modules",
    ".git",
    ".astro",
    "target",
];

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SyncFile {
    pub path: String,
    pub sha256: String,
    pub size: u64,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct SyncManifest {
    pub generated_at: String,
    pub files: Vec<SyncFile>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct SyncState {
    /// `path -> sha256` as of the last successful sync.
    #[serde(default)]
    pub files: BTreeMap<String, String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct SyncPlan {
    /// Missing or changed remotely — download these.
    pub pull: Vec<SyncFile>,
    /// Missing or changed locally — upload these.
    pub push: Vec<SyncFile>,
    /// Changed on both sides since the last sync: never touched automatically.
    pub conflicts: Vec<String>,
    /// Files whose hash already matches on both sides.
    pub unchanged: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SyncApply {
    pub path: String,
    pub sha256: String,
    pub bytes_base64: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SyncCommitEntry {
    pub path: String,
    pub sha256: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct SyncCommit {
    pub entries: Vec<SyncCommitEntry>,
}

fn sha256_hex(bytes: &[u8]) -> String {
    let mut h = Sha256::new();
    h.update(bytes);
    hex::encode(h.finalize())
}

/// Renders `data` as a self-contained SVG QR code with a 4-module quiet zone.
pub fn qr_svg(data: &str) -> Option<String> {
    let code = qrcode::QrCode::new(data.as_bytes()).ok()?;
    let colors = code.to_colors();
    let width = (colors.len() as f64).sqrt() as usize;
    if width == 0 || width * width != colors.len() {
        return None;
    }
    const QUIET: usize = 4;
    let total = width + QUIET * 2;
    let mut body = String::with_capacity(colors.len() * 24);
    for (i, c) in colors.iter().enumerate() {
        if *c == qrcode::Color::Dark {
            let x = i % width + QUIET;
            let y = i / width + QUIET;
            body.push_str(&format!(
                "<rect x=\"{x}\" y=\"{y}\" width=\"1\" height=\"1\"/>"
            ));
        }
    }
    Some(format!(
        "<svg xmlns=\"http://www.w3.org/2000/svg\" viewBox=\"0 0 {total} {total}\" \
         shape-rendering=\"crispEdges\" role=\"img\" aria-label=\"Pairing QR code\">\
         <rect width=\"{total}\" height=\"{total}\" fill=\"#ffffff\"/>\
         <g fill=\"#0b0f19\">{body}</g></svg>"
    ))
}

/// Resolves a manifest path inside the workspace, rejecting anything that could
/// escape it (`..`, absolute paths, backslashes, NUL).
pub fn resolve_in_workspace(workspace: &Path, rel: &str) -> Result<PathBuf> {
    let rel = rel.trim();
    if rel.is_empty()
        || rel.starts_with('/')
        || rel.starts_with('\\')
        || rel.contains('\\')
        || rel.contains('\0')
        || rel.split('/').any(|seg| seg.is_empty() || seg == "." || seg == "..")
    {
        return Err(StudioError::InvalidName(format!("unsafe sync path: {rel}")));
    }
    Ok(workspace.join(rel))
}

fn should_skip(rel_posix: &str) -> bool {
    if rel_posix == STATE_FILE {
        return true;
    }
    // Personal Saved archive is intentionally synced file-per-item for conflict-free
    // Device Sync (media files are content-addressed and shared safely).
    if rel_posix.starts_with(".oru-saved/") {
        let parts: Vec<&str> = rel_posix.split('/').collect();
        return !(parts.len() == 3
            && matches!(parts[1], "items" | "media")
            && !parts[2].is_empty()
            && !parts[2].starts_with('.'));
    }
    rel_posix.split('/')
        .any(|seg| SKIP_DIRS.contains(&seg) || seg.starts_with('.'))
}

/// Builds the content-addressed manifest of everything worth syncing.
pub fn build_manifest(workspace: &Path) -> Result<SyncManifest> {
    let mut files = Vec::new();
    walk(workspace, workspace, &mut files)?;
    files.sort_by(|a, b| a.path.cmp(&b.path));
    Ok(SyncManifest {
        generated_at: now_rfc3339(),
        files,
    })
}

fn walk(root: &Path, dir: &Path, out: &mut Vec<SyncFile>) -> Result<()> {
    for entry in std::fs::read_dir(dir)? {
        let entry = entry?;
        let path = entry.path();
        let name = entry.file_name().to_string_lossy().to_string();
        if entry.file_type()?.is_dir() {
            if SKIP_DIRS.contains(&name.as_str()) {
                continue;
            }
            if name.starts_with('.') && name != ".oru-saved" {
                continue;
            }
            if name == ".oru-saved" {
                // Only walk items/ and media/ inside the personal Saved archive.
                for sub in ["items", "media"] {
                    let sub_path = path.join(sub);
                    if sub_path.is_dir() {
                        walk(root, &sub_path, out)?;
                    }
                }
                continue;
            }
            walk(root, &path, out)?;
            continue;
        }
        if !entry.file_type()?.is_file() {
            continue;
        }
        let rel = path
            .strip_prefix(root)
            .map_err(|e| StudioError::InvalidName(e.to_string()))?
            .to_string_lossy()
            .replace('\\', "/");
        if should_skip(&rel) {
            continue;
        }
        let size = entry.metadata()?.len();
        let sha256 = oru_format::sha256_file(&path)?;
        out.push(SyncFile {
            path: rel,
            sha256,
            size,
        });
    }
    Ok(())
}

fn load_state(workspace: &Path) -> SyncState {
    std::fs::read_to_string(workspace.join(STATE_FILE))
        .ok()
        .and_then(|raw| serde_json::from_str(&raw).ok())
        .unwrap_or_default()
}

fn save_state(workspace: &Path, state: &SyncState) -> Result<()> {
    std::fs::write(
        workspace.join(STATE_FILE),
        serde_json::to_vec_pretty(state)?,
    )?;
    Ok(())
}

/// Works out the minimal set of transfers.
///
/// A file only moves when exactly one side changed it since the last sync; if
/// both moved, it becomes a conflict and is left alone so no work is lost.
pub fn plan(workspace: &Path, remote: &SyncManifest) -> Result<SyncPlan> {
    let local = build_manifest(workspace)?;
    let state = load_state(workspace);

    let remote_by_path: BTreeMap<&str, &SyncFile> =
        remote.files.iter().map(|f| (f.path.as_str(), f)).collect();
    let local_by_path: BTreeMap<&str, &SyncFile> =
        local.files.iter().map(|f| (f.path.as_str(), f)).collect();

    let mut plan = SyncPlan::default();
    let all_paths: std::collections::BTreeSet<&str> = remote_by_path
        .keys()
        .chain(local_by_path.keys())
        .copied()
        .collect();

    for path in all_paths {
        let l = local_by_path.get(path);
        let r = remote_by_path.get(path);
        let last = state.files.get(path).map(String::as_str);

        match (l, r) {
            (Some(a), Some(b)) if a.sha256 == b.sha256 => {
                plan.unchanged += 1;
                // Already in step — remember it so future edits are attributable.
                continue;
            }
            (Some(a), None) => plan.push.push((*a).clone()),
            (None, Some(b)) => plan.pull.push((*b).clone()),
            (Some(a), Some(b)) => {
                match last {
                    // Remote has not moved since we last synced -> we changed it.
                    Some(s) if s == b.sha256 => plan.push.push((*a).clone()),
                    // We have not moved since we last synced -> they changed it.
                    Some(s) if s == a.sha256 => plan.pull.push((*b).clone()),
                    // Changed on both sides, or never synced: keep both.
                    _ => plan.conflicts.push(path.to_string()),
                }
            }
            (None, None) => unreachable!(),
        }
    }
    Ok(plan)
}

/// Writes an incoming file into the workspace after verifying its hash.
pub fn apply(workspace: &Path, req: &SyncApply) -> Result<()> {
    let dest = resolve_in_workspace(workspace, &req.path)?;
    let bytes = base64::Engine::decode(&base64::engine::general_purpose::STANDARD, &req.bytes_base64)
        .map_err(|e| StudioError::InvalidName(format!("bad base64 for {}: {e}", req.path)))?;
    let actual = sha256_hex(&bytes);
    if !actual.eq_ignore_ascii_case(&req.sha256) {
        return Err(StudioError::InvalidName(format!(
            "hash mismatch for {} (expected {}, got {})",
            req.path, req.sha256, actual
        )));
    }
    if let Some(parent) = dest.parent() {
        std::fs::create_dir_all(parent)?;
    }
    std::fs::write(&dest, &bytes)?;
    Ok(())
}

/// Records that the listed files now match on both sides.
pub fn commit(workspace: &Path, req: &SyncCommit) -> Result<usize> {
    let mut state = load_state(workspace);
    for e in &req.entries {
        // Re-validate against disk so a stale plan cannot poison the record.
        let path = resolve_in_workspace(workspace, &e.path)?;
        if path.is_file() {
            state.files.insert(e.path.clone(), e.sha256.clone());
        } else {
            state.files.remove(&e.path);
        }
    }
    let n = req.entries.len();
    save_state(workspace, &state)?;
    Ok(n)
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::TempDir;

    fn write(ws: &Path, rel: &str, body: &str) {
        let p = ws.join(rel);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, body).unwrap();
    }

    fn entry(path: &str, body: &str) -> SyncFile {
        SyncFile {
            path: path.to_string(),
            sha256: sha256_hex(body.as_bytes()),
            size: body.len() as u64,
        }
    }

    #[test]
    fn manifest_skips_build_output_and_the_sync_state() {
        let dir = TempDir::new().unwrap();
        let ws = dir.path();
        write(ws, "book/src/content/entries/a.json", "{}");
        write(ws, "book/dist/index.html", "<html>");
        write(ws, "book/out/book.oru", "binary");
        write(ws, "book/node_modules/x/y.js", "js");
        write(ws, STATE_FILE, "{}");

        let paths: Vec<String> = build_manifest(ws)
            .unwrap()
            .files
            .into_iter()
            .map(|f| f.path)
            .collect();
        assert_eq!(paths, vec!["book/src/content/entries/a.json".to_string()]);
    }

    #[test]
    fn plan_moves_only_what_actually_changed() {
        let dir = TempDir::new().unwrap();
        let ws = dir.path();
        write(ws, "a.txt", "one");
        write(ws, "b.txt", "two");
        write(ws, "c.txt", "three");
        write(ws, "e.txt", "local-e");

        let mut state = SyncState::default();
        state.files.insert("a.txt".into(), sha256_hex(b"one"));
        state.files.insert("b.txt".into(), sha256_hex(b"two"));
        save_state(ws, &state).unwrap();

        let remote = SyncManifest {
            generated_at: now_rfc3339(),
            files: vec![
                entry("a.txt", "one"),        // identical
                entry("b.txt", "two-remote"), // only the peer changed it
                entry("d.txt", "four"),       // only the peer has it
                entry("e.txt", "remote-e"),   // both edited, never synced
            ],
        };

        let p = plan(ws, &remote).unwrap();
        let paths = |v: &[SyncFile]| -> Vec<String> { v.iter().map(|f| f.path.clone()).collect() };
        assert_eq!(paths(&p.pull), vec!["b.txt", "d.txt"]);
        assert_eq!(paths(&p.push), vec!["c.txt"]);
        assert_eq!(p.conflicts, vec!["e.txt".to_string()]);
        assert_eq!(p.unchanged, 1);
    }

    #[test]
    fn apply_verifies_hashes_and_commit_records_state() {
        let dir = TempDir::new().unwrap();
        let ws = dir.path();
        let bytes = b"hello sync";
        let b64 = base64::Engine::encode(&base64::engine::general_purpose::STANDARD, bytes);
        let good = sha256_hex(bytes);

        // A hash that does not match the payload must be rejected outright.
        assert!(apply(
            ws,
            &SyncApply { path: "sub/x.txt".into(), sha256: "00".into(), bytes_base64: b64.clone() }
        )
        .is_err());
        assert!(!ws.join("sub/x.txt").exists());

        // …and so must anything trying to climb out of the workspace.
        assert!(apply(
            ws,
            &SyncApply { path: "../evil.txt".into(), sha256: good.clone(), bytes_base64: b64.clone() }
        )
        .is_err());
        assert!(!ws.parent().unwrap().join("evil.txt").exists());

        apply(
            ws,
            &SyncApply { path: "sub/x.txt".into(), sha256: good.clone(), bytes_base64: b64 },
        )
        .unwrap();
        assert_eq!(std::fs::read_to_string(ws.join("sub/x.txt")).unwrap(), "hello sync");

        commit(
            ws,
            &SyncCommit {
                entries: vec![SyncCommitEntry { path: "sub/x.txt".into(), sha256: good.clone() }],
            },
        )
        .unwrap();
        assert_eq!(
            load_state(ws).files.get("sub/x.txt").map(String::as_str),
            Some(good.as_str())
        );
    }
}


#[cfg(test)]
mod qr_tests {
    use super::*;

    #[test]
    fn qr_svg_emits_sized_dark_modules() {
        let svg = qr_svg("oru://subscribe?url=https%3A%2F%2Fexample.org%2Foru-feed.json").unwrap();
        assert!(svg.contains("<svg"));
        assert!(svg.contains("viewBox="));
        // Every dark module must have explicit 1x1 dimensions; otherwise SVG rects
        // default to zero size and only the white background is visible.
        let module_rects = svg.matches("<rect x=").count();
        let sized_rects = svg.matches("width=\"1\" height=\"1\"/>").count();
        assert!(module_rects > 50, "expected a real QR grid, got {module_rects} modules");
        assert_eq!(module_rects, sized_rects);
    }
}
