use std::net::{IpAddr, SocketAddr};
use std::time::Duration;

use neuroute_core::error::CoreError;
use reqwest::redirect::Policy as RedirectPolicy;
use reqwest::Client;
use url::Url;

const BLOCKED_EXACT_HOSTS: &[&str] = &[
    "localhost",
    "localhost.localdomain",
    "metadata.google.internal",
    "metadata.goog",
    "metadata",
    "instance-data",
];

const BLOCKED_HOST_SUFFIXES: &[&str] = &[".localhost", ".local", ".internal", ".home.arpa"];

/// Deployment SSRF policy protecting outbound provider requests (`NFR-SEC-009`, `NR-SRS-001 §14.2`).
#[derive(Debug, Clone)]
pub struct SsrfPolicy {
    pub allow_http: bool,
    pub allow_private_networks: bool,
    pub allowed_hosts: Vec<String>,
}

impl SsrfPolicy {
    /// Strict production-safe default: HTTPS-only, all private/loopback/metadata IPs blocked,
    /// redirects disabled.
    #[must_use]
    pub const fn strict() -> Self {
        Self {
            allow_http: false,
            allow_private_networks: false,
            allowed_hosts: Vec::new(),
        }
    }

    #[must_use]
    pub fn new(allow_http: bool, allow_private_networks: bool, allowed_hosts: Vec<String>) -> Self {
        Self {
            allow_http,
            allow_private_networks,
            allowed_hosts: allowed_hosts
                .into_iter()
                .map(|h| h.trim().to_ascii_lowercase())
                .filter(|h| !h.is_empty())
                .collect(),
        }
    }

    /// Explicit loopback policy for local contract and integration tests using mock servers.
    #[must_use]
    pub fn allow_loopback_for_tests() -> Self {
        Self {
            allow_http: true,
            allow_private_networks: true,
            allowed_hosts: vec!["127.0.0.1".to_owned(), "localhost".to_owned()],
        }
    }

    /// Synchronously validates URL syntax, scheme, embedded credentials, hostname blocklist, and
    /// literal IP ranges without issuing DNS queries.
    ///
    /// # Errors
    /// Returns [`CoreError::InvalidRequest`] if the URL violates SSRF safety rules.
    pub fn validate_url_syntax(
        &self,
        raw_url: &str,
    ) -> Result<(Url, String, u16, bool), CoreError> {
        let trimmed = raw_url.trim();
        if trimmed.is_empty() {
            return Err(CoreError::InvalidRequest(
                "Provider base_url must not be empty.".to_owned(),
            ));
        }

        let parsed = Url::parse(trimmed).map_err(|_| {
            CoreError::InvalidRequest("Provider base_url is not a valid URL.".to_owned())
        })?;

        if !parsed.username().is_empty() || parsed.password().is_some() {
            return Err(CoreError::InvalidRequest(
                "Provider base_url must not embed credentials.".to_owned(),
            ));
        }

        if parsed.query().is_some() || parsed.fragment().is_some() {
            return Err(CoreError::InvalidRequest(
                "Provider base_url must not include query strings or fragments.".to_owned(),
            ));
        }

        match parsed.scheme() {
            "https" => {}
            "http" if self.allow_http => {}
            "http" => {
                return Err(CoreError::InvalidRequest(
                    "Provider base_url must use https (plain http is disallowed by SSRF policy)."
                        .to_owned(),
                ));
            }
            scheme => {
                return Err(CoreError::InvalidRequest(format!(
                    "Provider base_url scheme '{scheme}' is not permitted."
                )));
            }
        }

        let host_raw = parsed.host_str().ok_or_else(|| {
            CoreError::InvalidRequest("Provider base_url is missing a host.".to_owned())
        })?;
        let host = host_raw
            .trim_start_matches('[')
            .trim_end_matches(']')
            .to_ascii_lowercase();
        let port = parsed.port_or_known_default().ok_or_else(|| {
            CoreError::InvalidRequest("Provider base_url has no valid port.".to_owned())
        })?;

        let host_explicitly_allowed = self.allowed_hosts.iter().any(|allowed| allowed == &host);
        let skip_private_checks = self.allow_private_networks || host_explicitly_allowed;

        if !skip_private_checks && is_blocked_hostname(&host) {
            return Err(CoreError::InvalidRequest(format!(
                "Provider base_url host '{host}' is blocked by SSRF policy."
            )));
        }

        if let Ok(ip) = host.parse::<IpAddr>() {
            if !skip_private_checks && is_blocked_ip(ip) {
                return Err(CoreError::InvalidRequest(
                    "Provider base_url points to a restricted or internal IP address.".to_owned(),
                ));
            }
        }

        Ok((parsed, host, port, skip_private_checks))
    }

