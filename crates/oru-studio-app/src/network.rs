//! Persistent network / proxy settings for outbound HTTP(S) requests.
//!
//! Stored per-workspace in `.oru-network.json` so it works for both the
//! desktop workspace and isolated test workspaces. Supports HTTP(S) and
//! SOCKS proxies (via reqwest's `socks` feature); local/LAN destinations
//! always bypass the proxy so Wi-Fi sharing keeps working.

use crate::workspace::{Result, StudioError};
use reqwest::{Client, Proxy};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

const SETTINGS_FILE: &str = ".oru-network.json";
const LOCAL_BYPASS: &str =
    "localhost,127.0.0.0/8,::1,10.0.0.0/8,172.16.0.0/12,192.168.0.0/16,169.254.0.0/16,.local";

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct NetworkSettings {
    /// When false, requests go through reqwest's normal system/network path.
    #[serde(default)]
    pub enabled: bool,
    /// Full proxy URL, e.g. `http://127.0.0.1:7890`, `socks5://127.0.0.1:1080`,
    /// `socks5h://127.0.0.1:1080` (remote DNS), or `socks4://...`.
    #[serde(default)]
    pub proxy_url: String,
}

#[derive(Debug, Clone, Deserialize)]
pub struct NetworkTestRequest {
    #[serde(default)]
    pub enabled: bool,
    #[serde(default)]
    pub proxy_url: String,
    #[serde(default)]
    pub test_url: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct NetworkTestResult {
    pub ok: bool,
    pub status: Option<u16>,
    pub latency_ms: u64,
    pub message: String,
    pub used_proxy: Option<String>,
}

fn settings_path(workspace_dir: &Path) -> PathBuf {
    workspace_dir.join(SETTINGS_FILE)
}

pub fn load_network_settings(workspace_dir: &Path) -> NetworkSettings {
    std::fs::read_to_string(settings_path(workspace_dir))
        .ok()
        .and_then(|raw| serde_json::from_str::<NetworkSettings>(&raw).ok())
        .unwrap_or_default()
}

pub fn validate_proxy_url(raw: &str) -> Result<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err(StudioError::Publish(
            "Proxy URL cannot be empty (e.g. http://127.0.0.1:7890 or socks5://127.0.0.1:1080)."
                .into(),
        ));
    }
    let parsed = reqwest::Url::parse(trimmed)
        .map_err(|e| StudioError::Publish(format!("Invalid proxy URL: {e}")))?;
    let scheme = parsed.scheme().to_ascii_lowercase();
    if !matches!(
        scheme.as_str(),
        "http" | "https" | "socks4" | "socks4a" | "socks5" | "socks5h"
    ) {
        return Err(StudioError::Publish(format!(
            "Unsupported proxy scheme '{scheme}'. Use http://, https://, socks4://, socks5:// or socks5h://."
        )));
    }
    if parsed.host_str().map(str::trim).unwrap_or("").is_empty() {
        return Err(StudioError::Publish(
            "Proxy URL must include a host (e.g. 127.0.0.1).".into(),
        ));
    }
    // Validate with reqwest's own proxy parser as a final sanity check.
    Proxy::all(trimmed)
        .map_err(|e| StudioError::Publish(format!("Invalid proxy configuration: {e}")))?;
    Ok(trimmed.to_string())
}

pub fn save_network_settings(
    workspace_dir: &Path,
    settings: &NetworkSettings,
) -> Result<NetworkSettings> {
    let mut normalized = NetworkSettings {
        enabled: settings.enabled,
        proxy_url: settings.proxy_url.trim().to_string(),
    };
    if normalized.enabled {
        normalized.proxy_url = validate_proxy_url(&normalized.proxy_url)?;
    } else if !normalized.proxy_url.is_empty() {
        // Keep a disabled-but-valid profile ready to re-enable; only reject
        // obviously malformed strings if the user typed one.
        let _ = validate_proxy_url(&normalized.proxy_url)?;
    }
    std::fs::create_dir_all(workspace_dir)?;
    let path = settings_path(workspace_dir);
    let tmp = workspace_dir.join(format!("{SETTINGS_FILE}.tmp"));
    std::fs::write(&tmp, serde_json::to_vec_pretty(&normalized)?)?;
    std::fs::rename(&tmp, &path)?;
    Ok(normalized)
}

