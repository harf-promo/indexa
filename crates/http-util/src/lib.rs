//! Shared HTTP plumbing for Indexa's network adapters (`indexa-llm`, `indexa-embed`).
//!
//! One source of truth for client construction and transient-failure retry policy —
//! these were duplicated per adapter crate and had already started to require
//! synchronized edits. Kept out of `indexa-core` on purpose: core is network-free.

/// Build a reqwest client with a finite request + connect timeout, shared by every
/// network adapter. Without a timeout a stalled endpoint (no FIN, no bytes) hangs the
/// call indefinitely — and these run inside the indexing worker and web/MCP request
/// paths. `expect` is appropriate: `build()` only fails on unrecoverable rustls TLS
/// init, and never silently yields a no-timeout client (unlike `.unwrap_or_default()`).
pub fn http_client(timeout_secs: u64) -> reqwest::Client {
    reqwest::Client::builder()
        .timeout(std::time::Duration::from_secs(timeout_secs))
        .connect_timeout(std::time::Duration::from_secs(10))
        .build()
        .expect("building reqwest client (rustls TLS init)")
}

/// Like [`http_client`], but with a `User-Agent` header — for provider-neutral network
/// adapters that talk to a public API/CDN identifying themselves as Indexa (GitHub
/// releases, the remote plugin directory), as opposed to [`http_client`]'s LLM/embed
/// providers, which don't send one.
///
/// Unlike `http_client`, this returns a `Result` rather than panicking on a build
/// failure: its current caller (the remote plugin directory fetch) is an explicitly
/// best-effort, falls-back-to-a-local-copy operation — a rustls TLS-init failure in a
/// minimal/headless environment must be a recoverable `Err`, not a process-crashing
/// panic, so the caller's existing fallback-to-embedded-list path actually triggers.
pub fn http_client_with_user_agent(
    timeout_secs: u64,
    user_agent: &str,
) -> reqwest::Result<reqwest::Client> {
    reqwest::Client::builder()
        .user_agent(user_agent)
        .timeout(std::time::Duration::from_secs(timeout_secs))
        .connect_timeout(std::time::Duration::from_secs(10))
        .build()
}

/// IPv4 ranges an outbound "fetch a user-supplied URL" request must never reach (`(network,
/// prefix length)`): everything that is not ordinary public unicast.
const BLOCKED_V4: &[(std::net::Ipv4Addr, u32)] = {
    use std::net::Ipv4Addr as A;
    &[
        (A::new(0, 0, 0, 0), 8),       // "this network", incl. unspecified 0.0.0.0
        (A::new(10, 0, 0, 0), 8),      // private (RFC 1918)
        (A::new(100, 64, 0, 0), 10),   // CGNAT shared address space (RFC 6598)
        (A::new(127, 0, 0, 0), 8),     // loopback
        (A::new(169, 254, 0, 0), 16),  // link-local, incl. cloud metadata 169.254.169.254
        (A::new(172, 16, 0, 0), 12),   // private (RFC 1918)
        (A::new(192, 0, 0, 0), 24),    // IETF protocol assignments (RFC 6890)
        (A::new(192, 0, 2, 0), 24),    // TEST-NET-1 documentation
        (A::new(192, 31, 196, 0), 24), // AS112-v4 (RFC 7535)
        (A::new(192, 52, 193, 0), 24), // AMT (RFC 7450)
        (A::new(192, 88, 99, 0), 24),  // deprecated 6to4 relay anycast (RFC 7526)
        (A::new(192, 168, 0, 0), 16),  // private (RFC 1918)
        (A::new(192, 175, 48, 0), 24), // AS112 direct delegation (RFC 7534)
        (A::new(198, 18, 0, 0), 15),   // benchmarking (RFC 2544)
        (A::new(198, 51, 100, 0), 24), // TEST-NET-2 documentation
        (A::new(203, 0, 113, 0), 24),  // TEST-NET-3 documentation
        (A::new(224, 0, 0, 0), 4),     // multicast
        (A::new(240, 0, 0, 0), 4),     // reserved, incl. broadcast 255.255.255.255
    ]
};

/// IPv6 ranges blocked outright. Prefixes that embed an IPv4 address a client really reaches
/// (IPv4-mapped `::ffff:0:0/96`, NAT64 `64:ff9b::/96`, 6to4 `2002::/16`) are not listed here:
/// [`ip_is_blocked`] checks the embedded IPv4 address instead, so DNS64/NAT64 networks still reach
/// public sites while `64:ff9b::7f00:1` (= 127.0.0.1) stays blocked.
const BLOCKED_V6: &[(std::net::Ipv6Addr, u32)] = {
    use std::net::Ipv6Addr as A;
    &[
        (A::new(0, 0, 0, 0, 0, 0, 0, 0), 96), // IPv4-compatible (deprecated), incl. :: and ::1
        (A::new(0x64, 0xff9b, 1, 0, 0, 0, 0, 0), 48), // local-use NAT64 (RFC 8215)
        (A::new(0x100, 0, 0, 0, 0, 0, 0, 0), 64), // discard-only (RFC 6666)
        (A::new(0x100, 0, 0, 1, 0, 0, 0, 0), 64), // dummy prefix (RFC 9780)
        (A::new(0x2001, 0, 0, 0, 0, 0, 0, 0), 32), // Teredo
        (A::new(0x2001, 1, 0, 0, 0, 0, 0, 0), 32), // PCP/TURN/DNS-SD anycast (RFC 7723, 8155, 9665)
        (A::new(0x2001, 2, 0, 0, 0, 0, 0, 0), 48), // benchmarking (RFC 5180)
        (A::new(0x2001, 3, 0, 0, 0, 0, 0, 0), 32), // AMT (RFC 7450)
        (A::new(0x2001, 4, 0x112, 0, 0, 0, 0, 0), 48), // AS112-v6 (RFC 7535)
        (A::new(0x2001, 0x10, 0, 0, 0, 0, 0, 0), 28), // ORCHID (deprecated, RFC 4843)
        (A::new(0x2001, 0x20, 0, 0, 0, 0, 0, 0), 28), // ORCHIDv2 (RFC 7343)
        (A::new(0x2001, 0x30, 0, 0, 0, 0, 0, 0), 28), // Drone Remote ID DETs (RFC 9374)
        (A::new(0x2001, 0xdb8, 0, 0, 0, 0, 0, 0), 32), // documentation
        (A::new(0x2620, 0x4f, 0x8000, 0, 0, 0, 0, 0), 48), // AS112 direct delegation (RFC 7534)
        (A::new(0x3fff, 0, 0, 0, 0, 0, 0, 0), 20), // documentation (RFC 9637)
        (A::new(0x5f00, 0, 0, 0, 0, 0, 0, 0), 16), // SRv6 SIDs (RFC 9602)
        (A::new(0xfc00, 0, 0, 0, 0, 0, 0, 0), 7), // unique-local
        (A::new(0xfe80, 0, 0, 0, 0, 0, 0, 0), 10), // link-local
        (A::new(0xfec0, 0, 0, 0, 0, 0, 0, 0), 10), // site-local (deprecated)
        (A::new(0xff00, 0, 0, 0, 0, 0, 0, 0), 8), // multicast
    ]
};

/// An IP an outbound "fetch a user-supplied URL" request must never reach — the SSRF blocklist
/// ([`BLOCKED_V4`], [`BLOCKED_V6`], and any IPv4 address embedded in an IPv4-mapped, NAT64 or 6to4
/// IPv6 address). Keeps a benign-looking URL from being used to reach internal services or the
/// cloud metadata endpoint.
fn ip_is_blocked(ip: std::net::IpAddr) -> bool {
    use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};
    match ip {
        IpAddr::V4(v4) => BLOCKED_V4.iter().any(|&(net, len)| {
            (u32::from(v4) ^ u32::from(net))
                .checked_shr(32 - len)
                .unwrap_or(0)
                == 0
        }),
        IpAddr::V6(v6) => {
            let bits = u128::from(v6);
            let in_prefix = |net: Ipv6Addr, len: u32| {
                (bits ^ u128::from(net)).checked_shr(128 - len).unwrap_or(0) == 0
            };
            let s = v6.segments();
            let embedded = if in_prefix(Ipv6Addr::new(0, 0, 0, 0, 0, 0xffff, 0, 0), 96)
                || in_prefix(Ipv6Addr::new(0x64, 0xff9b, 0, 0, 0, 0, 0, 0), 96)
            {
                // IPv4-mapped / NAT64: the IPv4 address is the low 32 bits.
                Some(Ipv4Addr::from(bits as u32))
            } else if s[0] == 0x2002 {
                // 6to4: the IPv4 address is bits 16..48.
                Some(Ipv4Addr::from(((s[1] as u32) << 16) | s[2] as u32))
            } else {
                None
            };
            BLOCKED_V6.iter().any(|&(net, len)| in_prefix(net, len))
                || embedded.is_some_and(|e| ip_is_blocked(IpAddr::V4(e)))
        }
    }
}

/// Why a user-supplied fetch target was refused. Returned by the guarded client's DNS resolver, so
/// it travels inside the `reqwest::Error` source chain; [`send_with_retry`] looks for it there and
/// never retries a refusal.
#[derive(Debug)]
struct SsrfBlocked(String);

impl std::fmt::Display for SsrfBlocked {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for SsrfBlocked {}

/// The guarded client's DNS lookup said the user-supplied host does not exist
/// ([`is_no_such_host`]). Final like [`SsrfBlocked`]: a mistyped or nonexistent host fails fast
/// instead of being retried with backoff. Any other lookup failure stays a plain, retryable I/O
/// error.
#[derive(Debug)]
struct Unresolvable {
    host: String,
    source: std::io::Error,
}

impl std::fmt::Display for Unresolvable {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "could not resolve {}", self.host)
    }
}

impl std::error::Error for Unresolvable {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        Some(&self.source)
    }
}

/// Does `err`'s source chain contain a `T`?
fn chain_has<T: std::error::Error + 'static>(err: &(dyn std::error::Error + 'static)) -> bool {
    let mut cur = Some(err);
    while let Some(e) = cur {
        if e.is::<T>() {
            return true;
        }
        cur = e.source();
    }
    false
}

