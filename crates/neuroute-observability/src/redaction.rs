use url::Url;

/// Canonical redaction sentinel for logs, traces, and diagnostics (FR-OBS-004).
pub const REDACTED: &str = "[REDACTED]";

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

/// Returns `[REDACTED]` for sensitive headers and the original value otherwise.
#[must_use]
pub fn redact_header_value<'a>(name: &str, value: &'a str) -> &'a str {
    if is_sensitive_header(name) {
        REDACTED
    } else {
        value
    }
}
