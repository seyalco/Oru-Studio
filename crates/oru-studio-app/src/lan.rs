//! Secure opt-in LAN Mobile Access for Oru Studio (inspired by Varen-Astroid's LAN pairing).
//!
//! By default Oru Studio binds strictly to `127.0.0.1`. When the user enables Mobile LAN Access,
//! Oru Studio starts a separate LAN listener gated by a cryptographic 256-bit pairing token and
//! `HttpOnly` session cookies—letting phones on the same Wi-Fi/hotspot record voice notes, upload
//! photos, and edit entries directly inside the desktop workspace without porting Astro to mobile.

use chrono::Utc;
use serde::Serialize;
use sha2::{Digest, Sha256};
use std::collections::HashSet;
use std::net::{IpAddr, UdpSocket};
use std::sync::RwLock;

#[derive(Debug, Clone, Serialize)]
pub struct LanStatus {
    pub enabled: bool,
    pub readonly_share_enabled: bool,
    pub lan_ip: Option<String>,
    pub port: u16,
    pub pair_url: Option<String>,
    pub readonly_base_url: Option<String>,
    pub active_sessions: usize,
}

pub struct LanAuthState {
    inner: RwLock<LanInner>,
}

struct LanInner {
    enabled: bool,
    readonly_share_enabled: bool,
    port: u16,
    pair_token: Option<String>,
    sessions: HashSet<String>,
}

impl LanAuthState {
    pub fn new(port: u16) -> Self {
        Self {
            inner: RwLock::new(LanInner {
                enabled: false,
                readonly_share_enabled: false,
                port,
                pair_token: None,
                sessions: HashSet::new(),
            }),
        }
    }

    pub fn enable(&self) -> LanStatus {
        let token = generate_token("pair");
        let mut g = self.inner.write().unwrap();
        g.enabled = true;
        g.pair_token = Some(token);
        drop(g);
        self.status()
    }

    pub fn set_bound_port(&self, port: u16) {
        self.inner.write().unwrap().port = port;
    }

    pub fn disable(&self) -> LanStatus {
        let mut g = self.inner.write().unwrap();
        g.enabled = false;
        g.pair_token = None;
        g.sessions.clear();
        drop(g);
        self.status()
    }

    pub fn enable_readonly_share(&self) -> LanStatus {
        let mut g = self.inner.write().unwrap();
        g.readonly_share_enabled = true;
        drop(g);
        self.status()
    }

    pub fn disable_readonly_share(&self) -> LanStatus {
        let mut g = self.inner.write().unwrap();
        g.readonly_share_enabled = false;
        drop(g);
        self.status()
    }

    pub fn disable_all(&self) -> LanStatus {
        let mut g = self.inner.write().unwrap();
        g.enabled = false;
        g.readonly_share_enabled = false;
        g.pair_token = None;
        g.sessions.clear();
        drop(g);
        self.status()
    }

    pub fn is_enabled(&self) -> bool {
        self.inner.read().unwrap().enabled
    }

    pub fn is_readonly_share_enabled(&self) -> bool {
        let g = self.inner.read().unwrap();
        g.readonly_share_enabled || g.enabled
    }

    pub fn needs_listener(&self) -> bool {
        let g = self.inner.read().unwrap();
        g.enabled || g.readonly_share_enabled
    }

    /// Returns `(lan_origin, pair_token)` when full Mobile LAN / Source Sync is enabled.
    pub fn lan_origin_and_pair_token(&self) -> Option<(String, String)> {
        let g = self.inner.read().unwrap();
        if !g.enabled {
            return None;
        }
        let ip = detect_private_ipv4()?;
        let tok = g.pair_token.clone()?;
        Some((format!("http://{ip}:{}", g.port), tok))
    }

    pub fn exchange_pair_token(&self, token: &str) -> Option<String> {
        let mut g = self.inner.write().unwrap();
        if !g.enabled {
            return None;
        }
        let expected = g.pair_token.as_deref()?;
        if constant_time_eq(expected.as_bytes(), token.as_bytes()) {
            let session = generate_token("sess");
            g.sessions.insert(session.clone());
            Some(session)
        } else {
            None
        }
    }

    pub fn is_valid_session(&self, session: &str) -> bool {
        let g = self.inner.read().unwrap();
        g.enabled && g.sessions.contains(session)
    }

    /// Checks a pairing token without minting a session cookie.
    ///
    /// A device syncing from its own origin sends the token as `x-oru-pair`
    /// instead: `SameSite=Lax` cookies are never attached to a cross-site
    /// fetch, so the cookie path alone would make LAN sync impossible.
    pub fn validate_pair_token(&self, token: &str) -> bool {
        let g = self.inner.read().unwrap();
        g.enabled
            && g.pair_token
                .as_deref()
                .is_some_and(|expected| constant_time_eq(expected.as_bytes(), token.as_bytes()))
    }

    pub fn status(&self) -> LanStatus {
        let g = self.inner.read().unwrap();
        let ip = detect_private_ipv4();
        let pair_url = if g.enabled {
            match (&ip, &g.pair_token) {
                (Some(addr), Some(tok)) => Some(format!("http://{addr}:{}/?pair={tok}", g.port)),
                _ => None,
            }
        } else {
            None
        };
        let readonly_active = g.readonly_share_enabled || g.enabled;
        let readonly_base_url = if readonly_active {
            ip.as_ref()
                .map(|addr| format!("http://{addr}:{}/published", g.port))
        } else {
            None
        };
        LanStatus {
            enabled: g.enabled,
            readonly_share_enabled: g.readonly_share_enabled,
            lan_ip: ip,
            port: g.port,
            pair_url,
            readonly_base_url,
            active_sessions: g.sessions.len(),
        }
    }
}

/// Discovers the host's primary private IPv4 address using a non-sending UDP route probe
/// (works reliably even inside restricted Linux containers).
pub fn detect_private_ipv4() -> Option<String> {
    let sock = UdpSocket::bind("0.0.0.0:0").ok()?;
    sock.connect("192.0.2.1:9").ok()?;
    let addr = sock.local_addr().ok()?.ip();
    match addr {
        IpAddr::V4(v4) if v4.is_private() => Some(v4.to_string()),
        _ => None,
    }
}

fn generate_token(purpose: &str) -> String {
    let mut hasher = Sha256::new();
    hasher.update(purpose.as_bytes());
    hasher.update(std::process::id().to_le_bytes());
    hasher.update(
        Utc::now()
            .timestamp_nanos_opt()
            .unwrap_or(0)
            .to_le_bytes(),
    );
    // Mix OS randomness via /dev/urandom when available on Unix.
    if let Ok(mut f) = std::fs::File::open("/dev/urandom") {
        use std::io::Read;
        let mut buf = [0u8; 32];
        if f.read_exact(&mut buf).is_ok() {
            hasher.update(buf);
        }
    }
    hex::encode(hasher.finalize())
}

fn constant_time_eq(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    let mut diff = 0u8;
    for (&x, &y) in a.iter().zip(b.iter()) {
        diff |= x ^ y;
    }
    diff == 0
}