/// Does `err`'s source chain contain an [`SsrfBlocked`] refusal?
fn is_ssrf_block(err: &(dyn std::error::Error + 'static)) -> bool {
    chain_has::<SsrfBlocked>(err)
}

/// Is `err` a refusal by [`ssrf_guarded_client`]'s guard (a blocked resolution or redirect hop),
/// as opposed to a network failure? Lets callers word their error for a deliberate block.
pub fn is_ssrf_refusal(err: &reqwest::Error) -> bool {
    is_ssrf_block(err)
}

/// Did `err` fail before any server answered — a connect error (refused, unreachable, a failed
/// lookup, a TLS handshake) or a timeout — rather than a deliberate SSRF refusal or a bad response
/// from a server that was reached? Only this kind of failure can be caused by
/// [`ssrf_guarded_client`] bypassing a configured proxy, so callers use it to decide whether to
/// mention one.
pub fn is_direct_connect_failure(err: &reqwest::Error) -> bool {
    (err.is_connect() || err.is_timeout()) && !is_ssrf_block(err)
}

/// Is a failed host lookup a definitive "no such host" answer rather than a transient failure?
///
/// `std`'s resolver gives no typed kind for this. On Unix a `getaddrinfo` failure carries only the
/// `gai_strerror` text, so this matches the `EAI_NONAME` / `EAI_NODATA` strings of glibc, musl and
/// macOS; on Windows the raw `WSAHOST_NOT_FOUND` / `WSANO_DATA` codes. Everything else, including
/// `EAI_AGAIN` ("Temporary failure in name resolution"), `EAI_FAIL`, timeouts, and a message
/// translated by a non-English glibc locale, is treated as transient, so the worst a miss costs is
/// a retry.
fn is_no_such_host(err: &std::io::Error) -> bool {
    const NOT_FOUND: [&str; 5] = [
        "name or service not known",                    // glibc EAI_NONAME
        "no address associated with hostname",          // glibc EAI_NODATA
        "name does not resolve",                        // musl EAI_NONAME
        "name has no usable address",                   // musl EAI_NODATA
        "nodename nor servname provided, or not known", // macOS/BSD EAI_NONAME
    ];
    // WSAHOST_NOT_FOUND, WSANO_DATA.
    if cfg!(windows) && matches!(err.raw_os_error(), Some(11001 | 11004)) {
        return true;
    }
    let msg = err.to_string().to_ascii_lowercase();
    NOT_FOUND.iter().any(|m| msg.contains(m))
}

/// Accept a host's resolved addresses only if there is at least one and NONE is blocked — a mixed
/// answer is refused outright rather than filtered, so an attacker can't rely on connection
/// fallback from a dead public address to a live private one.
fn vet_resolved(
    host: &str,
    addrs: Vec<std::net::IpAddr>,
) -> Result<Vec<std::net::IpAddr>, SsrfBlocked> {
    if addrs.is_empty() {
        return Err(SsrfBlocked(format!("{host} did not resolve")));
    }
    if let Some(ip) = addrs.iter().find(|ip| ip_is_blocked(**ip)) {
        return Err(SsrfBlocked(format!(
            "{host} resolves to a non-public address ({ip}); blocked to prevent SSRF into \
             loopback/link-local/private ranges"
        )));
    }
    Ok(addrs)
}

/// Reserved local, link-local, and well-known cloud metadata hostnames that can never be valid
/// public web targets. Rejecting them syntactically fails fast before `getaddrinfo` on direct
/// fetches and closes loopback/mDNS/metadata hostname bypasses without relying on DNS.
fn is_reserved_local_hostname(host: &str) -> bool {
    let normalized = host.trim_end_matches('.');
    if normalized.is_empty() {
        return true;
    }
    let lower = normalized.to_ascii_lowercase();
    matches!(
        lower.as_str(),
        "localhost" | "local" | "metadata.google.internal" | "instance-data"
    ) || lower.ends_with(".localhost")
        || lower.ends_with(".local")
}

/// Validate a URL for an outbound fetch of a **user-supplied** target without touching DNS:
/// `http`/`https` only, a host must be present, an IP-literal host (incl. forms like
/// `http://2130706433/`, which the URL parser normalises to `127.0.0.1`) must not be in a blocked
/// range ([`ip_is_blocked`]), and reserved local/metadata hostnames (`localhost`, `*.localhost`,
/// `local`, `*.local`, `metadata.google.internal`, `instance-data`) are refused syntactically.
/// Returns a human-readable reason on refusal.
///
/// All other hostnames are deliberately NOT resolved here: resolving now and letting the client
/// resolve again at connect time is a DNS-rebinding window. [`ssrf_guarded_client`]'s resolver
/// vets the addresses it actually connects to. The shared [`http_client`] applies none of this
/// (provider endpoints come from trusted config).
pub fn validate_public_url(url: &reqwest::Url) -> Result<(), String> {
    match url.scheme() {
        "http" | "https" => {}
        other => return Err(format!("refusing non-http(s) URL scheme '{other}'")),
    }
    let host = url.host_str().ok_or_else(|| "URL has no host".to_owned())?;
    // `host_str` brackets IPv6 literals; IPv4 literals are already normalised to dotted-quad.
    let Ok(ip) = host
        .trim_start_matches('[')
        .trim_end_matches(']')
        .parse::<std::net::IpAddr>()
    else {
        if is_reserved_local_hostname(host) {
            return Err(format!(
                "'{host}' is a reserved local/metadata hostname; blocked to prevent SSRF into \
                 loopback/link-local/metadata services"
            ));
        }
        return Ok(()); // a hostname — vetted at connect time by the guarded resolver
    };
    if ip_is_blocked(ip) {
        return Err(format!(
            "{ip} is a non-public address; blocked to prevent SSRF into loopback/link-local/private \
             ranges"
        ));
    }
    Ok(())
}

/// Parse + [`validate_public_url`] a URL string (used on the initial fetch target).
pub fn validate_public_url_str(url: &str) -> Result<(), String> {
    let parsed = reqwest::Url::parse(url).map_err(|e| format!("invalid URL '{url}': {e}"))?;
    validate_public_url(&parsed)
}

/// Host → addresses lookup behind [`SsrfGuardResolver`]: the system resolver in production, a stub
/// in tests.
type Lookup = std::sync::Arc<
    dyn Fn(
            String,
        ) -> std::pin::Pin<
            Box<dyn std::future::Future<Output = std::io::Result<Vec<std::net::IpAddr>>> + Send>,
        > + Send
        + Sync,
>;

fn system_lookup() -> Lookup {
    std::sync::Arc::new(|host: String| {
        Box::pin(async move {
            Ok(tokio::net::lookup_host((host.as_str(), 0))
                .await?
                .map(|sa| sa.ip())
                .collect())
        })
    })
}

/// The guarded client's DNS resolver: resolves a host ONCE, [`vet_resolved`]s every address, and
/// hands reqwest exactly those vetted addresses to connect to — so there is no second lookup an
/// attacker's DNS could answer differently (rebinding). Every hostname connection goes through it,
/// including redirect hops; IP-literal hosts skip DNS and are vetted by the redirect policy.
struct SsrfGuardResolver {
    lookup: Lookup,
}

impl reqwest::dns::Resolve for SsrfGuardResolver {
    fn resolve(&self, name: reqwest::dns::Name) -> reqwest::dns::Resolving {
        let host = name.as_str().to_owned();
        let lookup = (self.lookup)(host.clone());
        Box::pin(async move {
            // A lookup failure is not an SSRF refusal. A definitive "no such host" is final; any
            // other failure (a DNS blip, a resolver timeout) stays a plain, retryable I/O error.
            let addrs = lookup
                .await
                .map_err(|e| -> Box<dyn std::error::Error + Send + Sync> {
                    if is_no_such_host(&e) {
                        Box::new(Unresolvable {
                            host: host.clone(),
                            source: e,
                        })
                    } else {
                        Box::new(std::io::Error::new(
                            e.kind(),
                            format!("resolving {host}: {e}"),
                        ))
                    }
                })?;
            let vetted = vet_resolved(&host, addrs)?;
            let addrs: reqwest::dns::Addrs = Box::new(
                vetted
                    .into_iter()
                    .map(|ip| std::net::SocketAddr::new(ip, 0)),
            );
            Ok(addrs)
        })
    }
}

/// A reqwest client for fetching **user-supplied** URLs (`pack add-url`): finite timeouts, a
/// DNS resolver that vets and pins every address it connects to ([`SsrfGuardResolver`]), and a
/// redirect policy that [`validate_public_url`]s EVERY hop (capped at 5), so a benign first host
/// can't `3xx` to `169.254.169.254` / `localhost` / an internal service. Proxies are disabled: a
/// proxy resolves the target itself, out of the guard's sight. Kept separate from [`http_client`] —
/// mutating the shared client's redirect policy would break the legitimate redirects every LLM/embed
/// provider relies on.
pub fn ssrf_guarded_client(timeout_secs: u64) -> reqwest::Client {
    ssrf_guarded_client_with_lookup(timeout_secs, system_lookup())
}

/// The redirect policy shared by the direct and the proxied user-URL clients, so they cannot
/// drift: at most 5 hops, and every hop must pass [`validate_public_url`].
fn ssrf_redirect_policy() -> reqwest::redirect::Policy {
    reqwest::redirect::Policy::custom(|attempt| {
        if attempt.previous().len() >= MAX_REDIRECT_REQUESTS {
            return attempt.error(format!("too many redirects (max {MAX_REDIRECT_REQUESTS})"));
        }
        match validate_public_url(attempt.url()) {
            Ok(()) => attempt.follow(),
            Err(reason) => attempt.error(SsrfBlocked(reason)),
        }
    })
}

/// [`ssrf_guarded_client`] with an explicit lookup ([`system_target_lookup`] in production, a stub
/// in tests).
pub fn ssrf_guarded_client_with_lookup(timeout_secs: u64, lookup: Lookup) -> reqwest::Client {
    reqwest::Client::builder()
        .timeout(std::time::Duration::from_secs(timeout_secs))
        .connect_timeout(std::time::Duration::from_secs(10))
        .redirect(ssrf_redirect_policy())
        .dns_resolver(SsrfGuardResolver { lookup })
        .no_proxy()
        .build()
        .expect("building SSRF-guarded reqwest client (rustls TLS init)")
}

/// The most URLs one user-URL fetch may request: the initial URL plus 4 followed redirects.
/// Shared by the direct client's redirect policy and the proxied fetch's own redirect loop.
const MAX_REDIRECT_REQUESTS: usize = 5;

/// Check an opt-in `[sources] proxy_url`: only `http://` or `https://` with a host, and only a
/// value that reqwest's own proxy parser (hyper-util's `Matcher`) accepts. Returns the URL to hand
/// to reqwest, rebuilt from scheme, userinfo, host and port only (a path, query or fragment means
/// nothing to a proxy and could push the value past what that parser accepts), and a display form
/// with the credentials stripped (`scheme://host:port`), safe to print. Error messages are fixed
/// strings: they never echo any part of the raw value, which may carry `user:pass@`.
pub fn validate_proxy_url(raw: &str) -> Result<(reqwest::Url, String), String> {
    const INVALID: &str = "[sources] proxy_url is not a valid http:// or https:// proxy URL";
    let url = reqwest::Url::parse(raw.trim()).map_err(|_| INVALID.to_owned())?;
    let scheme = url.scheme();
    if scheme != "http" && scheme != "https" {
        // Never echo the scheme: in `user:pass@host` (no scheme), the parser reads the
        // username as the scheme.
        return Err("[sources] proxy_url must start with http:// or https://".to_owned());
    }
    let host = url
        .host_str()
        .filter(|h| !h.is_empty())
        .ok_or_else(|| "[sources] proxy_url has no host".to_owned())?;
    let port = url
        .port_or_known_default()
        .ok_or_else(|| "[sources] proxy_url has no port".to_owned())?;
    let userinfo = match (url.username(), url.password()) {
        ("", None) => String::new(),
        (user, None) => format!("{user}@"),
        (user, Some(pass)) => format!("{user}:{pass}@"),
    };
    let proxy = reqwest::Url::parse(&format!("{scheme}://{userinfo}{host}:{port}/"))
        .map_err(|_| INVALID.to_owned())?;
    if !reqwest_uses_proxy(&proxy) {
        return Err(
            "[sources] proxy_url cannot be used as a proxy (too long, or not a plain \
             scheme://[user:pass@]host:port address)"
                .to_owned(),
        );
    }
    Ok((proxy, format!("{scheme}://{host}:{port}")))
}

/// Would reqwest route both `http` and `https` requests through `proxy`? reqwest hands the
/// proxy's string form to hyper-util's `Matcher`, which reparses it as an `http::Uri` and silently
/// drops a proxy it cannot parse, after which the request goes out directly. Running the same
/// matcher here turns that silent fallback into a refusal.
fn reqwest_uses_proxy(proxy: &reqwest::Url) -> bool {
    let matcher = hyper_util::client::proxy::matcher::Matcher::builder()
        .all(String::from(proxy.clone()))
        .build();
    ["http://example.com/", "https://example.com/"]
        .iter()
        .all(|dst| {
            dst.parse::<http::Uri>()
                .ok()
                .and_then(|dst| matcher.intercept(&dst))
                .is_some()
        })
}

/// An explicit, operator-configured proxy (`[sources] proxy_url`, already checked by
/// [`validate_proxy_url`]) for [`proxied_get_vetted`]. It never hands a target host name to the
/// proxy: each request opens a `CONNECT <vetted-ip>:<port>` tunnel to an address this machine has
/// already resolved and vetted, then speaks HTTP/1.1 over the tunnel itself (TLS to the target
/// host name for `https://`, so the certificate is still checked against the name). The proxy
/// therefore cannot resolve the name differently (DNS rebinding) and connect somewhere else. No
/// ambient `*_PROXY`/`NO_PROXY` variable is read, and the only socket opened is to the proxy.
pub struct PinnedProxy {
    host: String,
    port: u16,
    tls: bool,
    authorization: Option<String>,
    timeout: std::time::Duration,
    tls_config: std::sync::Arc<rustls::ClientConfig>,
}

impl std::fmt::Debug for PinnedProxy {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        // Never the credentials.
        f.debug_struct("PinnedProxy")
            .field("host", &self.host)
            .field("port", &self.port)
            .field("tls", &self.tls)
            .finish_non_exhaustive()
    }
}