fn build_client_with(
    workspace_dir: &Path,
    settings: &NetworkSettings,
    timeout: Duration,
) -> Result<Client> {
    let mut builder = Client::builder()
        .user_agent(concat!("Oru-Studio/", env!("CARGO_PKG_VERSION")))
        .timeout(timeout);
    if settings.enabled {
        let proxy_url = validate_proxy_url(&settings.proxy_url)?;
        let proxy = Proxy::all(&proxy_url)
            .map_err(|e| StudioError::Publish(format!("Invalid proxy configuration: {e}")))?
            .no_proxy(reqwest::NoProxy::from_string(LOCAL_BYPASS));
        builder = builder.proxy(proxy);
    }
    let _ = workspace_dir; // retained in signature for future per-workspace bypass rules
    builder
        .build()
        .map_err(|e| StudioError::Publish(format!("HTTP client error: {e}")))
}

/// Builds the shared reqwest client using the workspace's persisted network settings.
pub fn build_http_client(workspace_dir: &Path, timeout: Duration) -> Result<Client> {
    let settings = load_network_settings(workspace_dir);
    build_client_with(workspace_dir, &settings, timeout)
}

/// Tests the supplied (or saved) proxy configuration with a tiny GET request.
pub async fn test_network_settings(
    workspace_dir: &Path,
    req: &NetworkTestRequest,
) -> Result<NetworkTestResult> {
    let settings = if req.proxy_url.trim().is_empty() && !req.enabled {
        // Empty request body -> test currently saved settings.
        load_network_settings(workspace_dir)
    } else {
        NetworkSettings {
            enabled: req.enabled,
            proxy_url: req.proxy_url.trim().to_string(),
        }
    };
    if settings.enabled {
        validate_proxy_url(&settings.proxy_url)?;
    }
    let target = req
        .test_url
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or("https://example.com/");
    let parsed = reqwest::Url::parse(target)
        .map_err(|e| StudioError::Publish(format!("Invalid test URL: {e}")))?;
    if !matches!(parsed.scheme(), "http" | "https") {
        return Err(StudioError::Publish(
            "Test URL must start with http:// or https://".into(),
        ));
    }
    let client = build_client_with(workspace_dir, &settings, Duration::from_secs(15))?;
    let started = Instant::now();
    match client.get(target).send().await {
        Ok(resp) => {
            let status = resp.status();
            let ok = status.is_success() || status.is_redirection();
            Ok(NetworkTestResult {
                ok,
                status: Some(status.as_u16()),
                latency_ms: started.elapsed().as_millis() as u64,
                message: if ok {
                    format!("Connected successfully (HTTP {}).", status.as_u16())
                } else {
                    format!("Proxy reachable, but target returned HTTP {}.", status.as_u16())
                },
                used_proxy: settings.enabled.then_some(settings.proxy_url.clone()),
            })
        }
        Err(e) => Ok(NetworkTestResult {
            ok: false,
            status: None,
            latency_ms: started.elapsed().as_millis() as u64,
            message: format!("Could not reach the target: {e}"),
            used_proxy: settings.enabled.then_some(settings.proxy_url.clone()),
        }),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn validates_http_and_socks_proxy_urls() {
        assert!(validate_proxy_url("http://127.0.0.1:7890").is_ok());
        assert!(validate_proxy_url("https://proxy.example:8443").is_ok());
        assert!(validate_proxy_url("socks5://127.0.0.1:1080").is_ok());
        assert!(validate_proxy_url("socks5h://127.0.0.1:1080").is_ok());
        assert!(validate_proxy_url("socks4://127.0.0.1:1080").is_ok());
        assert!(validate_proxy_url("ftp://127.0.0.1:21").is_err());
        assert!(validate_proxy_url("not a url").is_err());
        assert!(validate_proxy_url("").is_err());
    }

    #[test]
    fn persists_and_loads_network_settings() {
        let dir = std::env::temp_dir().join(format!(
            "oru-net-test-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let defaults = load_network_settings(&dir);
        assert!(!defaults.enabled);
        let saved = save_network_settings(
            &dir,
            &NetworkSettings {
                enabled: true,
                proxy_url: "socks5://127.0.0.1:1080".into(),
            },
        )
        .unwrap();
        assert!(saved.enabled);
        assert_eq!(load_network_settings(&dir).proxy_url, "socks5://127.0.0.1:1080");
        assert!(build_http_client(&dir, Duration::from_secs(5)).is_ok());
        // Disabled with empty URL is always valid.
        save_network_settings(
            &dir,
            &NetworkSettings {
                enabled: false,
                proxy_url: String::new(),
            },
        )
        .unwrap();
        let _ = std::fs::remove_dir_all(&dir);
    }
}
