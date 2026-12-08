use crate::{MakerError, Result};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::process::Command;

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum PackageManager {
    Pnpm,
    Npm,
    Yarn,
    Bun,
}

impl PackageManager {
    pub fn executable(self) -> &'static str {
        match self {
            Self::Pnpm => "pnpm",
            Self::Npm => "npm",
            Self::Yarn => "yarn",
            Self::Bun => "bun",
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AstroProjectInfo {
    pub root: PathBuf,
    pub name: String,
    pub package_manager: Option<PackageManager>,
    pub has_astro_config: bool,
    pub has_manifest_override: bool,
    pub dist_dir: PathBuf,
    pub dist_exists: bool,
    pub ssr_warning: Option<String>,
}

/// Inspects a project directory to determine whether it is an Astro project or a pre-built static
/// `dist/` directory ready for packaging.
pub fn inspect_astro_project(project_dir: impl AsRef<Path>) -> Result<AstroProjectInfo> {
    let root = project_dir.as_ref().canonicalize()?;
    if !root.is_dir() {
        return Err(MakerError::Astro(format!(
            "'{}' is not a directory",
            root.display()
        )));
    }

    let pkg_json_path = root.join("package.json");
    let mut name = root
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("oru-book")
        .to_string();

    let package_manager = if root.join("pnpm-lock.yaml").exists() {
        Some(PackageManager::Pnpm)
    } else if root.join("bun.lock").exists() || root.join("bun.lockb").exists() {
        Some(PackageManager::Bun)
    } else if root.join("yarn.lock").exists() {
        Some(PackageManager::Yarn)
    } else if pkg_json_path.exists() {
        Some(PackageManager::Npm)
    } else {
        None
    };

    if pkg_json_path.exists() {
        let raw = std::fs::read_to_string(&pkg_json_path)?;
        if let Ok(val) = serde_json::from_str::<serde_json::Value>(&raw) {
            if let Some(pkg_name) = val.get("name").and_then(|v| v.as_str()) {
                if !pkg_name.trim().is_empty() {
                    name = pkg_name.to_string();
                }
            }
        }
    }

    let astro_config_candidates = [
        "astro.config.mjs",
        "astro.config.ts",
        "astro.config.js",
        "astro.config.cjs",
    ];
    let mut has_astro_config = false;
    let mut ssr_warning = None;

    for candidate in astro_config_candidates {
        let cfg = root.join(candidate);
        if cfg.exists() {
            has_astro_config = true;
            if let Ok(text) = std::fs::read_to_string(&cfg) {
                if text.contains("output: 'server'") || text.contains("output: \"server\"") {
                    ssr_warning = Some(format!(
                        "{candidate} specifies output: 'server'; Oru requires Astro static output ('static')."
                    ));
                }
            }
            break;
        }
    }

    let has_manifest_override = root.join("oru.manifest.json").exists();
    let dist_dir = if root.join("dist").is_dir() {
        root.join("dist")
    } else if !has_astro_config && root.join("index.html").is_file() {
        root.clone()
    } else {
        root.join("dist")
    };
    let dist_exists = dist_dir.is_dir();

    Ok(AstroProjectInfo {
        root,
        name,
        package_manager,
        has_astro_config,
        has_manifest_override,
        dist_dir,
        dist_exists,
        ssr_warning,
    })
}

/// Runs the Astro production build (`<pm> run build`) in `info.root` without modifying `src/`.
pub fn run_astro_build(info: &AstroProjectInfo) -> Result<PathBuf> {
    if let Some(warn) = &info.ssr_warning {
        return Err(MakerError::Astro(warn.clone()));
    }
    let pm = info.package_manager.ok_or_else(|| {
        MakerError::Astro(
            "no package.json found; pass --skip-build to package a static HTML directory directly"
                .to_string(),
        )
    })?;

    let mut cmd = Command::new(pm.executable());
    cmd.current_dir(&info.root);
    match pm {
        PackageManager::Pnpm | PackageManager::Npm | PackageManager::Yarn | PackageManager::Bun => {
            cmd.args(["run", "build"]);
        }
    }

    let output = cmd.output().map_err(|e| {
        MakerError::Astro(format!("failed to execute '{} run build': {e}", pm.executable()))
    })?;

    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        let stdout = String::from_utf8_lossy(&output.stdout);
        return Err(MakerError::Astro(format!(
            "Astro build exited with status {}:\n{}\n{}",
            output.status,
            stdout.trim(),
            stderr.trim()
        )));
    }

    let dist = info.root.join("dist");
    if !dist.is_dir() {
        return Err(MakerError::Astro(format!(
            "Astro build succeeded but '{}' does not exist",
            dist.display()
        )));
    }
    Ok(dist)
}