/// Build a [`PinnedProxy`] from a URL returned by [`validate_proxy_url`]. Errors are fixed strings.
pub fn pinned_proxy(timeout_secs: u64, proxy_url: &reqwest::Url) -> Result<PinnedProxy, String> {
    use base64::Engine as _;
    let host = proxy_url
        .host_str()
        .filter(|h| !h.is_empty())
        .ok_or_else(|| "[sources] proxy_url has no host".to_owned())?
        .trim_start_matches('[')
        .trim_end_matches(']')
        .to_owned();
    let port = proxy_url
        .port_or_known_default()
        .ok_or_else(|| "[sources] proxy_url has no port".to_owned())?;
    let authorization =
        (!proxy_url.username().is_empty() || proxy_url.password().is_some()).then(|| {
            let decode = |s: &str| {
                percent_encoding::percent_decode_str(s)
                    .decode_utf8_lossy()
                    .into_owned()
            };
            let pair = format!(
                "{}:{}",
                decode(proxy_url.username()),
                proxy_url.password().map(decode).unwrap_or_default()
            );
            format!(
                "Basic {}",
                base64::engine::general_purpose::STANDARD.encode(pair)
            )
        });
    let tls_config = web_tls_config()
        .map_err(|_| "building the proxied web-fetch TLS configuration failed".to_owned())?;
    Ok(PinnedProxy {
        host,
        port,
        tls: proxy_url.scheme() == "https",
        authorization,
        timeout: std::time::Duration::from_secs(timeout_secs),
        tls_config,
    })
}

/// The TLS configuration reqwest itself builds with its `rustls` feature: the installed default
/// crypto provider or aws-lc-rs, safe default protocol versions, and the platform verifier.
fn web_tls_config() -> Result<std::sync::Arc<rustls::ClientConfig>, rustls::Error> {
    let provider = rustls::crypto::CryptoProvider::get_default()
        .cloned()
        .unwrap_or_else(|| std::sync::Arc::new(rustls::crypto::aws_lc_rs::default_provider()));
    let verifier = rustls_platform_verifier::Verifier::new(provider.clone())?;
    let config = rustls::ClientConfig::builder_with_provider(provider)
        .with_safe_default_protocol_versions()?
        .dangerous()
        .with_custom_certificate_verifier(std::sync::Arc::new(verifier))
        .with_no_client_auth();
    Ok(std::sync::Arc::new(config))
}

/// Any byte stream the tunnel can run over: TCP, TLS to the proxy, TLS to the target inside it.
trait TunnelIo: tokio::io::AsyncRead + tokio::io::AsyncWrite + Send + Unpin {}
impl<T: tokio::io::AsyncRead + tokio::io::AsyncWrite + Send + Unpin> TunnelIo for T {}
type BoxIo = Box<dyn TunnelIo>;

/// One failed attempt: worth retrying, or final. Messages are fixed text plus status codes, error
/// kinds and the vetted IP; never the proxy URL or its credentials.
enum HopError {
    Retryable(String),
    Final(String),
}

/// The most bytes of a proxy's `CONNECT` response head to read before giving up.
const MAX_CONNECT_HEAD: usize = 8 * 1024;

impl PinnedProxy {
    /// Open a tunnel through the proxy to exactly `dst`. The `CONNECT` line and its `Host` carry
    /// only the IP and port, never a host name.
    async fn open_tunnel(&self, dst: std::net::SocketAddr) -> Result<BoxIo, HopError> {
        use tokio::io::AsyncWriteExt as _;
        let tcp = tokio::net::TcpStream::connect((self.host.as_str(), self.port))
            .await
            .map_err(|e| {
                HopError::Retryable(format!("could not connect to the proxy ({})", e.kind()))
            })?;
        let _ = tcp.set_nodelay(true);
        let mut io: BoxIo = Box::new(tcp);
        if self.tls {
            io = self.tls_wrap(io, &self.host, "the proxy").await?;
        }
        let authority = dst.to_string();
        let mut head = format!("CONNECT {authority} HTTP/1.1\r\nHost: {authority}\r\n");
        if let Some(auth) = &self.authorization {
            head.push_str("Proxy-Authorization: ");
            head.push_str(auth);
            head.push_str("\r\n");
        }
        head.push_str("\r\n");
        let sent = async {
            io.write_all(head.as_bytes()).await?;
            io.flush().await
        };
        sent.await.map_err(|e| {
            HopError::Retryable(format!(
                "sending the tunnel request to the proxy failed ({})",
                e.kind()
            ))
        })?;
        let status = read_connect_status(&mut io).await?;
        if !(200..300).contains(&status) {
            let msg = format!("the proxy refused the tunnel to {authority} (HTTP {status})");
            return Err(if is_retryable_status(status) {
                HopError::Retryable(msg)
            } else {
                HopError::Final(msg)
            });
        }
        Ok(io)
    }

    /// TLS over `io`, with the certificate checked against `name`.
    async fn tls_wrap(&self, io: BoxIo, name: &str, what: &str) -> Result<BoxIo, HopError> {
        let server_name = rustls::pki_types::ServerName::try_from(name.to_owned())
            .map_err(|_| HopError::Final(format!("{what} host is not a valid TLS server name")))?;
        let tls = tokio_rustls::TlsConnector::from(self.tls_config.clone())
            .connect(server_name, io)
            .await
            .map_err(|e| HopError::Final(format!("TLS handshake with {what} failed: {e}")))?;
        Ok(Box::new(tls))
    }

    /// One attempt: a tunnel to the first vetted address the proxy accepts, then the request.
    async fn send_once(
        &self,
        target: &reqwest::Url,
        addrs: &[std::net::IpAddr],
        user_agent: &str,
    ) -> Result<http::Response<hyper::body::Incoming>, HopError> {
        let port = target
            .port_or_known_default()
            .ok_or_else(|| HopError::Final("URL has no port".to_owned()))?;
        let mut last = HopError::Final("no vetted address to connect to".to_owned());
        for ip in addrs {
            match self.open_tunnel(std::net::SocketAddr::new(*ip, port)).await {
                Ok(io) => return self.request_over(io, target, user_agent).await,
                Err(e @ HopError::Final(_)) => return Err(e),
                Err(e) => last = e,
            }
        }
        Err(last)
    }

    /// GET `target` over an open tunnel (TLS to the target host name first for `https://`).
    async fn request_over(
        &self,
        io: BoxIo,
        target: &reqwest::Url,
        user_agent: &str,
    ) -> Result<http::Response<hyper::body::Incoming>, HopError> {
        let host = target
            .host_str()
            .ok_or_else(|| HopError::Final("URL has no host".to_owned()))?;
        let io = if target.scheme() == "https" {
            let name = host.trim_start_matches('[').trim_end_matches(']');
            self.tls_wrap(io, name, "the target").await?
        } else {
            io
        };
        let (mut sender, conn) =
            hyper::client::conn::http1::handshake(hyper_util::rt::TokioIo::new(io))
                .await
                .map_err(|e| {
                    HopError::Retryable(format!("HTTP handshake over the proxy tunnel failed: {e}"))
                })?;
        tokio::spawn(async move {
            let _ = conn.await;
        });
        let mut path = target.path().to_owned();
        if let Some(query) = target.query() {
            path.push('?');
            path.push_str(query);
        }
        let host_header = match target.port() {
            Some(port) => format!("{host}:{port}"),
            None => host.to_owned(),
        };
        let req = http::Request::get(path)
            .header(http::header::HOST, host_header)
            .header(http::header::USER_AGENT, user_agent)
            .header(http::header::ACCEPT, "*/*")
            .body(String::new())
            .map_err(|_| HopError::Final("could not build the request".to_owned()))?;
        sender
            .send_request(req)
            .await
            .map_err(|e| HopError::Retryable(format!("request over the proxy tunnel failed: {e}")))
    }

    /// [`Self::send_once`] with [`send_with_retry`]'s policy: retryable statuses and transient
    /// failures are retried, with the first attempt sharing the DNS lookup's deadline and later
    /// attempts each within the configured timeout, always to the same vetted addresses. Returns
    /// the response and the attempt's deadline (which the body read keeps).
    async fn send_with_retry(
        &self,
        target: &reqwest::Url,
        addrs: &[std::net::IpAddr],
        user_agent: &str,
        max_retries: u32,
        first_deadline: tokio::time::Instant,
    ) -> Result<(http::Response<hyper::body::Incoming>, tokio::time::Instant), ProxiedFetchError>
    {
        let mut attempt = 0u32;
        loop {
            let deadline = if attempt == 0 {
                first_deadline
            } else {
                tokio::time::Instant::now() + self.timeout
            };
            let result =
                match tokio::time::timeout_at(deadline, self.send_once(target, addrs, user_agent))
                    .await
                {
                    Ok(result) => result,
                    Err(_) => Err(HopError::Retryable(format!(
                        "timed out after {}s",
                        self.timeout.as_secs()
                    ))),
                };
            match result {
                Ok(resp)
                    if attempt < max_retries && is_retryable_status(resp.status().as_u16()) =>
                {
                    let retry_after = resp
                        .headers()
                        .get(http::header::RETRY_AFTER)
                        .and_then(|v| v.to_str().ok())
                        .and_then(|v| v.parse::<u64>().ok())
                        .map(std::time::Duration::from_secs);
                    drop(resp);
                    tokio::time::sleep(backoff_delay(attempt, retry_after)).await;
                    attempt += 1;
                }
                Ok(resp) => return Ok((resp, deadline)),
                Err(HopError::Retryable(_)) if attempt < max_retries => {
                    tokio::time::sleep(backoff_delay(attempt, None)).await;
                    attempt += 1;
                }
                Err(HopError::Retryable(msg) | HopError::Final(msg)) => {
                    return Err(ProxiedFetchError::Request(msg))
                }
            }
        }
    }
}

/// Read a proxy's `CONNECT` response head one byte at a time (so no tunnel byte is consumed),
/// at most [`MAX_CONNECT_HEAD`] bytes, and return its status code. The head's text is never
/// returned or put into an error.
async fn read_connect_status(io: &mut BoxIo) -> Result<u16, HopError> {
    use tokio::io::AsyncReadExt as _;
    let mut head = Vec::with_capacity(256);
    let mut byte = [0u8; 1];
    while !head.ends_with(b"\r\n\r\n") {
        if head.len() >= MAX_CONNECT_HEAD {
            return Err(HopError::Final(
                "the proxy's tunnel response head is too large".to_owned(),
            ));
        }
        let n = io.read(&mut byte).await.map_err(|e| {
            HopError::Retryable(format!(
                "reading the proxy's tunnel response failed ({})",
                e.kind()
            ))
        })?;
        if n == 0 {
            return Err(HopError::Retryable(
                "the proxy closed the connection during the tunnel handshake".to_owned(),
            ));
        }
        head.push(byte[0]);
    }
    let line = head.split(|b| *b == b'\n').next().unwrap_or_default();
    let line = std::str::from_utf8(line).unwrap_or_default();
    let mut parts = line.split_whitespace();
    match (
        parts.next(),
        parts.next().and_then(|code| code.parse::<u16>().ok()),
    ) {
        (Some(version), Some(status)) if version.starts_with("HTTP/1.") => Ok(status),
        _ => Err(HopError::Final(
            "the proxy sent an invalid tunnel response".to_owned(),
        )),
    }
}

/// A response body that fails once the attempt's deadline passes, so the whole proxied fetch
/// (tunnel, TLS, response head and body) stays within the configured timeout, as reqwest's own
/// timeout does for the direct client.
struct DeadlineBody {
    inner: hyper::body::Incoming,
    deadline: std::pin::Pin<Box<tokio::time::Sleep>>,
    secs: u64,
}

impl http_body::Body for DeadlineBody {
    type Data = <hyper::body::Incoming as http_body::Body>::Data;
    type Error = Box<dyn std::error::Error + Send + Sync>;

    fn poll_frame(
        mut self: std::pin::Pin<&mut Self>,
        cx: &mut std::task::Context<'_>,
    ) -> std::task::Poll<Option<Result<http_body::Frame<Self::Data>, Self::Error>>> {
        let this = &mut *self;
        if std::future::Future::poll(this.deadline.as_mut(), cx).is_ready() {
            let msg = format!("reading the response body timed out after {}s", this.secs);
            return std::task::Poll::Ready(Some(Err(msg.into())));
        }
        std::pin::Pin::new(&mut this.inner)
            .poll_frame(cx)
            .map_err(Into::into)
    }

    fn is_end_stream(&self) -> bool {
        self.inner.is_end_stream()
    }

    fn size_hint(&self) -> http_body::SizeHint {
        self.inner.size_hint()
    }
}

/// Why a [`proxied_get_vetted`] fetch failed.
#[derive(Debug)]
pub enum ProxiedFetchError {
    /// The target or a redirect hop was refused locally before the proxy saw it: a non-http(s)
    /// scheme, a blocked IP literal, a `localhost`/`.local`/metadata name, or a host name that
    /// resolves locally to a private, loopback, link-local or metadata address. Final.
    Refused(String),
    /// The target's host name did not resolve locally, so its addresses could not be checked.
    Unresolved(String),
    /// More than [`MAX_REDIRECT_REQUESTS`] URLs in the redirect chain.
    TooManyRedirects,
    /// A redirect `Location` that is not a valid URL.
    BadRedirect,
    /// The request through the proxy failed: a fixed message with status codes, error kinds or the
    /// vetted IP, never the proxy URL or its credentials.
    Request(String),
}

