use url::Url;

/// Canonical redaction sentinel for logs, traces, metrics, and diagnostics (`FR-OBS-004`).
pub const REDACTED: &str = "[REDACTED]";

const MAX_DIAGNOSTIC_CHARS: usize = 512;

const SENSITIVE_HEADER_NAMES: &[&str] = &[
    "authorization",
    "proxy-authorization",
    "x-api-key",
    "api-key",
    "cookie",
    "set-cookie",
    "x-auth-token",
    "x-csrf-token",
];

const SENSITIVE_JSON_FIELDS: &[&str] = &[
    "api_key",
    "apikey",
    "password",
    "passwd",
    "secret",
    "token",
    "access_token",
    "refresh_token",
    "session_token",
    "csrf_token",
    "authorization",
    "credential",
    "credentials",
    "private_key",
    "master_key",
    "ciphertext",
    "prompt",
    "prompts",
    "messages",
    "content",
    "system_prompt",
    "completion",
];

const SECRET_TOKEN_PREFIXES: &[&str] = &[
    "nrk_", "sk-ant-", "sk-proj-", "sk-", "AIza", "ghp_", "gho_", "xoxb-",
];

const INLINE_KV_KEYS: &[&str] = &[
    "api_key=",
    "apikey=",
    "password=",
    "passwd=",
    "secret=",
    "token=",
    "key=",
    "authorization=",
];

/// Redacts credentials (userinfo/password) from database or cache connection URLs before logging.
#[must_use]
pub fn redact_url_credentials(raw: &str) -> String {
    let Ok(mut parsed) = Url::parse(raw) else {
        return "[INVALID_URL_REDACTED]".to_owned();
    };

    if parsed.password().is_some() {
        let _ = parsed.set_password(Some(REDACTED));
    }

    parsed.into()
}

/// Returns `true` if an HTTP header name may carry secrets, credentials, or session tokens.
#[must_use]
pub fn is_sensitive_header(name: &str) -> bool {
    let lower = name.trim().to_ascii_lowercase();
    if SENSITIVE_HEADER_NAMES.contains(&lower.as_str()) {
        return true;
    }

    lower.contains("secret")
        || lower.contains("token")
        || lower.contains("password")
        || lower.contains("credential")
        || lower.contains("api-key")
}

/// Returns `true` if a JSON/log field name carries secrets or user prompt/completion content
/// (`FR-OBS-004`, `NFR-PRIV-001`).
#[must_use]
pub fn is_sensitive_json_field(field_name: &str) -> bool {
    let lower = field_name.trim().to_ascii_lowercase();
    if SENSITIVE_JSON_FIELDS.contains(&lower.as_str()) {
        return true;
    }
    lower.contains("secret")
        || lower.contains("password")
        || lower.contains("token")
        || lower.contains("api_key")
        || lower.contains("credential")
        || lower.contains("prompt")
}

/// Returns `[REDACTED]` for sensitive headers and the original value otherwise.
#[must_use]
pub fn redact_header_value<'a>(name: &str, value: &'a str) -> &'a str {
    if is_sensitive_header(name) {
        REDACTED
    } else {
        value
    }
}

