use crate::Manifest;

/// Validates that an origin string is a strict `https://host[:port]` origin
/// with no path, query, fragment, whitespace, or wildcard.
pub fn is_valid_https_origin(origin: &str) -> bool {
    let Some(rest) = origin.strip_prefix("https://") else {
        return false;
    };
    if rest.is_empty()
        || rest.contains('/')
        || rest.contains('?')
        || rest.contains('#')
        || rest.contains('*')
        || rest.chars().any(char::is_whitespace)
    {
        return false;
    }
    let host = rest.split(':').next().unwrap_or("");
    !host.is_empty() && host.contains('.')
}

/// Builds a strict per-book Content Security Policy header from a validated `Manifest`.
///
/// When `allow_declared_network` is `false`, the book is strictly offline (`'self'` only).
/// When `true`, only validated `https://` origins explicitly listed in `manifest.permissions.network`
/// are permitted for `frame-src`, `font-src`, `media-src`, and `img-src`.
pub fn build_book_csp(manifest: &Manifest, allow_declared_network: bool) -> String {
    let allowed_origins: Vec<&str> = if allow_declared_network {
        manifest
            .permissions
            .network
            .iter()
            .map(String::as_str)
            .filter(|o| is_valid_https_origin(o))
            .collect()
    } else {
        Vec::new()
    };

    let extra = if allowed_origins.is_empty() {
        String::new()
    } else {
        format!(" {}", allowed_origins.join(" "))
    };

    format!(
        "default-src 'self' data: blob:; \
         script-src 'self' 'unsafe-inline' 'wasm-unsafe-eval'; \
         style-src 'self' 'unsafe-inline'{extra}; \
         font-src 'self' data:{extra}; \
         img-src 'self' data: blob:{extra}; \
         media-src 'self' blob:{extra}; \
         frame-src 'self'{extra}; \
         connect-src 'self'; \
         object-src 'none'; \
         base-uri 'self';"
    )
}

/// Injects the canonical frozen `window.oru` v1 guest capability bridge into an HTML document.
///
/// The guest bridge communicates strictly through `window.parent.postMessage` RPC (`oru:rpc`),
/// ensuring identical behavior across Android WebView, iOS WKWebView, Desktop WebViews, and the
/// local `oru-viewer` server while keeping host IPC and BYOK API keys completely unreachable.
pub fn inject_guest_bridge_html(
    html: &str,
    initial_theme: &str,
    typography_override: bool,
    font_scale: u16,
) -> String {
    let encoded_theme = serde_json::to_string(initial_theme).unwrap_or_else(|_| "\"system\"".into());
    let override_css = if typography_override {
        format!(
            "<style id=\"oru-reader-override\">html {{ font-size: {}% !important; }}</style>",
            font_scale.clamp(80, 200)
        )
    } else {
        String::new()
    };

    let bridge_script = format!(
        r#"{override_css}<script>
(() => {{
  let theme = {encoded_theme};
  const themeListeners = new Set();
  const pending = new Map();
  let seq = 1;

  const resolveTheme = () =>
    (theme === 'dark' || theme === 'light')
      ? theme
      : (matchMedia('(prefers-color-scheme: dark)').matches ? 'dark' : 'light');

  const rpc = (method, params) => new Promise((resolve, reject) => {{
    if (!window.parent || window.parent === window) {{
      reject(new Error('Oru host shell not attached'));
      return;
    }}
    const id = 'oru-' + (seq++);
    const timer = setTimeout(() => {{
      if (pending.has(id)) {{
        pending.delete(id);
        reject(new Error('Oru bridge timeout'));
      }}
    }}, 10000);
    pending.set(id, {{
      resolve: (v) => {{ clearTimeout(timer); resolve(v); }},
      reject: (e) => {{ clearTimeout(timer); reject(e); }},
    }});
    window.parent.postMessage({{ type: 'oru:rpc', id, method, params }}, '*');
  }});

  window.addEventListener('message', (ev) => {{
    const msg = ev.data;
    if (!msg || typeof msg !== 'object') return;
    if (msg.type === 'oru:theme') {{
      theme = msg.theme;
      const r = resolveTheme();
      themeListeners.forEach((fn) => {{ try {{ fn(r); }} catch {{}} }});
    }} else if (msg.type === 'oru:rpc-result' && typeof msg.id === 'string') {{
      const slot = pending.get(msg.id);
      if (!slot) return;
      pending.delete(msg.id);
      if (msg.error) slot.reject(new Error(String(msg.error)));
      else slot.resolve(msg.result);
    }}
  }});

  document.addEventListener('click', (ev) => {{
    const a = ev.target && ev.target.closest ? ev.target.closest('a[href]') : null;
    if (!a) return;
    const href = a.getAttribute('href') || '';
    if (/^https?:\/\//i.test(href)) {{
      ev.preventDefault();
      window.parent?.postMessage({{ type: 'oru:external-link', url: href }}, '*');
    }}
  }}, true);

  const reportSelection = () => {{
    const sel = String(window.getSelection?.() || '').trim();
    if (sel.length > 0 && sel.length < 4000) {{
      window.parent?.postMessage({{ type: 'oru:selection', text: sel }}, '*');
    }}
  }};
  document.addEventListener('mouseup', reportSelection);
  document.addEventListener('touchend', () => setTimeout(reportSelection, 120));

  const bridge = Object.freeze({{
    version: '1.0',
    isViewer: true,
    async getTheme() {{ return resolveTheme(); }},
    onThemeChange(cb) {{ themeListeners.add(cb); return () => themeListeners.delete(cb); }},
    async getState(key) {{ return rpc('getState', {{ key }}); }},
    async setState(key, value) {{ await rpc('setState', {{ key, value }}); }},
    async deleteState(key) {{ await rpc('deleteState', {{ key }}); }},
    async reportProgress(progress) {{ await rpc('reportProgress', progress || {{}}); }},
  }});

  Object.defineProperty(window, 'oru', {{ value: bridge, writable: false, configurable: false }});
}})();
</script>"#
    );

    if let Some(pos) = html.find("<head>") {
        let idx = pos + "<head>".len();
        format!("{}{bridge_script}{}", &html[..idx], &html[idx..])
    } else if let Some(pos) = html.find("</head>") {
        format!("{}{bridge_script}{}", &html[..pos], &html[pos..])
    } else {
        format!("{bridge_script}{html}")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Permissions, ReadingMode};
    use std::collections::BTreeMap;

    fn sample_manifest(network: Vec<String>) -> Manifest {
        Manifest {
            oru_version: "1.0".into(),
            id: "net.oru.test".into(),
            title: "Test".into(),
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
            permissions: Permissions { network },
            generator: None,
        }
    }

    #[test]
    fn strict_offline_csp_blocks_external_origins() {
        let m = sample_manifest(vec!["https://www.youtube-nocookie.com".into()]);
        let offline = build_book_csp(&m, false);
        assert!(!offline.contains("youtube-nocookie.com"));
        assert!(offline.contains("connect-src 'self'"));

        let permitted = build_book_csp(&m, true);
        assert!(permitted.contains("frame-src 'self' https://www.youtube-nocookie.com;"));
        assert!(permitted.contains("connect-src 'self';"));
    }

    #[test]
    fn origin_validator_rejects_wildcards_and_paths() {
        assert!(is_valid_https_origin("https://www.youtube-nocookie.com"));
        assert!(is_valid_https_origin("https://fonts.gstatic.com"));
        assert!(!is_valid_https_origin("http://example.com"));
        assert!(!is_valid_https_origin("https://*.example.com"));
        assert!(!is_valid_https_origin("https://example.com/path"));
    }
}