impl ProxiedFetchError {
    /// Was the fetch refused by the SSRF guard (as opposed to failing)?
    pub fn is_ssrf_refusal(&self) -> bool {
        matches!(self, Self::Refused(_))
    }
}

impl std::fmt::Display for ProxiedFetchError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Refused(reason) => write!(f, "refused by the SSRF guard: {reason}"),
            Self::Unresolved(msg) => f.write_str(msg),
            Self::TooManyRedirects => write!(f, "too many redirects (max {MAX_REDIRECT_REQUESTS})"),
            Self::BadRedirect => f.write_str("redirect with an invalid Location"),
            Self::Request(msg) => f.write_str(msg),
        }
    }
}

impl std::error::Error for ProxiedFetchError {}

/// Host → addresses lookup used to vet a target. The system resolver in production
/// ([`system_lookup`]), a stub in tests.
pub type TargetLookup = Lookup;

/// The system resolver, as a [`TargetLookup`].
pub fn system_target_lookup() -> TargetLookup {
    system_lookup()
}

/// GET a user-supplied `url` through `proxy`, following redirects here so every URL in the chain
/// gets the full local check: [`validate_public_url`], then, for a host name, a local lookup
/// (within the configured timeout) whose every address must pass [`vet_resolved`]. A name that
/// does not resolve locally is refused (fail closed). DNS lookup and the first connection
/// attempt share one timeout budget. The connection is then **pinned** to those vetted addresses:
/// the proxy only ever sees `CONNECT <ip>:<port>`, never the host name, so it cannot resolve the
/// name again and reach a different (private) address. Retries reuse the same vetted addresses. At
/// most [`MAX_REDIRECT_REQUESTS`] URLs are requested; each hop opens a fresh tunnel, so an
/// authenticating proxy gets its credentials on every hop. The returned response's body read is
/// bounded by the same per-attempt timeout.
pub async fn proxied_get_vetted(
    proxy: &PinnedProxy,
    url: &str,
    user_agent: &str,
    max_retries: u32,
    lookup: TargetLookup,
) -> Result<reqwest::Response, ProxiedFetchError> {
    let mut current = reqwest::Url::parse(url)
        .map_err(|_| ProxiedFetchError::Refused("invalid URL".to_owned()))?;
    let mut requested = 0usize;
    loop {
        validate_public_url(&current).map_err(ProxiedFetchError::Refused)?;
        let deadline = tokio::time::Instant::now() + proxy.timeout;
        let remaining = deadline.saturating_duration_since(tokio::time::Instant::now());
        let addrs = vet_target_dns(&current, &lookup, remaining).await?;
        let (resp, deadline) = proxy
            .send_with_retry(&current, &addrs, user_agent, max_retries, deadline)
            .await?;
        requested += 1;
        let followed = matches!(resp.status().as_u16(), 301 | 302 | 303 | 307 | 308);
        let next = resp
            .headers()
            .get(http::header::LOCATION)
            .filter(|_| followed)
            .map(|loc| loc.to_str().ok().and_then(|loc| current.join(loc).ok()));
        let Some(next) = next else {
            let (parts, inner) = resp.into_parts();
            let body = DeadlineBody {
                inner,
                deadline: Box::pin(tokio::time::sleep_until(deadline)),
                secs: proxy.timeout.as_secs(),
            };
            return Ok(reqwest::Response::from(http::Response::from_parts(
                parts,
                reqwest::Body::wrap(body),
            )));
        };
        if requested >= MAX_REDIRECT_REQUESTS {
            return Err(ProxiedFetchError::TooManyRedirects);
        }
        current = next.ok_or(ProxiedFetchError::BadRedirect)?;
    }
}

/// Resolve `url`'s host name locally (within `timeout`) and return its addresses, refusing it if
/// any is blocked. An IP-literal host needs no lookup: [`validate_public_url`] has already vetted
/// it, and it is its own pinned address.
async fn vet_target_dns(
    url: &reqwest::Url,
    lookup: &Lookup,
    timeout: std::time::Duration,
) -> Result<Vec<std::net::IpAddr>, ProxiedFetchError> {
    let Some(host) = url.host_str() else {
        return Err(ProxiedFetchError::Refused("URL has no host".to_owned()));
    };
    let bare = host.trim_start_matches('[').trim_end_matches(']');
    if let Ok(ip) = bare.parse::<std::net::IpAddr>() {
        return Ok(vec![ip]);
    }
    let unresolved = |why: String| {
        ProxiedFetchError::Unresolved(format!(
            "could not resolve {bare} locally to check its addresses before the proxied fetch \
             ({why}); proxied fetches still need local DNS for the target"
        ))
    };
    let addrs = match tokio::time::timeout(timeout, lookup(bare.to_owned())).await {
        Ok(Ok(addrs)) => addrs,
        Ok(Err(e)) => return Err(unresolved(e.to_string())),
        Err(_) => {
            return Err(unresolved(format!(
                "timed out after {}s",
                timeout.as_secs().max(1)
            )))
        }
    };
    vet_resolved(bare, addrs).map_err(|blocked| ProxiedFetchError::Refused(blocked.0))
}

/// HTTP status codes worth retrying — transient server errors and rate limits.
pub fn is_retryable_status(status: u16) -> bool {
    matches!(status, 408 | 425 | 429 | 500 | 502 | 503 | 504 | 529)
}

/// Backoff before retry `attempt` (0-based): honor `Retry-After` if present (capped at 30s),
/// otherwise exponential `0.5s · 2^attempt`, capped at 8s.
pub fn backoff_delay(
    attempt: u32,
    retry_after: Option<std::time::Duration>,
) -> std::time::Duration {
    use std::time::Duration;
    if let Some(ra) = retry_after {
        return ra.min(Duration::from_secs(30));
    }
    (Duration::from_millis(500) * 2u32.saturating_pow(attempt)).min(Duration::from_secs(8))
}

/// Send a freshly-built request with bounded retries on transient failures (retryable status
/// codes + connection/timeout errors). `build` is called once per attempt because `send()`
/// consumes the builder. Bulk indexing routinely hits 429/503 from cloud providers; without
/// this each such response permanently fails that item. An SSRF refusal from
/// [`ssrf_guarded_client`] surfaces as a connect error but is final, so it is never retried; nor is
/// that client's definitive "no such host" lookup result. Its transient lookup failures are retried.
pub async fn send_with_retry(
    build: impl Fn() -> reqwest::RequestBuilder,
    max_retries: u32,
) -> reqwest::Result<reqwest::Response> {
    let mut attempt = 0u32;
    loop {
        match build().send().await {
            Ok(resp) if attempt < max_retries && is_retryable_status(resp.status().as_u16()) => {
                let retry_after = resp
                    .headers()
                    .get(reqwest::header::RETRY_AFTER)
                    .and_then(|v| v.to_str().ok())
                    .and_then(|v| v.parse::<u64>().ok())
                    .map(std::time::Duration::from_secs);
                tokio::time::sleep(backoff_delay(attempt, retry_after)).await;
                attempt += 1;
            }
            Ok(resp) => return Ok(resp),
            Err(e)
                if attempt < max_retries
                    && (e.is_timeout() || e.is_connect() || e.is_request())
                    && !is_ssrf_block(&e)
                    && !chain_has::<Unresolvable>(&e) =>
            {
                tokio::time::sleep(backoff_delay(attempt, None)).await;
                attempt += 1;
            }
            Err(e) => return Err(e),
        }
    }
}