/// Linear-time, ReDoS-free scrubber that redacts inline secrets, bearer tokens, virtual/provider
/// API keys, credentialed URLs, and sensitive `key=value` pairs from arbitrary diagnostic text
/// (`FR-OBS-004`, `NFR-SEC-012`).
#[must_use]
pub fn redact_sensitive_text(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut idx = 0;

    while idx < input.len() {
        let rest = &input[idx..];

        // 1. Credentialed URLs (`scheme://user:pass@host...`)
        if let Some(scheme_len) = starts_with_url_scheme(rest) {
            let token_end = find_url_token_end(rest);
            let candidate = &rest[..token_end];
            if candidate[scheme_len..].contains('@') && candidate[scheme_len..].contains(':') {
                out.push_str(&redact_url_credentials(candidate));
                idx += token_end;
                continue;
            }
        }

        // 2. Authorization schemes (`Bearer <token>`, `Basic <token>`)
        if let Some(auth_prefix_len) = starts_with_auth_scheme(rest) {
            let after_prefix = &rest[auth_prefix_len..];
            let val_len = find_secret_value_end(after_prefix);
            if val_len > 0 {
                out.push_str(&rest[..auth_prefix_len]);
                out.push_str(REDACTED);
                idx += auth_prefix_len + val_len;
                continue;
            }
        }

        // 3. Known API key prefixes (`nrk_`, `sk-`, `sk-ant-`, `AIza`, ...)
        if is_token_boundary(input, idx) {
            if let Some(prefix) = SECRET_TOKEN_PREFIXES.iter().find(|p| rest.starts_with(*p)) {
                let token_len = find_secret_value_end(rest);
                if token_len > prefix.len() + 3 {
                    out.push_str(REDACTED);
                    idx += token_len;
                    continue;
                }
            }
        }

        // 4. Inline `key=value` / `password=value` / `api_key=value` pairs
        if is_token_boundary(input, idx) {
            if let Some(key_len) = starts_with_inline_kv_key(rest) {
                let after_eq = &rest[key_len..];
                let val_len = find_kv_value_end(after_eq);
                if val_len > 0 {
                    out.push_str(&rest[..key_len]);
                    out.push_str(REDACTED);
                    idx += key_len + val_len;
                    continue;
                }
            }
        }

        // Advance one UTF-8 scalar cleanly.
        if let Some(ch) = rest.chars().next() {
            out.push(ch);
            idx += ch.len_utf8();
        } else {
            break;
        }
    }

    out
}

/// Redacts secrets and truncates overly verbose error/diagnostic strings before logging or tracing.
#[must_use]
pub fn sanitize_diagnostic_error(raw: &str) -> String {
    let scrubbed = redact_sensitive_text(raw);
    if scrubbed.chars().count() <= MAX_DIAGNOSTIC_CHARS {
        return scrubbed;
    }
    let truncated: String = scrubbed.chars().take(MAX_DIAGNOSTIC_CHARS).collect();
    format!("{truncated}...[truncated]")
}

fn is_token_boundary(full: &str, idx: usize) -> bool {
    if idx == 0 {
        return true;
    }
    full[..idx]
        .chars()
        .next_back()
        .is_none_or(|c| !c.is_ascii_alphanumeric() && c != '_')
}

fn starts_with_url_scheme(s: &str) -> Option<usize> {
    const SCHEMES: &[&str] = &[
        "postgresql://",
        "postgres://",
        "rediss://",
        "redis://",
        "https://",
        "http://",
    ];
    for scheme in SCHEMES {
        if s.len() >= scheme.len() && s[..scheme.len()].eq_ignore_ascii_case(scheme) {
            return Some(scheme.len());
        }
    }
    None
}

fn starts_with_auth_scheme(s: &str) -> Option<usize> {
    const AUTH_PREFIXES: &[&str] = &["bearer ", "basic "];
    for prefix in AUTH_PREFIXES {
        if s.len() > prefix.len() && s[..prefix.len()].eq_ignore_ascii_case(prefix) {
            return Some(prefix.len());
        }
    }
    None
}

fn starts_with_inline_kv_key(s: &str) -> Option<usize> {
    for key in INLINE_KV_KEYS {
        if s.len() > key.len() && s[..key.len()].eq_ignore_ascii_case(key) {
            return Some(key.len());
        }
    }
    None
}

fn find_url_token_end(s: &str) -> usize {
    s.find(|c: char| c.is_whitespace() || matches!(c, '"' | '\'' | ',' | ')' | ']' | '}'))
        .unwrap_or(s.len())
}

fn find_secret_value_end(s: &str) -> usize {
    s.find(|c: char| {
        c.is_whitespace()
            || matches!(
                c,
                '"' | '\'' | ',' | ';' | ')' | ']' | '}' | '&' | '<' | '>'
            )
    })
    .unwrap_or(s.len())
}

fn find_kv_value_end(s: &str) -> usize {
    s.find(|c: char| {
        c.is_whitespace() || matches!(c, '&' | ';' | ',' | '"' | '\'' | ')' | ']' | '}')
    })
    .unwrap_or(s.len())
}
