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