/// Read a response body into a `String`, refusing to buffer more than `max_bytes`. Streams the
/// body chunk-by-chunk (no reqwest `stream` feature needed) and errors the moment the accumulated
/// size would exceed the cap, so a hostile/runaway endpoint can never blow up memory by sending an
/// arbitrarily large body. `what` names the source for the error/context message.
pub async fn read_body_capped(
    mut resp: reqwest::Response,
    max_bytes: usize,
    what: &str,
) -> std::io::Result<String> {
    use std::io::{Error, ErrorKind};
    let mut buf: Vec<u8> = Vec::new();
    loop {
        let chunk = resp.chunk().await.map_err(|e| {
            // reqwest's own text is generic ("error decoding response body"); name the cause too,
            // such as the proxied fetch's body deadline.
            let mut msg = format!("reading {what}: {e}");
            let mut cur = std::error::Error::source(&e);
            while let Some(src) = cur {
                msg.push_str(&format!(": {src}"));
                cur = src.source();
            }
            Error::other(msg)
        })?;
        let Some(chunk) = chunk else { break };
        if buf.len() + chunk.len() > max_bytes {
            return Err(Error::other(format!(
                "remote source {what} exceeded the {} MB limit — refusing to buffer it",
                max_bytes / (1024 * 1024)
            )));
        }
        buf.extend_from_slice(&chunk);
    }
    String::from_utf8(buf).map_err(|_| {
        Error::new(
            ErrorKind::InvalidData,
            format!("{what} was not valid UTF-8"),
        )
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ssrf_guard_blocks_private_loopback_and_nonhttp() {
        // IP-literal targets need no DNS — deterministic.
        for blocked in [
            "http://127.0.0.1/x",
            "http://169.254.169.254/latest/meta-data/", // AWS/GCP metadata (link-local)
            "http://10.0.0.5/",
            "http://192.168.1.1/",
            "http://172.16.0.1/",
            "http://100.64.0.1/", // CGNAT
            "http://[::1]/",
            "http://0.0.0.0/",
            "http://2130706433/",           // 127.0.0.1 in decimal form
            "http://0x7f000001/",           // 127.0.0.1 as one hex number
            "http://0x7f.1/",               // 127.0.0.1, hex + shortened
            "http://0177.0.0.1/",           // 127.0.0.1, octal first octet
            "http://017700000001/",         // 127.0.0.1 as one octal number
            "http://127.1/",                // 127.0.0.1, shortened
            "http://2852039166/",           // 169.254.169.254 in decimal form
            "http://0xa9.0xfe.0xa9.0xfe/",  // 169.254.169.254, hex octets
            "http://0251.0376.0251.0376/",  // 169.254.169.254, octal octets
            "http://012.0.0.1/",            // 10.0.0.1, octal first octet
            "http://0xc0a80101/",           // 192.168.1.1 as one hex number
            "http://[::ffff:127.0.0.1]/",   // IPv4-mapped loopback
            "http://[64:ff9b::a9fe:a9fe]/", // NAT64-embedded metadata address
            "ftp://example.com/",           // non-http scheme
            "file:///etc/passwd",           // non-http scheme
        ] {
            assert!(
                validate_public_url_str(blocked).is_err(),
                "should be blocked: {blocked}"
            );
        }
        // Public IP literals are allowed; hostnames are left to the connect-time resolver.
        for ok in [
            "http://8.8.8.8/",
            "https://93.184.216.34/",
            "https://example.com/",
        ] {
            assert!(
                validate_public_url_str(ok).is_ok(),
                "should be allowed: {ok}"
            );
        }
    }

    #[test]
    fn validate_public_url_rejects_reserved_local_and_metadata_hostnames() {
        for blocked in [
            "http://localhost/",
            "http://LOCALHOST:7620/",
            "http://localhost./",
            "http://localhost../",
            "http://sub.localhost/",
            "http://a.b.localhost./",
            "http://local/",
            "http://local./",
            "http://printer.local/",
            "http://PRINTER.LOCAL./",
            "http://metadata.google.internal/computeMetadata/v1/",
            "http://METADATA.GOOGLE.INTERNAL./",
            "http://instance-data/latest/meta-data/",
            "http://INSTANCE-DATA./",
            "http://./",
        ] {
            assert!(
                validate_public_url_str(blocked).is_err(),
                "reserved local/metadata host should be blocked without DNS: {blocked}"
            );
        }
        // Lookalike public hostnames that merely contain those labels as non-terminal parts
        // must still pass the syntactic check.
        for ok in [
            "https://localhost.example.com/",
            "https://mylocalhost.com/",
            "https://local.example.com/",
            "https://notlocal.com/",
            "https://instance-data.example.com/",
            "https://metadata.google.internal.example.com/",
        ] {
            assert!(
                validate_public_url_str(ok).is_ok(),
                "public lookalike host should be allowed: {ok}"
            );
        }
    }

    #[test]
    fn ip_blocklist_covers_every_non_public_range() {
        use std::net::IpAddr;
        let blocked = [
            "0.1.2.3",                // 0.0.0.0/8
            "0.0.0.0",                // unspecified
            "10.1.2.3",               // RFC 1918
            "100.64.0.0",             // CGNAT 100.64.0.0/10, first
            "100.127.255.255",        // CGNAT, last
            "127.0.0.1",              // loopback
            "127.255.255.254",        // loopback /8
            "169.254.169.254",        // link-local / cloud metadata
            "172.16.0.1",             // RFC 1918
            "172.31.255.255",         // RFC 1918, last
            "192.0.0.8",              // IETF protocol assignments 192.0.0.0/24
            "192.0.2.1",              // TEST-NET-1
            "192.31.196.1",           // AS112-v4
            "192.52.193.1",           // AMT
            "192.88.99.1",            // 6to4 relay anycast
            "192.168.1.1",            // RFC 1918
            "192.175.48.6",           // AS112 direct delegation
            "198.18.0.0",             // benchmarking 198.18.0.0/15, first
            "198.19.255.255",         // benchmarking, last
            "198.51.100.7",           // TEST-NET-2
            "203.0.113.7",            // TEST-NET-3
            "224.0.0.1",              // multicast
            "239.255.255.250",        // multicast (SSDP)
            "240.0.0.1",              // reserved 240.0.0.0/4
            "255.255.255.255",        // broadcast
            "::",                     // unspecified
            "::1",                    // loopback
            "::7f00:1",               // IPv4-compatible (deprecated) ::/96
            "::808:808",              // IPv4-compatible, even embedding a public address
            "::ffff:127.0.0.1",       // IPv4-mapped loopback
            "::ffff:169.254.169.254", // IPv4-mapped metadata
            "::ffff:10.0.0.1",        // IPv4-mapped private
            "64:ff9b::7f00:1",        // NAT64 64:ff9b::/96 embedding 127.0.0.1
            "64:ff9b::a9fe:a9fe",     // NAT64 embedding 169.254.169.254
            "64:ff9b:1::1",           // local-use NAT64 64:ff9b:1::/48
            "100::1",                 // discard-only 100::/64
            "100:0:0:1::1",           // dummy prefix 100:0:0:1::/64
            "2001::1",                // Teredo 2001::/32
            "2001:1::1",              // PCP anycast 2001:1::/32
            "2001:2::1",              // benchmarking 2001:2::/48
            "2001:3::1",              // AMT 2001:3::/32, first
            "2001:3:ffff::1",         // AMT, last
            "2001:4:112::1",          // AS112-v6 2001:4:112::/48
            "2001:10::1",             // ORCHID 2001:10::/28, first
            "2001:1f:ffff::1",        // ORCHID, last
            "2001:20::1",             // ORCHIDv2 2001:20::/28
            "2001:2f:ffff::1",        // ORCHIDv2, last
            "2001:30::1",             // Drone Remote ID 2001:30::/28, first
            "2001:3f:ffff::1",        // Drone Remote ID, last
            "2001:db8::1",            // documentation
            "2002:7f00:1::1",         // 6to4 2002::/16 embedding 127.0.0.1
            "2002:c0a8:101::",        // 6to4 embedding 192.168.1.1
            "2620:4f:8000::1",        // AS112 direct delegation 2620:4f:8000::/48
            "3fff::1",                // documentation 3fff::/20
            "5f00::1",                // SRv6 SIDs 5f00::/16
            "fc00::1",                // unique-local fc00::/7
            "fdff:ffff::1",           // unique-local, upper half
            "fe80::1",                // link-local fe80::/10
            "febf:ffff::1",           // link-local, last
            "fec0::1",                // site-local (deprecated)
            "ff02::1",                // multicast ff00::/8
            "ff0e::1",                // global-scope multicast
        ];
        for ip in blocked {
            let parsed: IpAddr = ip.parse().unwrap();
            assert!(ip_is_blocked(parsed), "should be blocked: {ip}");
        }
        let public = [
            "1.1.1.1",
            "8.8.8.8",
            "93.184.216.34",
            "100.63.255.255",  // just below CGNAT
            "100.128.0.0",     // just above CGNAT
            "172.32.0.1",      // just above 172.16/12
            "192.0.1.1",       // between 192.0.0/24 and TEST-NET-1
            "198.17.255.255",  // just below 198.18/15
            "198.20.0.0",      // just above 198.18/15
            "223.255.255.255", // just below multicast
            "2606:4700:4700::1111",
            "2a00:1450:4001::200e",
            "::ffff:8.8.8.8",       // IPv4-mapped public
            "64:ff9b::808:808",     // NAT64 to a public address (DNS64 networks)
            "2002:808:808::1",      // 6to4 embedding a public address
            "2001:4860:4860::8888", // 2001:4860::/32 is outside Teredo 2001::/32
            "2001:2:1::1",          // just above benchmarking 2001:2::/48
            "2001:4::1",            // just above AMT 2001:3::/32, below AS112-v6
            "2001:40::1",           // just above Drone Remote ID 2001:30::/28
            "2620:4f:8001::1",      // just above the AS112 v6 delegation
            "192.31.197.1",         // just above AS112-v4
            "192.175.49.1",         // just above the AS112 v4 delegation
            "5f01::1",              // just above SRv6 SIDs
        ];
        for ip in public {
            let parsed: IpAddr = ip.parse().unwrap();
            assert!(!ip_is_blocked(parsed), "should be allowed: {ip}");
        }
    }

    /// A [`Lookup`] stub answering from `answers` in order (repeating the last one), counting calls.
    fn stub_lookup(
        answers: Vec<Vec<&'static str>>,
        calls: std::sync::Arc<std::sync::atomic::AtomicUsize>,
    ) -> Lookup {
        std::sync::Arc::new(move |_host: String| {
            let n = calls.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            let answer: Vec<std::net::IpAddr> = answers[n.min(answers.len() - 1)]
                .iter()
                .map(|ip| ip.parse().unwrap())
                .collect();
            Box::pin(async move { Ok(answer) })
        })
    }

    async fn resolve_with(
        resolver: &SsrfGuardResolver,
        host: &str,
    ) -> Result<Vec<std::net::SocketAddr>, String> {
        use reqwest::dns::Resolve;
        resolver
            .resolve(host.parse().unwrap())
            .await
            .map(|addrs| addrs.collect())
            .map_err(|e| e.to_string())
    }

    #[tokio::test]
    async fn resolver_pins_vetted_addresses_and_refuses_a_rebound_answer() {
        let calls = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
        // A rebinding DNS server: public on the first query, loopback on the next.
        let resolver = SsrfGuardResolver {
            lookup: stub_lookup(
                vec![vec!["93.184.216.34"], vec!["127.0.0.1"]],
                calls.clone(),
            ),
        };
        // First resolution: the client connects to exactly the address that was vetted.
        let first = resolve_with(&resolver, "rebind.test").await.unwrap();
        assert_eq!(first, vec!["93.184.216.34:0".parse().unwrap()]);
        // Any later resolution (a new connection, a redirect hop) is vetted again — the rebound
        // private answer is refused instead of being connected to.
        let second = resolve_with(&resolver, "rebind.test").await.unwrap_err();
        assert!(second.contains("127.0.0.1"), "{second}");
        assert_eq!(calls.load(std::sync::atomic::Ordering::SeqCst), 2);
    }

    #[tokio::test]
    async fn resolver_refuses_mixed_and_empty_answers() {
        let calls = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let resolver = SsrfGuardResolver {
            lookup: stub_lookup(vec![vec!["93.184.216.34", "10.0.0.1"]], calls.clone()),
        };
        let mixed = resolve_with(&resolver, "mixed.test").await.unwrap_err();
        assert!(mixed.contains("10.0.0.1"), "{mixed}");
        let resolver = SsrfGuardResolver {
            lookup: stub_lookup(vec![vec![]], calls),
        };
        let empty = resolve_with(&resolver, "empty.test").await.unwrap_err();
        assert!(empty.contains("did not resolve"), "{empty}");
    }

    #[tokio::test]
    async fn guarded_client_never_connects_to_a_private_resolution_and_does_not_retry() {
        // A real local listener the request would land on if the guard let it through.
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        listener.set_nonblocking(true).unwrap();
        let port = listener.local_addr().unwrap().port();
        let calls = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let client =
            ssrf_guarded_client_with_lookup(5, stub_lookup(vec![vec!["127.0.0.1"]], calls.clone()));
        let url = format!("http://rebind.test:{port}/");
        // The initial no-DNS check passes a hostname through; the connect-time resolver refuses it.
        assert!(validate_public_url_str(&url).is_ok());
        let err = send_with_retry(|| client.get(&url), 3).await.unwrap_err();
        assert!(
            is_ssrf_block(&err),
            "expected an SSRF refusal, got: {err:?}"
        );
        assert!(is_ssrf_refusal(&err), "the public check must agree");
        assert_eq!(
            calls.load(std::sync::atomic::Ordering::SeqCst),
            1,
            "an SSRF refusal must not be retried"
        );
        assert_eq!(
            listener.accept().map(|_| ()).unwrap_err().kind(),
            std::io::ErrorKind::WouldBlock,
            "the guarded client must never open a connection to the private address"
        );
    }

    /// A [`Lookup`] stub that always fails with `msg` (as `std` reports a `getaddrinfo` failure),
    /// counting calls.
    fn failing_lookup(
        msg: &'static str,
        calls: std::sync::Arc<std::sync::atomic::AtomicUsize>,
    ) -> Lookup {
        std::sync::Arc::new(move |_host: String| {
            calls.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            Box::pin(async move { Err(std::io::Error::other(msg)) })
        })
    }

    #[tokio::test]
    async fn guarded_client_does_not_retry_an_unresolvable_host() {
        let calls = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let lookup = failing_lookup(
            "failed to lookup address information: Name or service not known",
            calls.clone(),
        );
        let client = ssrf_guarded_client_with_lookup(5, lookup);
        let err = send_with_retry(|| client.get("http://no-such-host.test/"), 3)
            .await
            .unwrap_err();
        assert!(chain_has::<Unresolvable>(&err), "got: {err:?}");
        assert!(
            !is_ssrf_block(&err),
            "a lookup failure is not an SSRF refusal"
        );
        assert_eq!(
            calls.load(std::sync::atomic::Ordering::SeqCst),
            1,
            "an unresolvable host must not be retried"
        );
    }

    #[tokio::test]
    async fn guarded_client_retries_a_transient_lookup_failure() {
        let calls = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let lookup = failing_lookup(
            "failed to lookup address information: Temporary failure in name resolution",
            calls.clone(),
        );
        let client = ssrf_guarded_client_with_lookup(5, lookup);
        // One retry keeps the test to a single 0.5 s backoff.
        let err = send_with_retry(|| client.get("http://flaky-dns.test/"), 1)
            .await
            .unwrap_err();
        assert!(!chain_has::<Unresolvable>(&err), "got: {err:?}");
        assert!(!is_ssrf_refusal(&err), "a DNS blip is not an SSRF refusal");
        assert_eq!(
            calls.load(std::sync::atomic::Ordering::SeqCst),
            2,
            "a transient lookup failure must use the retry budget"
        );
    }

    #[test]
    fn only_a_definitive_lookup_answer_counts_as_no_such_host() {
        let gai = |detail: &str| {
            std::io::Error::other(format!("failed to lookup address information: {detail}"))
        };
        for detail in [
            "Name or service not known",
            "No address associated with hostname",
            "Name does not resolve",
            "Name has no usable address",
            "nodename nor servname provided, or not known",
        ] {
            assert!(is_no_such_host(&gai(detail)), "{detail}");
        }
        for detail in [
            "Temporary failure in name resolution",
            "Try again",
            "Non-recoverable failure in name resolution",
            "Name ou service inconnu", // a translated glibc message: retried, not final
        ] {
            assert!(!is_no_such_host(&gai(detail)), "{detail}");
        }
        assert!(!is_no_such_host(&std::io::Error::from(
            std::io::ErrorKind::TimedOut
        )));
    }

    /// A one-shot HTTP server on 127.0.0.1 that answers its first request with a 302 to
    /// `location(port)`. Returns the listener (to check for later connections), its port, and a
    /// handle yielding the request line the server received.
    fn redirect_once(
        location: impl FnOnce(u16) -> String,
    ) -> (std::net::TcpListener, u16, std::thread::JoinHandle<String>) {
        use std::io::{BufRead, Write};
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let location = location(port);
        let server = listener.try_clone().unwrap();
        let handle = std::thread::spawn(move || {
            let (stream, _) = server.accept().unwrap();
            let mut reader = std::io::BufReader::new(stream.try_clone().unwrap());
            let mut request_line = String::new();
            reader.read_line(&mut request_line).unwrap();
            let mut line = String::new();
            while reader.read_line(&mut line).unwrap() > 2 {
                line.clear();
            }
            write!(
                &stream,
                "HTTP/1.1 302 Found\r\nLocation: {location}\r\nContent-Length: 0\r\n\
                 Connection: close\r\n\r\n"
            )
            .unwrap();
            request_line
        });
        (listener, port, handle)
    }

    #[tokio::test]
    async fn guarded_client_refuses_a_redirect_hop_that_resolves_to_a_blocked_address() {
        // The first hop is an IP literal, so it skips DNS and lands on the local server (the
        // up-front `validate_public_url_str` that `pack add-url` runs is deliberately skipped
        // here). Its 302 names a hostname the rebinding DNS answers with loopback.
        let (listener, port, server) =
            redirect_once(|port| format!("http://internal.test:{port}/"));
        let calls = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let client =
            ssrf_guarded_client_with_lookup(5, stub_lookup(vec![vec!["127.0.0.1"]], calls.clone()));
        let url = format!("http://127.0.0.1:{port}/start");
        let err = send_with_retry(|| client.get(&url), 3).await.unwrap_err();
        assert!(server.join().unwrap().starts_with("GET /start "));
        assert!(
            is_ssrf_block(&err),
            "expected an SSRF refusal, got: {err:?}"
        );
        assert_eq!(
            calls.load(std::sync::atomic::Ordering::SeqCst),
            1,
            "the hop is resolved once and the refusal is not retried"
        );
        listener.set_nonblocking(true).unwrap();
        assert_eq!(
            listener.accept().map(|_| ()).unwrap_err().kind(),
            std::io::ErrorKind::WouldBlock,
            "the guarded client must never connect to the redirect hop's private address"
        );
    }

    #[tokio::test]
    async fn guarded_client_refuses_a_redirect_hop_to_an_alternate_form_ip_literal() {
        // `0x7f.1` is 127.0.0.1: the redirect policy refuses it without any DNS lookup.
        let (listener, port, server) = redirect_once(|port| format!("http://0x7f.1:{port}/"));
        let calls = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let client = ssrf_guarded_client_with_lookup(5, stub_lookup(vec![vec![]], calls.clone()));
        let url = format!("http://127.0.0.1:{port}/start");
        let err = send_with_retry(|| client.get(&url), 3).await.unwrap_err();
        assert!(server.join().unwrap().starts_with("GET /start "));
        assert!(
            is_ssrf_block(&err),
            "expected an SSRF refusal, got: {err:?}"
        );
        assert_eq!(calls.load(std::sync::atomic::Ordering::SeqCst), 0);
        listener.set_nonblocking(true).unwrap();
        assert_eq!(
            listener.accept().map(|_| ()).unwrap_err().kind(),
            std::io::ErrorKind::WouldBlock,
        );
    }

    #[tokio::test]
    async fn guarded_client_refuses_redirect_to_localhost_and_local_without_dns() {
        let targets: &[(&str, &str)] = &[
            ("localhost", "localhost"),
            ("subdomain localhost", "sub.localhost"),
            ("trailing-dot localhost", "LOCALHOST."),
            ("mDNS local", "printer.local"),
            ("GCP metadata alias", "metadata.google.internal"),
            ("AWS metadata alias", "instance-data"),
        ];
        for (label, host) in targets {
            let (listener, port, server) = redirect_once(|port| format!("http://{host}:{port}/"));
            let calls = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
            let client =
                ssrf_guarded_client_with_lookup(5, stub_lookup(vec![vec![]], calls.clone()));
            let url = format!("http://127.0.0.1:{port}/start");
            let err = send_with_retry(|| client.get(&url), 3).await.unwrap_err();
            assert!(
                server.join().unwrap().starts_with("GET /start "),
                "{label}: first hop should hit stub server"
            );
            assert!(
                is_ssrf_block(&err),
                "{label}: expected an SSRF refusal, got: {err:?}"
            );
            assert!(
                is_ssrf_refusal(&err),
                "{label}: public SSRF check must agree"
            );
            assert_eq!(
                calls.load(std::sync::atomic::Ordering::SeqCst),
                0,
                "{label}: reserved local/metadata hop must be refused before DNS lookup"
            );
            listener.set_nonblocking(true).unwrap();
            assert_eq!(
                listener.accept().map(|_| ()).unwrap_err().kind(),
                std::io::ErrorKind::WouldBlock,
                "{label}: guarded client must never connect to refused redirect hop"
            );
        }
    }

    /// One tunnel a [`stub_proxy`] handled: the `CONNECT` line and its lower-cased header lines
    /// (what the proxy itself sees), then the request line and lower-cased headers that arrived
    /// inside the tunnel (what the origin sees). `request` is empty when the tunnel was refused.
    struct StubRequest {
        connect: String,
        connect_headers: String,
        request: String,
        request_headers: String,
    }

    /// Read one HTTP head (request line + lower-cased header lines) from `reader`.
    fn read_head(reader: &mut impl std::io::BufRead) -> (String, String) {
        let mut line = String::new();
        reader.read_line(&mut line).unwrap();
        let mut headers = String::new();
        let mut header = String::new();
        while reader.read_line(&mut header).unwrap() > 2 {
            headers.push_str(&header.to_ascii_lowercase());
            header.clear();
        }
        (line, headers)
    }

    /// A stub CONNECT proxy on 127.0.0.1 for its first `responses.len()` connections. Each
    /// connection reads one `CONNECT` head. A response starting with `CONNECT ` is sent as the
    /// proxy's own answer (a refused tunnel). Otherwise the stub answers `200`, then acts as the
    /// origin inside the tunnel: it reads one request and replies with the given status line +
    /// headers (body empty, `Connection: close` added). Returns a clone of the listener (to check
    /// for later connections), its port, and a handle yielding every tunnel, in order.
    fn stub_proxy(
        responses: Vec<String>,
    ) -> (
        std::net::TcpListener,
        u16,
        std::thread::JoinHandle<Vec<StubRequest>>,
    ) {
        use std::io::Write;
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let server = listener.try_clone().unwrap();
        let handle = std::thread::spawn(move || {
            let mut seen = Vec::new();
            for head in responses {
                let (stream, _) = server.accept().unwrap();
                let mut reader = std::io::BufReader::new(stream.try_clone().unwrap());
                let (connect, connect_headers) = read_head(&mut reader);
                if let Some(refusal) = head.strip_prefix("CONNECT ") {
                    write!(&stream, "{refusal}\r\nContent-Length: 0\r\n\r\n").unwrap();
                    seen.push(StubRequest {
                        connect,
                        connect_headers,
                        request: String::new(),
                        request_headers: String::new(),
                    });
                    continue;
                }
                write!(&stream, "HTTP/1.1 200 Connection established\r\n\r\n").unwrap();
                let (request, request_headers) = read_head(&mut reader);
                write!(
                    &stream,
                    "{head}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
                )
                .unwrap();
                seen.push(StubRequest {
                    connect,
                    connect_headers,
                    request,
                    request_headers,
                });
            }
            seen
        });
        (listener, port, handle)
    }

    /// The request lines that reached the origin through the tunnels.
    fn request_lines(seen: &[StubRequest]) -> Vec<String> {
        seen.iter().map(|r| r.request.clone()).collect()
    }

    /// The `CONNECT` lines the proxy received.
    fn connect_lines(seen: &[StubRequest]) -> Vec<String> {
        seen.iter().map(|r| r.connect.clone()).collect()
    }

    /// Serializes the tests that change process environment variables, so one never sees
    /// another's values.
    static ENV_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

    fn assert_no_more_connections(listener: &std::net::TcpListener, why: &str) {
        listener.set_nonblocking(true).unwrap();
        assert_eq!(
            listener.accept().map(|_| ()).unwrap_err().kind(),
            std::io::ErrorKind::WouldBlock,
            "{why}"
        );
    }

    /// A [`Lookup`] stub answering per host from `answers` (unknown hosts fail as "no such
    /// host"), recording every host it was asked about.
    fn host_lookup(
        answers: &[(&'static str, &'static str)],
        asked: std::sync::Arc<std::sync::Mutex<Vec<String>>>,
    ) -> Lookup {
        let answers: Vec<(String, std::net::IpAddr)> = answers
            .iter()
            .map(|(h, ip)| ((*h).to_owned(), ip.parse().unwrap()))
            .collect();
        std::sync::Arc::new(move |host: String| {
            asked.lock().unwrap().push(host.clone());
            let found: Vec<std::net::IpAddr> = answers
                .iter()
                .filter(|(h, _)| *h == host)
                .map(|(_, ip)| *ip)
                .collect();
            Box::pin(async move {
                if found.is_empty() {
                    Err(std::io::Error::other(
                        "failed to lookup address information: nodename nor servname provided, or not known",
                    ))
                } else {
                    Ok(found)
                }
            })
        })
    }

    fn public_lookup() -> Lookup {
        host_lookup(
            &[
                ("docs.example.com", "93.184.216.34"),
                ("other.example.net", "93.184.216.35"),
            ],
            Default::default(),
        )
    }

    fn proxied(port: u16) -> PinnedProxy {
        let (proxy, _) = validate_proxy_url(&format!("http://127.0.0.1:{port}")).unwrap();
        pinned_proxy(5, &proxy).unwrap()
    }

    #[test]
    fn proxy_url_validation_accepts_http_and_https_and_redacts_credentials() {
        let (url, display) =
            validate_proxy_url("http://svc_user:TopSecret123@proxy.corp.example:3128/p?tok=xyz")
                .unwrap();
        assert_eq!(display, "http://proxy.corp.example:3128");
        assert_eq!(
            url.username(),
            "svc_user",
            "credentials still reach reqwest"
        );
        assert_eq!(url.path(), "/", "the path and query are dropped");
        assert_eq!(url.query(), None);
        assert_eq!(
            validate_proxy_url("https://proxy.corp.example").unwrap().1,
            "https://proxy.corp.example:443"
        );
        assert_eq!(
            validate_proxy_url("http://[::1]:3128").unwrap().1,
            "http://[::1]:3128"
        );
        for bad in [
            "socks5://svc_user:TopSecret123@proxy.corp.example:1080",
            "socks5h://proxy.corp.example:1080",
            "ftp://proxy.corp.example/",
            "file:///tmp/proxy",
            "http://",
            "not a url TopSecret123",
            // No scheme: the URL parser reads the username as the scheme.
            "svc_user:TopSecret123@proxy.corp.example:3128",
            "",
        ] {
            let err = validate_proxy_url(bad).unwrap_err();
            assert!(
                !err.contains("TopSecret123") && !err.contains("svc_user"),
                "{bad}: error must not echo the raw value: {err}"
            );
        }
    }

    #[test]
    fn proxy_url_validation_uses_reqwests_own_proxy_parser() {
        // A URL the `url` crate accepts but `http::Uri` (which hyper-util's matcher uses inside
        // reqwest) refuses: reqwest would silently drop the proxy and connect directly.
        let long_user = "u".repeat(70_000);
        let raw = format!("http://{long_user}:TopSecret123@proxy.corp.example:3128");
        assert!(reqwest::Url::parse(&raw).is_ok(), "url crate accepts it");
        assert!(
            raw.parse::<http::Uri>().is_err(),
            "http::Uri refuses it (length limit)"
        );
        let err = validate_proxy_url(&raw).unwrap_err();
        assert!(err.contains("cannot be used as a proxy"), "{err}");
        assert!(
            !err.contains("TopSecret123") && !err.contains("uuuu"),
            "{err}"
        );

        // A long path is legal but meaningless for a proxy: it is dropped, so the value still
        // parses for reqwest and every request goes through the proxy.
        let long_path = format!("http://proxy.corp.example:3128/{}", "p".repeat(70_000));
        let (url, _) = validate_proxy_url(&long_path).unwrap();
        assert!(reqwest_uses_proxy(&url));
    }

    #[tokio::test]
    async fn proxied_client_with_a_long_path_proxy_url_still_never_connects_directly() {
        let target = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let (listener, port, server) = stub_proxy(vec!["HTTP/1.1 200 OK".to_owned()]);
        let raw = format!("http://127.0.0.1:{port}/{}", "p".repeat(70_000));
        let (proxy, _) = validate_proxy_url(&raw).unwrap();
        let resp = proxied_get_vetted(
            &pinned_proxy(5, &proxy).unwrap(),
            "http://docs.example.com/guide",
            "t",
            0,
            public_lookup(),
        )
        .await
        .unwrap();
        assert_eq!(resp.status(), 200);
        assert_eq!(
            server.join().unwrap().len(),
            1,
            "the request reached the proxy"
        );
        assert_no_more_connections(&listener, "exactly one request");
        assert_no_more_connections(&target, "nothing connected anywhere else");
    }

    #[tokio::test]
    async fn proxied_fetch_pins_the_tunnel_to_the_locally_vetted_ip() {
        // The proxy only ever sees the IP this machine resolved and vetted, so it cannot resolve
        // the name again (DNS rebinding) and reach somewhere else.
        let (listener, port, server) = stub_proxy(vec!["HTTP/1.1 200 OK".to_owned()]);
        let resp = proxied_get_vetted(
            &proxied(port),
            "http://docs.example.com:8080/guide?q=1",
            "indexa-test",
            0,
            public_lookup(),
        )
        .await
        .unwrap();
        assert_eq!(resp.status(), 200);
        let seen = server.join().unwrap();
        assert_eq!(
            connect_lines(&seen),
            vec!["CONNECT 93.184.216.34:8080 HTTP/1.1\r\n".to_owned()]
        );
        assert!(
            seen[0]
                .connect_headers
                .contains("host: 93.184.216.34:8080\r\n"),
            "{}",
            seen[0].connect_headers
        );
        assert!(
            !seen[0].connect.contains("example") && !seen[0].connect_headers.contains("example"),
            "the host name never reaches the proxy: {} {}",
            seen[0].connect,
            seen[0].connect_headers
        );
        // Inside the tunnel the origin gets an ordinary origin-form request for the name.
        assert_eq!(
            request_lines(&seen),
            vec!["GET /guide?q=1 HTTP/1.1\r\n".to_owned()]
        );
        assert!(
            seen[0]
                .request_headers
                .contains("host: docs.example.com:8080\r\n")
                && seen[0]
                    .request_headers
                    .contains("user-agent: indexa-test\r\n"),
            "{}",
            seen[0].request_headers
        );
        assert_no_more_connections(&listener, "exactly one tunnel");
    }

    #[tokio::test]
    async fn proxied_fetch_retries_reuse_the_vetted_ip_without_a_new_lookup() {
        let (listener, port, server) = stub_proxy(vec![
            "HTTP/1.1 503 Service Unavailable\r\nRetry-After: 0".to_owned(),
            "HTTP/1.1 200 OK".to_owned(),
        ]);
        let asked = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
        let lookup = host_lookup(&[("docs.example.com", "93.184.216.34")], asked.clone());
        let resp = proxied_get_vetted(&proxied(port), "http://docs.example.com/", "t", 2, lookup)
            .await
            .unwrap();
        assert_eq!(resp.status(), 200);
        assert_eq!(
            connect_lines(&server.join().unwrap()),
            vec!["CONNECT 93.184.216.34:80 HTTP/1.1\r\n".to_owned(); 2]
        );
        assert_eq!(*asked.lock().unwrap(), vec!["docs.example.com".to_owned()]);
        assert_no_more_connections(&listener, "one retry");
    }

    #[tokio::test]
    async fn proxied_fetch_fails_when_the_proxy_refuses_the_tunnel() {
        let (listener, port, server) =
            stub_proxy(vec!["CONNECT HTTP/1.1 403 Forbidden".to_owned()]);
        let err = proxied_get_vetted(
            &proxied(port),
            "http://docs.example.com/",
            "t",
            3,
            public_lookup(),
        )
        .await
        .unwrap_err();
        assert!(matches!(err, ProxiedFetchError::Request(_)), "{err}");
        assert_eq!(
            err.to_string(),
            "the proxy refused the tunnel to 93.184.216.34:80 (HTTP 403)"
        );
        assert_eq!(server.join().unwrap().len(), 1);
        assert_no_more_connections(&listener, "a refused tunnel is final, not retried");
    }

    #[tokio::test]
    async fn proxied_fetch_bounds_a_stalled_local_lookup_by_the_timeout() {
        let (listener, port, server) = stub_proxy(vec![]);
        let (proxy, _) = validate_proxy_url(&format!("http://127.0.0.1:{port}")).unwrap();
        let stalled: Lookup = std::sync::Arc::new(|_host: String| Box::pin(std::future::pending()));
        let err = tokio::time::timeout(
            std::time::Duration::from_secs(10),
            proxied_get_vetted(
                &pinned_proxy(1, &proxy).unwrap(),
                "http://docs.example.com/",
                "t",
                0,
                stalled,
            ),
        )
        .await
        .expect("the lookup is bounded by timeout_secs")
        .unwrap_err();
        assert!(matches!(err, ProxiedFetchError::Unresolved(_)), "{err}");
        assert!(err.to_string().contains("timed out after 1s"), "{err}");
        assert!(server.join().unwrap().is_empty());
        assert_no_more_connections(&listener, "an unvetted target never reaches the proxy");
    }

    #[tokio::test]
    async fn proxied_fetch_shares_timeout_budget_with_local_lookup() {
        let port = split_body_proxy(std::time::Duration::from_secs(8));
        let (proxy, _) = validate_proxy_url(&format!("http://127.0.0.1:{port}")).unwrap();
        let lookup: Lookup = std::sync::Arc::new(|_host: String| {
            Box::pin(async {
                tokio::time::sleep(std::time::Duration::from_millis(150)).await;
                Ok(vec!["93.184.216.34".parse().unwrap()])
            })
        });
        let started = std::time::Instant::now();
        let resp = proxied_get_vetted(
            &pinned_proxy(1, &proxy).unwrap(),
            "http://docs.example.com/",
            "t",
            0,
            lookup,
        )
        .await
        .unwrap();
        let err = read_body_capped(resp, 1024, "page").await.unwrap_err();
        assert!(
            err.to_string().contains("timed out"),
            "expected the shared deadline to bound the body read: {err}"
        );
        assert!(
            started.elapsed() < std::time::Duration::from_secs(2),
            "DNS time must count against the fetch budget"
        );
    }

    /// A one-connection CONNECT stub whose origin sends the headers and half of a 10-byte body,
    /// waits `pause`, then sends the rest.
    fn split_body_proxy(pause: std::time::Duration) -> u16 {
        use std::io::Write;
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        std::thread::spawn(move || {
            let (stream, _) = listener.accept().unwrap();
            let mut reader = std::io::BufReader::new(stream.try_clone().unwrap());
            read_head(&mut reader);
            write!(&stream, "HTTP/1.1 200 Connection established\r\n\r\n").unwrap();
            read_head(&mut reader);
            write!(
                &stream,
                "HTTP/1.1 200 OK\r\nContent-Length: 10\r\n\r\nhello"
            )
            .unwrap();
            std::thread::sleep(pause);
            let _ = write!(&stream, "world");
        });
        port
    }

    #[tokio::test]
    async fn proxied_fetch_streams_a_slow_body_within_the_timeout() {
        let port = split_body_proxy(std::time::Duration::from_millis(300));
        let (proxy, _) = validate_proxy_url(&format!("http://127.0.0.1:{port}")).unwrap();
        let resp = proxied_get_vetted(
            &pinned_proxy(2, &proxy).unwrap(),
            "http://docs.example.com/",
            "t",
            0,
            public_lookup(),
        )
        .await
        .unwrap();
        let body = read_body_capped(resp, 1024, "page").await.unwrap();
        assert_eq!(body, "helloworld");
    }

    #[tokio::test]
    async fn proxied_fetch_bounds_a_stalled_body_by_the_timeout() {
        let port = split_body_proxy(std::time::Duration::from_secs(8));
        let (proxy, _) = validate_proxy_url(&format!("http://127.0.0.1:{port}")).unwrap();
        let started = std::time::Instant::now();
        let resp = proxied_get_vetted(
            &pinned_proxy(1, &proxy).unwrap(),
            "http://docs.example.com/",
            "t",
            0,
            public_lookup(),
        )
        .await
        .unwrap();
        let err = tokio::time::timeout(
            std::time::Duration::from_secs(5),
            read_body_capped(resp, 1024, "page"),
        )
        .await
        .expect("the body read is bounded by timeout_secs")
        .unwrap_err();
        assert!(err.to_string().contains("timed out after 1s"), "{err}");
        assert!(started.elapsed() < std::time::Duration::from_secs(3));
    }

    #[tokio::test]
    #[allow(clippy::await_holding_lock)] // ENV_LOCK must cover the whole fetch.
    async fn proxied_fetch_sends_every_request_to_the_proxy_even_with_no_proxy_set() {
        // `NO_PROXY=*` would make an env-configured proxy go direct; the pinned proxy never
        // reads the environment.
        let _env = ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let prev = std::env::var_os("NO_PROXY");
        std::env::set_var("NO_PROXY", "*");
        let (listener, port, server) = stub_proxy(vec!["HTTP/1.1 200 OK".to_owned()]);
        let resp = proxied_get_vetted(
            &proxied(port),
            "http://docs.example.com/guide",
            "t",
            0,
            public_lookup(),
        )
        .await;
        match prev {
            Some(v) => std::env::set_var("NO_PROXY", v),
            None => std::env::remove_var("NO_PROXY"),
        }
        assert_eq!(resp.unwrap().status(), 200);
        assert_eq!(
            request_lines(&server.join().unwrap()),
            vec!["GET /guide HTTP/1.1\r\n".to_owned()],
            "the request went through the proxy's tunnel"
        );
        assert_no_more_connections(&listener, "exactly one request");
    }

    #[tokio::test]
    async fn proxied_fetch_refuses_a_first_hop_that_resolves_to_a_blocked_address() {
        for ip in ["127.0.0.1", "10.0.0.5", "169.254.169.254", "::1", "fe80::1"] {
            let (listener, port, server) = stub_proxy(vec![]);
            let lookup = host_lookup(&[("internal.example.com", ip)], Default::default());
            let err = proxied_get_vetted(
                &proxied(port),
                "http://internal.example.com/",
                "t",
                3,
                lookup,
            )
            .await
            .unwrap_err();
            assert!(err.is_ssrf_refusal(), "{ip}: {err}");
            assert!(server.join().unwrap().is_empty());
            assert_no_more_connections(&listener, &format!("{ip}: the proxy never sees it"));
        }
    }

    #[tokio::test]
    async fn proxied_fetch_fails_closed_when_the_target_does_not_resolve_locally() {
        let (listener, port, server) = stub_proxy(vec![]);
        let err = proxied_get_vetted(
            &proxied(port),
            "http://unknown.example.org/",
            "t",
            3,
            public_lookup(),
        )
        .await
        .unwrap_err();
        assert!(matches!(err, ProxiedFetchError::Unresolved(_)), "{err}");
        assert!(server.join().unwrap().is_empty());
        assert_no_more_connections(&listener, "an unvetted target never reaches the proxy");
    }

    #[tokio::test]
    async fn proxied_fetch_refuses_redirect_hops_to_blocked_targets_before_the_proxy_sees_them() {
        let blocked = [
            "http://169.254.169.254/latest/meta-data/",
            "http://127.0.0.1:7620/",
            "http://10.0.0.5/",
            "http://0x7f.1/",
            "http://[::ffff:10.0.0.1]/",
            "http://localhost:7620/",
            "http://printer.local/",
            "http://metadata.google.internal/",
            "file:///etc/passwd",
            // A public-looking name that resolves locally to a private address.
            "http://rebind.example.com/",
        ];
        for target in blocked {
            let (listener, port, server) =
                stub_proxy(vec![format!("HTTP/1.1 302 Found\r\nLocation: {target}")]);
            let asked = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
            let lookup = host_lookup(
                &[
                    ("docs.example.com", "93.184.216.34"),
                    ("rebind.example.com", "192.168.1.10"),
                ],
                asked.clone(),
            );
            let err = proxied_get_vetted(
                &proxied(port),
                "http://docs.example.com/start",
                "t",
                3,
                lookup,
            )
            .await
            .unwrap_err();
            assert!(
                err.is_ssrf_refusal(),
                "{target}: expected a local refusal, got: {err}"
            );
            assert_eq!(
                request_lines(&server.join().unwrap()),
                vec!["GET /start HTTP/1.1\r\n".to_owned()],
                "{target}"
            );
            assert_no_more_connections(
                &listener,
                &format!("{target}: the refused hop never reaches the proxy and is not retried"),
            );
            let asked = asked.lock().unwrap().clone();
            assert!(
                asked
                    .iter()
                    .all(|h| h == "docs.example.com" || h == "rebind.example.com"),
                "{target}: reserved names are refused before any lookup: {asked:?}"
            );
        }
    }

    #[tokio::test]
    async fn proxied_fetch_keeps_the_shared_redirect_cap() {
        // The initial request plus 4 followed hops reach the proxy; the 5th Location is refused.
        let hops: Vec<String> = (1..=5)
            .map(|n| format!("HTTP/1.1 302 Found\r\nLocation: http://docs.example.com/h{n}"))
            .collect();
        let (listener, port, server) = stub_proxy(hops);
        let err = proxied_get_vetted(
            &proxied(port),
            "http://docs.example.com/h0",
            "t",
            3,
            public_lookup(),
        )
        .await
        .unwrap_err();
        assert!(matches!(err, ProxiedFetchError::TooManyRedirects), "{err}");
        assert_eq!(err.to_string(), "too many redirects (max 5)");
        assert_eq!(
            server.join().unwrap().len(),
            5,
            "initial request + 4 followed hops"
        );
        assert_no_more_connections(&listener, "the refused hop is not followed or retried");
    }

    #[tokio::test]
    async fn proxied_fetch_sends_proxy_credentials_on_every_hop_including_cross_host() {
        let (listener, port, server) = stub_proxy(vec![
            "HTTP/1.1 302 Found\r\nLocation: http://other.example.net/next".to_owned(),
            "HTTP/1.1 200 OK".to_owned(),
        ]);
        let (proxy, _) =
            validate_proxy_url(&format!("http://svc_user:TopSecret123@127.0.0.1:{port}")).unwrap();
        let resp = proxied_get_vetted(
            &pinned_proxy(5, &proxy).unwrap(),
            "http://docs.example.com/start",
            "t",
            0,
            public_lookup(),
        )
        .await
        .unwrap();
        assert_eq!(resp.status(), 200);
        let seen = server.join().unwrap();
        assert_eq!(
            connect_lines(&seen),
            vec![
                "CONNECT 93.184.216.34:80 HTTP/1.1\r\n".to_owned(),
                "CONNECT 93.184.216.35:80 HTTP/1.1\r\n".to_owned(),
            ]
        );
        assert_eq!(
            request_lines(&seen),
            vec![
                "GET /start HTTP/1.1\r\n".to_owned(),
                "GET /next HTTP/1.1\r\n".to_owned(),
            ]
        );
        // base64("svc_user:TopSecret123") (the stub lower-cases header lines), on the CONNECT
        // only, never inside the tunnel.
        let expected = "proxy-authorization: basic c3ZjX3VzZXI6VG9wU2VjcmV0MTIz\r\n";
        for req in &seen {
            assert!(
                req.connect_headers.contains(&expected.to_ascii_lowercase()),
                "{}: {}",
                req.connect,
                req.connect_headers
            );
            assert!(
                !req.request_headers.contains("proxy-authorization"),
                "{}",
                req.request_headers
            );
        }
        assert_no_more_connections(&listener, "two requests");
    }

    #[tokio::test]
    async fn guarded_client_ignores_ambient_proxy_variables() {
        // The default (no `proxy_url`) client must never pick up *_PROXY. reqwest reads them when
        // the client is built, so they are set (and every NO_PROXY variant cleared, so an
        // inherited exclusion cannot mask a regression) only around `build`, under ENV_LOCK.
        let (listener, port, server) = stub_proxy(vec![]);
        let proxy_vars = [
            "HTTP_PROXY",
            "HTTPS_PROXY",
            "ALL_PROXY",
            "http_proxy",
            "https_proxy",
            "all_proxy",
        ];
        let no_proxy_vars = ["NO_PROXY", "no_proxy"];
        let client = {
            let _env = ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
            let saved: Vec<_> = proxy_vars
                .iter()
                .chain(&no_proxy_vars)
                .map(|k| (*k, std::env::var_os(k)))
                .collect();
            for k in proxy_vars {
                std::env::set_var(k, format!("http://127.0.0.1:{port}"));
            }
            for k in no_proxy_vars {
                std::env::remove_var(k);
            }
            let lookup = host_lookup(&[("docs.example.com", "10.0.0.5")], Default::default());
            let client = ssrf_guarded_client_with_lookup(5, lookup);
            for (k, v) in saved {
                match v {
                    Some(v) => std::env::set_var(k, v),
                    None => std::env::remove_var(k),
                }
            }
            client
        };
        let err = send_with_retry(|| client.get("http://docs.example.com/guide"), 0)
            .await
            .unwrap_err();
        assert!(
            is_ssrf_refusal(&err),
            "resolved and refused locally: {err:?}"
        );
        assert!(server.join().unwrap().is_empty());
        assert_no_more_connections(&listener, "an ambient proxy never sees the request");
    }

    #[tokio::test]
    async fn proxied_fetch_errors_never_show_proxy_credentials() {
        // A closed port: bind, read the port, drop the listener.
        let port = {
            let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
            l.local_addr().unwrap().port()
        };
        let (proxy, _) =
            validate_proxy_url(&format!("http://svc_user:TopSecret123@127.0.0.1:{port}")).unwrap();
        let pinned = pinned_proxy(5, &proxy).unwrap();
        assert!(!format!("{pinned:?}").contains("TopSecret123"));
        let err = proxied_get_vetted(
            &pinned,
            "http://docs.example.com/guide",
            "t",
            0,
            public_lookup(),
        )
        .await
        .unwrap_err();
        let text = format!("{err} | {err:?}");
        assert!(
            !text.contains("TopSecret123") && !text.contains("svc_user"),
            "{text}"
        );
    }

    /// The [`SsrfBlocked`] reason inside `err`, not reqwest's own text. The client error's
    /// `Display` always names the first request (`http://127.0.0.1:…/start`), so searching
    /// that string cannot prove a loopback hop was the address that was refused.
    fn ssrf_reason(err: &(dyn std::error::Error + 'static)) -> Option<String> {
        let mut cur = Some(err);
        while let Some(e) = cur {
            if let Some(blocked) = e.downcast_ref::<SsrfBlocked>() {
                return Some(blocked.0.clone());
            }
            cur = e.source();
        }
        None
    }

    #[tokio::test]
    async fn add_url_guard_rechecks_redirect_hops_to_private_loopback_and_link_local() {
        // `pack add-url` accepts a public URL (`validate_public_url_str`) and fetches it with
        // `ssrf_guarded_client`. That client's redirect policy runs `validate_public_url` on
        // every hop, and its resolver vets every hostname it is about to connect to — there is
        // no hop that skips the check (the only other branch is the 5-hop cap).
        //
        // The listener is the in-process stand-in for the public host. The first request is an
        // IP literal so it reaches this process without DNS; a public hostname that resolved to
        // the listener would itself be an SSRF block, and dialing a real public address is out
        // of bounds for this test. The public URL add-url would accept is asserted here, and
        // each 302 below is the hop the guard must refuse.
        assert!(
            validate_public_url_str("https://example.com/docs").is_ok(),
            "a public URL is what pack add-url accepts before the hop check"
        );

        // (label, host or IP placed in the Location, true when `host` is an IP literal).
        // The listener's port is included so a hop the guard failed to refuse, and that
        // landed on 127.0.0.1, would be accepted by `listener` below.
        let hops: &[(&str, &str, bool)] = &[
            ("private literal", "10.0.0.5", true),
            ("loopback literal", "127.0.0.1", true),
            ("link-local literal", "169.254.169.254", true),
            ("private name", "10.0.0.5", false),
            ("loopback name", "127.0.0.1", false),
            ("link-local name", "169.254.169.254", false),
        ];
        let names = ["internal.test", "loopback.test", "metadata.test"];

        for (i, (label, blocked_ip, literal)) in hops.iter().enumerate() {
            let name_idx = i.saturating_sub(3);
            let (listener, port, server) = redirect_once(|port| {
                if *literal {
                    format!("http://{blocked_ip}:{port}/secret")
                } else {
                    format!("http://{}:{port}/secret", names[name_idx])
                }
            });
            let calls = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
            let answers: Vec<Vec<&str>> = if *literal {
                vec![vec![]]
            } else {
                vec![vec![blocked_ip]]
            };
            let client = ssrf_guarded_client_with_lookup(5, stub_lookup(answers, calls.clone()));
            let url = format!("http://127.0.0.1:{port}/start");
            let err = send_with_retry(|| client.get(&url), 3).await.unwrap_err();
            assert!(
                server.join().unwrap().starts_with("GET /start "),
                "{label}: the public-stand-in server was not fetched"
            );
            assert!(
                is_ssrf_block(&err),
                "{label}: expected an SSRF refusal, got: {err:?}"
            );
            let reason = ssrf_reason(&err).unwrap_or_default();
            assert!(
                reason.contains(blocked_ip),
                "{label}: SSRF reason did not name {blocked_ip}: {reason}"
            );
            assert_eq!(
                calls.load(std::sync::atomic::Ordering::SeqCst),
                if *literal { 0 } else { 1 },
                "{label}: an IP-literal hop needs no DNS, a named hop is resolved once and not retried"
            );
            listener.set_nonblocking(true).unwrap();
            assert_eq!(
                listener.accept().map(|_| ()).unwrap_err().kind(),
                std::io::ErrorKind::WouldBlock,
                "{label}: the guarded client must not open the redirect hop"
            );
        }
    }

    #[tokio::test]
    async fn only_a_failure_to_reach_any_server_counts_as_a_direct_connect_failure() {
        let calls = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let client =
            ssrf_guarded_client_with_lookup(5, stub_lookup(vec![vec!["127.0.0.1"]], calls.clone()));
        // Nothing listening: the connection is refused.
        let closed = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = closed.local_addr().unwrap().port();
        drop(closed);
        let refused = client
            .get(format!("http://127.0.0.1:{port}/"))
            .send()
            .await
            .unwrap_err();
        assert!(is_direct_connect_failure(&refused), "got: {refused:?}");
        // A host the lookup says does not exist never reaches a server either.
        let unresolvable = ssrf_guarded_client_with_lookup(
            5,
            failing_lookup(
                "failed to lookup address information: Name or service not known",
                calls.clone(),
            ),
        )
        .get("http://no-such-host.test/")
        .send()
        .await
        .unwrap_err();
        assert!(
            is_direct_connect_failure(&unresolvable),
            "got: {unresolvable:?}"
        );
        // An SSRF refusal also surfaces as a connect error, but it is a deliberate block.
        let refusal = client
            .get(format!("http://internal.test:{port}/"))
            .send()
            .await
            .unwrap_err();
        assert!(refusal.is_connect() && is_ssrf_refusal(&refusal));
        assert!(!is_direct_connect_failure(&refusal), "got: {refusal:?}");
        // A server that answered, however badly, was reached.
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let server = std::thread::spawn(move || {
            use std::io::{Read, Write};
            let (mut stream, _) = listener.accept().unwrap();
            let mut buf = [0u8; 1024];
            let _ = stream.read(&mut buf).unwrap();
            stream.write_all(b"not http at all\r\n\r\n").unwrap();
        });
        let garbled = client
            .get(format!("http://127.0.0.1:{port}/"))
            .send()
            .await
            .unwrap_err();
        server.join().unwrap();
        assert!(!is_direct_connect_failure(&garbled), "got: {garbled:?}");
    }

    #[test]
    fn http_client_with_user_agent_sets_the_given_header() {
        let client = http_client_with_user_agent(15, "indexa/9.9.9").expect("build client");
        // reqwest merges a client's default headers (incl. `user_agent()`) into a
        // request only at send time (`execute_request`), not when a `RequestBuilder`
        // is merely `.build()`'t — so there's no way to observe them on an unsent
        // request. `Client`'s `Debug` impl does print its configured default headers,
        // so use that as the observable proxy instead of standing up a live listener.
        let debug = format!("{client:?}");
        assert!(
            debug.contains("indexa/9.9.9"),
            "client Debug output should show the configured User-Agent, got: {debug}"
        );
    }

    #[test]
    fn retryable_statuses() {
        for s in [408, 425, 429, 500, 502, 503, 504, 529] {
            assert!(is_retryable_status(s), "{s} must be retryable");
        }
        for s in [200, 201, 301, 400, 401, 403, 404, 422] {
            assert!(!is_retryable_status(s), "{s} must not be retryable");
        }
    }

    #[test]
    fn backoff_is_exponential_and_capped() {
        use std::time::Duration;
        assert_eq!(backoff_delay(0, None), Duration::from_millis(500));
        assert_eq!(backoff_delay(1, None), Duration::from_secs(1));
        assert_eq!(backoff_delay(2, None), Duration::from_secs(2));
        assert_eq!(backoff_delay(10, None), Duration::from_secs(8), "capped");
        assert_eq!(
            backoff_delay(0, Some(Duration::from_secs(120))),
            Duration::from_secs(30),
            "Retry-After capped at 30s"
        );
        assert_eq!(
            backoff_delay(5, Some(Duration::from_secs(3))),
            Duration::from_secs(3),
            "Retry-After honored over exponential"
        );
    }
}