    /// Validates syntax, resolves DNS, enforces IP blocklists on EVERY resolved address, and
    /// returns a [`ValidatedEndpoint`] suitable for IP-pinned outbound HTTP calls.
    ///
    /// # Errors
    /// Returns [`CoreError::InvalidRequest`] when blocked by SSRF rules or DNS fails.
    pub async fn validate_and_resolve(
        &self,
        raw_url: &str,
    ) -> Result<ValidatedEndpoint, CoreError> {
        let (parsed, host, port, skip_private_checks) = self.validate_url_syntax(raw_url)?;

        let resolved_addrs: Vec<SocketAddr> = if let Ok(ip) = host.parse::<IpAddr>() {
            vec![SocketAddr::new(ip, port)]
        } else {
            let addrs: Vec<SocketAddr> = tokio::net::lookup_host((host.as_str(), port))
                .await
                .map_err(|_| {
                    CoreError::InvalidRequest(format!(
                        "Failed to resolve provider base_url host '{host}'."
                    ))
                })?
                .collect();

            if addrs.is_empty() {
                return Err(CoreError::InvalidRequest(format!(
                    "Provider base_url host '{host}' resolved to no IP addresses."
                )));
            }

            if !skip_private_checks {
                for addr in &addrs {
                    if is_blocked_ip(addr.ip()) {
                        return Err(CoreError::InvalidRequest(format!(
                            "Provider base_url host '{host}' resolved to a restricted or internal IP address."
                        )));
                    }
                }
            }

            addrs
        };

        Ok(ValidatedEndpoint {
            base_url: parsed,
            host,
            port,
            resolved_addrs,
        })
    }
}

/// Validated provider endpoint with pre-resolved IPs for DNS rebinding protection.
#[derive(Debug, Clone)]
pub struct ValidatedEndpoint {
    pub base_url: Url,
    pub host: String,
    pub port: u16,
    pub resolved_addrs: Vec<SocketAddr>,
}

impl ValidatedEndpoint {
    /// Builds a hardened [`reqwest::Client`] with redirects disabled, validated IP pinning, and
    /// explicit connection/request timeouts (`NFR-SEC-009`, `NFR-REL-002`).
    ///
    /// # Errors
    /// Returns [`CoreError::Internal`] if the HTTP client cannot be constructed.
    pub fn build_http_client(&self, timeout: Duration) -> Result<Client, CoreError> {
        let connect_timeout = timeout.min(Duration::from_secs(10));
        let mut builder = Client::builder()
            .redirect(RedirectPolicy::none())
            .timeout(timeout)
            .connect_timeout(connect_timeout)
            .user_agent(concat!("neuroute/", env!("CARGO_PKG_VERSION")));

        // Pin DNS resolution when host is a domain name to prevent DNS rebinding TOCTOU.
        if self.host.parse::<IpAddr>().is_err() && !self.resolved_addrs.is_empty() {
            builder = builder.resolve_to_addrs(&self.host, &self.resolved_addrs);
        }

        builder
            .build()
            .map_err(|err| CoreError::Internal(format!("failed to build HTTP client: {err}")))
    }
}

