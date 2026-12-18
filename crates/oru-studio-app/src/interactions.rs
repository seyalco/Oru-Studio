//! Reader-facing interactions proxy (likes/comments/email OTP) for Level-2 sites,
//! plus persistent local session tokens, cached comments, and an offline comment outbox.

use crate::storage;
use crate::subscriptions::{get_subscription, ReceivedSubscription};
use crate::workspace::{now_rfc3339, Result, StudioError};
use oru_format::sha256_hex;
use reqwest::header::{COOKIE, ORIGIN, SET_COOKIE, USER_AGENT};
use reqwest::Client;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

const SESSIONS_FILE: &str = "interactions-sessions.json";
const OUTBOX_FILE: &str = "interactions-outbox.json";

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct ReaderSession {
    pub cookie: String,
    #[serde(default)]
    pub email: String,
    #[serde(default)]
    pub api_base_url: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct OutboxItem {
    pub id: String,
    pub subscription_id: String,
    pub thread_id: u64,
    pub body: String,
    #[serde(default)]
    pub reply_to: Option<u64>,
    pub request_id: String,
    pub created_at: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct OutboxFlushReport {
    pub sent: usize,
    pub remaining: usize,
    pub errors: Vec<String>,
}

fn received_root(workspace_dir: &Path) -> PathBuf { workspace_dir.join(".oru-received") }
fn sessions_path(workspace_dir: &Path) -> PathBuf { received_root(workspace_dir).join(SESSIONS_FILE) }
fn outbox_path(workspace_dir: &Path) -> PathBuf { received_root(workspace_dir).join(OUTBOX_FILE) }
fn thread_cache_path(workspace_dir: &Path, id: &str, thread_id: u64) -> PathBuf {
    storage::feed_cache_dir(workspace_dir, id).join("threads").join(format!("{thread_id}.json"))
}

fn load_sessions(workspace_dir: &Path) -> BTreeMap<String, ReaderSession> {
    std::fs::read_to_string(sessions_path(workspace_dir)).ok()
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_default()
}
fn save_sessions(workspace_dir: &Path, map: &BTreeMap<String, ReaderSession>) -> Result<()> {
    std::fs::create_dir_all(received_root(workspace_dir))?;
    let path = sessions_path(workspace_dir);
    let tmp = path.with_extension("json.tmp");
    std::fs::write(&tmp, serde_json::to_vec_pretty(map)?)?;
    std::fs::rename(&tmp, &path)?;
    Ok(())
}

pub fn get_session(workspace_dir: &Path, id: &str) -> Option<ReaderSession> {
    load_sessions(workspace_dir).remove(id)
}
fn set_session(workspace_dir: &Path, id: &str, sess: ReaderSession) -> Result<()> {
    let mut map = load_sessions(workspace_dir);
    map.insert(id.to_string(), sess);
    save_sessions(workspace_dir, &map)
}
fn clear_session(workspace_dir: &Path, id: &str) -> Result<()> {
    let mut map = load_sessions(workspace_dir);
    map.remove(id);
    save_sessions(workspace_dir, &map)
}

fn api_base(sub: &ReceivedSubscription) -> Result<String> {
    let base = sub.interactions.as_ref()
        .and_then(|i| i.api_base_url.as_deref())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| StudioError::Publish("this subscription has no interactions service".into()))?;
    if !(base.starts_with("https://") || base.starts_with("http://")) {
        return Err(StudioError::Publish("invalid interactions API base URL".into()));
    }
    Ok(base.trim_end_matches('/').to_string())
}

fn site_origin(sub: &ReceivedSubscription) -> Option<String> {
    let raw = sub.site_url.as_deref().or_else(|| {
        if sub.source.starts_with("http://") || sub.source.starts_with("https://") { Some(sub.source.as_str()) } else { None }
    })?;
    let parsed = reqwest::Url::parse(raw).ok()?;
    Some(parsed.origin().ascii_serialization())
}

fn request_headers(sub: &ReceivedSubscription, sess: Option<&ReaderSession>) -> Vec<(reqwest::header::HeaderName, String)> {
    let mut headers = vec![(USER_AGENT, concat!("Oru-Studio/", env!("CARGO_PKG_VERSION")).to_string())];
    if let Some(origin) = site_origin(sub) {
        headers.push((ORIGIN, origin));
    }
    if let Some(s) = sess {
        if s.cookie.starts_with("varen_session=") {
            headers.push((COOKIE, s.cookie.clone()));
        }
    }
    headers
}

fn parse_json_or_error(status: reqwest::StatusCode, body: &str) -> Result<Value> {
    let val: Value = serde_json::from_str(body).unwrap_or_else(|_| json!({ "error": body.chars().take(300).collect::<String>() }));
    if !status.is_success() {
        let msg = val.get("error").and_then(|v| v.as_str()).unwrap_or("interactions request failed");
        return Err(StudioError::Publish(format!("{msg} (HTTP {})", status.as_u16())));
    }
    Ok(val)
}

async fn remote_json(
    client: &Client, method: reqwest::Method, url: &str,
    sub: &ReceivedSubscription, sess: Option<&ReaderSession>, payload: Option<Value>, timeout_secs: u64,
) -> Result<(reqwest::StatusCode, Value, Option<String>)> {
    let mut req = client.request(method, url).timeout(Duration::from_secs(timeout_secs));
    for (name, val) in request_headers(sub, sess) {
        req = req.header(name, val);
    }
    if let Some(p) = &payload {
        req = req.header(reqwest::header::CONTENT_TYPE, "application/json").json(p);
    }
    let resp = req.send().await.map_err(|e| StudioError::Publish(format!("interactions request failed: {e}")))?;
    let status = resp.status();
    let set_cookie = resp.headers().get_all(SET_COOKIE).iter()
        .filter_map(|v| v.to_str().ok())
        .find(|s| s.contains("varen_session="))
        .and_then(|s| s.split(';').next().map(|x| x.trim().to_string()));
    let text = resp.text().await.unwrap_or_default();
    let val = parse_json_or_error(status, &text)?;
    Ok((status, val, set_cookie))
}

pub async fn fetch_thread(
    client: &Client, workspace_dir: &Path, sub_id: &str, thread_id: u64,
) -> Result<Value> {
    let sub = get_subscription(workspace_dir, sub_id)?;
    let base = api_base(&sub)?;
    let sess = get_session(workspace_dir, sub_id);
    let url = format!("{base}/interactions/threads/{thread_id}");
    let cache_path = thread_cache_path(workspace_dir, sub_id, thread_id);
    match remote_json(client, reqwest::Method::GET, &url, &sub, sess.as_ref(), None, 15).await {
        Ok((_, val, _)) => {
            if let Some(parent) = cache_path.parent() { let _ = std::fs::create_dir_all(parent); }
            let _ = std::fs::write(&cache_path, serde_json::to_vec_pretty(&val).unwrap_or_default());
            Ok(val)
        }
        Err(err) => {
            if let Ok(raw) = std::fs::read_to_string(&cache_path) {
                if let Ok(mut cached) = serde_json::from_str::<Value>(&raw) {
                    if let Some(obj) = cached.as_object_mut() {
                        obj.insert("offline_cached".into(), Value::Bool(true));
                    }
                    return Ok(cached);
                }
            }
            Err(err)
        }
    }
}

pub async fn like_thread(
    client: &Client, workspace_dir: &Path, sub_id: &str, thread_id: u64, liked: bool,
) -> Result<Value> {
    let sub = get_subscription(workspace_dir, sub_id)?;
    let base = api_base(&sub)?;
    let sess = get_session(workspace_dir, sub_id);
    let url = format!("{base}/interactions/threads/{thread_id}/like");
    let (_, val, _) = remote_json(client, reqwest::Method::POST, &url, &sub, sess.as_ref(), Some(json!({ "liked": liked })), 15).await?;
    Ok(val)
}

pub async fn submit_comment(
    client: &Client, workspace_dir: &Path, sub_id: &str, thread_id: u64,
    body: &str, reply_to: Option<u64>, request_id: Option<&str>,
) -> Result<Value> {
    let sub = get_subscription(workspace_dir, sub_id)?;
    let base = api_base(&sub)?;
    let sess = get_session(workspace_dir, sub_id);
    let rid = request_id.map(str::to_string).unwrap_or_else(make_request_id);
    let url = format!("{base}/interactions/threads/{thread_id}/comments");
    let payload = json!({ "body": body.trim(), "replyTo": reply_to, "requestId": rid });
    let (_, val, _) = remote_json(client, reqwest::Method::POST, &url, &sub, sess.as_ref(), Some(payload), 20).await?;
    Ok(val)
}

pub async fn send_login_code(
    client: &Client, workspace_dir: &Path, sub_id: &str, email: &str,
) -> Result<Value> {
    let sub = get_subscription(workspace_dir, sub_id)?;
    let base = api_base(&sub)?;
    let url = format!("{base}/email/send-code");
    let (_, val, _) = remote_json(client, reqwest::Method::POST, &url, &sub, None, Some(json!({ "email": email.trim() })), 20).await?;
    Ok(val)
}

pub async fn verify_login_code(
    client: &Client, workspace_dir: &Path, sub_id: &str, email: &str, code: &str,
) -> Result<Value> {
    let sub = get_subscription(workspace_dir, sub_id)?;
    let base = api_base(&sub)?;
    let url = format!("{base}/email/verify-code");
    let (_, val, set_cookie) = remote_json(
        client, reqwest::Method::POST, &url, &sub, None,
        Some(json!({ "email": email.trim(), "code": code.trim() })), 20,
    ).await?;
    if let Some(cookie) = set_cookie {
        set_session(workspace_dir, sub_id, ReaderSession {
            cookie,
            email: val.get("email").and_then(|v| v.as_str()).unwrap_or(email).to_string(),
            api_base_url: base,
        })?;
    }
    Ok(json!({
        "ok": true,
        "email": val.get("email").and_then(|v| v.as_str()).unwrap_or(email.trim()),
        "authenticated": get_session(workspace_dir, sub_id).is_some(),
    }))
}

pub async fn logout(client: &Client, workspace_dir: &Path, sub_id: &str) -> Result<Value> {
    let sub = get_subscription(workspace_dir, sub_id)?;
    let base = api_base(&sub)?;
    let sess = get_session(workspace_dir, sub_id);
    let url = format!("{base}/session/logout");
    if sess.is_some() {
        let _ = remote_json(client, reqwest::Method::POST, &url, &sub, sess.as_ref(), Some(json!({})), 10).await;
    }
    clear_session(workspace_dir, sub_id)?;
    Ok(json!({ "ok": true, "authenticated": false }))
}

pub fn session_info(workspace_dir: &Path, sub_id: &str) -> Value {
    match get_session(workspace_dir, sub_id) {
        Some(s) => json!({ "authenticated": true, "email": s.email }),
        None => json!({ "authenticated": false }),
    }
}

// ── offline comment outbox ───────────────────────────────────────────────────
static REQ_COUNTER: AtomicU64 = AtomicU64::new(1);

pub fn make_request_id() -> String {
    let nanos = SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or(0);
    let counter = REQ_COUNTER.fetch_add(1, Ordering::Relaxed);
    let hash = sha256_hex(format!("{nanos}:{counter}:{}", std::process::id()).as_bytes());
    format!("{}-{}-4{}-8{}-{}", &hash[0..8], &hash[8..12], &hash[13..16], &hash[17..20], &hash[20..32])
}

pub fn load_outbox(workspace_dir: &Path) -> Vec<OutboxItem> {
    std::fs::read_to_string(outbox_path(workspace_dir)).ok()
        .and_then(|raw| serde_json::from_str(&raw).ok())
        .unwrap_or_default()
}
fn save_outbox(workspace_dir: &Path, items: &[OutboxItem]) -> Result<()> {
    std::fs::create_dir_all(received_root(workspace_dir))?;
    let path = outbox_path(workspace_dir);
    let tmp = path.with_extension("json.tmp");
    std::fs::write(&tmp, serde_json::to_vec_pretty(items)?)?;
    std::fs::rename(&tmp, &path)?;
    Ok(())
}

pub fn list_outbox(workspace_dir: &Path, sub_id: &str) -> Vec<OutboxItem> {
    load_outbox(workspace_dir).into_iter().filter(|i| i.subscription_id == sub_id).collect()
}

pub fn queue_outbox(
    workspace_dir: &Path, sub_id: &str, thread_id: u64, body: &str, reply_to: Option<u64>,
) -> Result<OutboxItem> {
    let sub = get_subscription(workspace_dir, sub_id)?;
    let _ = sub;
    let item = OutboxItem {
        id: format!("out-{}", make_request_id()),
        subscription_id: sub_id.to_string(),
        thread_id,
        body: body.trim().to_string(),
        reply_to,
        request_id: make_request_id(),
        created_at: now_rfc3339(),
    };
    let mut all = load_outbox(workspace_dir);
    all.push(item.clone());
    save_outbox(workspace_dir, &all)?;
    Ok(item)
}

pub async fn flush_outbox(client: &Client, workspace_dir: &Path, sub_id: &str) -> OutboxFlushReport {
    let all = load_outbox(workspace_dir);
    let mut remaining = Vec::new();
    let mut sent = 0usize;
    let mut errors = Vec::new();
    for item in all {
        if item.subscription_id != sub_id {
            remaining.push(item);
            continue;
        }
        match submit_comment(client, workspace_dir, sub_id, item.thread_id, &item.body, item.reply_to, Some(&item.request_id)).await {
            Ok(_) => sent += 1,
            Err(e) => {
                errors.push(e.to_string());
                remaining.push(item);
            }
        }
    }
    if sent > 0 || remaining.len() != load_outbox(workspace_dir).len() || !errors.is_empty() {
        let _ = save_outbox(workspace_dir, &remaining);
    }
    let left = remaining.iter().filter(|i| i.subscription_id == sub_id).count();
    OutboxFlushReport { sent, remaining: left, errors }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn request_ids_are_uuid_like_and_outbox_persists() {
        let id = make_request_id();
        assert_eq!(id.len(), 36);
        assert!(id.chars().all(|c| c.is_ascii_hexdigit() || c == '-'));
        let ws = std::env::temp_dir().join(format!("oru-outbox-test-{}-{}", std::process::id(),
            SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos()));
        std::fs::create_dir_all(ws.join(".oru-received/books")).unwrap();
        // Create minimal registry with one subscription
        let reg = json!({"subscriptions":[{
            "id":"sub-outbox01","source":"https://site.example/oru-feed.json","source_kind":"network",
            "title":"Site","oru_filename":"sub-outbox01.oru","added_at":"2026-12-18T00:00:00Z"
        }]});
        std::fs::write(ws.join(".oru-received/subscriptions.json"), serde_json::to_vec(&reg).unwrap()).unwrap();
        let item = queue_outbox(&ws, "sub-outbox01", 42, "Hello offline", None).unwrap();
        assert_eq!(item.thread_id, 42);
        let list = list_outbox(&ws, "sub-outbox01");
        assert_eq!(list.len(), 1);
        // persisted on disk
        let raw = std::fs::read_to_string(outbox_path(&ws)).unwrap();
        assert!(raw.contains("Hello offline"));
        let _ = std::fs::remove_dir_all(&ws);
    }
}