fn is_blocked_hostname(host: &str) -> bool {
    let normalized = host.trim_end_matches('.');
    BLOCKED_EXACT_HOSTS.contains(&normalized)
        || BLOCKED_HOST_SUFFIXES
            .iter()
            .any(|suffix| normalized.ends_with(suffix))
}

/// Checks whether an IPv4 or IPv6 address (including IPv4-mapped IPv6) falls into loopback,
/// private, link-local, cloud metadata, CGNAT, multicast, broadcast, or reserved space.
#[must_use]
pub fn is_blocked_ip(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => {
            let [a, b, _, _] = v4.octets();
            v4.is_loopback()
                || v4.is_private()
                || v4.is_link_local()
                || v4.is_unspecified()
                || v4.is_broadcast()
                || v4.is_multicast()
                || v4.is_documentation()
                || a == 0 // 0.0.0.0/8 ("this network")
                || (a == 100 && (b & 0b1100_0000) == 64) // 100.64.0.0/10 (CGNAT)
                || (a == 198 && (b == 18 || b == 19)) // 198.18.0.0/15 (benchmarking)
                || a >= 240 // 240.0.0.0/4 (reserved)
        }
        IpAddr::V6(v6) => {
            if let Some(mapped_v4) = v6.to_ipv4_mapped() {
                return is_blocked_ip(IpAddr::V4(mapped_v4));
            }
            let segments = v6.segments();
            v6.is_loopback()
                || v6.is_unspecified()
                || v6.is_multicast()
                || (segments[0] & 0xfe00) == 0xfc00 // fc00::/7 (ULA, includes fd00:ec2::254)
                || (segments[0] & 0xffc0) == 0xfe80 // fe80::/10 (link-local)
                || (segments[0] == 0x2001 && segments[1] == 0x0db8) // documentation
        }
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod tests {
    use super::*;

    #[test]
    fn strict_policy_blocks_ssrf_targets() {
        let policy = SsrfPolicy::strict();

        let blocked_urls = [
            "http://api.openai.com/v1",
            "https://127.0.0.1/v1",
            "https://169.254.169.254/latest/meta-data",
            "https://10.0.0.1/v1",
            "https://172.16.0.10/v1",
            "https://192.168.1.50/v1",
            "https://100.64.0.1/v1",
            "https://0.0.0.0/v1",
            "https://[::1]/v1",
            "https://[::ffff:169.254.169.254]/v1",
            "https://[fd00:ec2::254]/latest",
            "https://[fe80::1]/v1",
            "https://localhost/v1",
            "https://sub.localhost/v1",
            "https://metadata.google.internal/computeMetadata/v1",
            "https://user:pass@api.openai.com/v1",
            "https://api.openai.com/v1?key=secret",
            "file:///etc/passwd",
        ];

        for url in blocked_urls {
            assert!(
                policy.validate_url_syntax(url).is_err(),
                "expected SSRF policy to reject '{url}'"
            );
        }
    }

    #[test]
    fn strict_policy_allows_public_https_endpoints() {
        let policy = SsrfPolicy::strict();
        assert!(policy
            .validate_url_syntax("https://api.openai.com/v1")
            .is_ok());
        assert!(policy
            .validate_url_syntax("https://api.anthropic.com")
            .is_ok());
        assert!(policy
            .validate_url_syntax("https://generativelanguage.googleapis.com")
            .is_ok());
        assert!(policy.validate_url_syntax("https://8.8.8.8/v1").is_ok());
    }

    #[test]
    fn explicit_allowlist_permits_configured_internal_host() {
        let policy = SsrfPolicy::new(true, false, vec!["ollama.internal".to_owned()]);
        assert!(policy
            .validate_url_syntax("http://ollama.internal:11434/v1")
            .is_ok());
        // Other internal hosts remain blocked.
        assert!(policy
            .validate_url_syntax("http://169.254.169.254/latest")
            .is_err());
    }
}
