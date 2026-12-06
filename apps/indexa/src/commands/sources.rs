//! Opt-in remote-source ingestion for Context Packs (v0.32).
//!
//! `indexa pack add-url` fetches a **GitHub issue/PR** (via the public API — already Markdown) or a
//! **web page** (HTML → Markdown), converts it to Markdown, and caches it as a local file under the
//! data dir so it flows through the normal index pipeline (scan → deep → summarize → export). It
//! reaches the network, so it's gated behind `[sources] enabled` or `INDEXA_REMOTE_FETCH_ALLOW=1`.
//!
//! Scope is deliberately narrow: GitHub + generic web only. arXiv/YouTube etc. belong in optional
//! Plugin-SDK parsers, not core, because such scrapers rot (onefilellm's own README admits this).

use anyhow::{Context, Result};
use indexa_core::config::SourcesConfig;
use indexa_core::store::hex_digest;
use sha2::{Digest, Sha256};
use std::path::{Path, PathBuf};

const UA: &str = concat!("indexa/", env!("CARGO_PKG_VERSION"));

/// Hard cap on a fetched remote body (8 MB — generous for any single doc/issue, while a hostile
/// or runaway page can't blow up memory). Streamed in `indexa_http_util::read_body_capped`, so an
/// oversized body is rejected before it's fully resident.
const MAX_FETCH_BYTES: usize = 8 * 1024 * 1024;

/// Whether remote fetching is permitted (config flag OR per-run env override).
pub(crate) fn remote_fetch_allowed(cfg: &SourcesConfig) -> bool {
    cfg.enabled || std::env::var("INDEXA_REMOTE_FETCH_ALLOW").as_deref() == Ok("1")
}

/// A GitHub issue/PR coordinate parsed from a URL.
struct GhRef {
    owner: String,
    repo: String,
    number: u64,
}

/// Parse `https://github.com/{owner}/{repo}/(issues|pull)/{n}` into coordinates.
fn parse_github_issue_or_pr(url: &str) -> Option<GhRef> {
    let rest = url
        .strip_prefix("https://github.com/")
        .or_else(|| url.strip_prefix("http://github.com/"))?;
    let parts: Vec<&str> = rest.split('/').collect();
    if parts.len() >= 4 && (parts[2] == "issues" || parts[2] == "pull") {
        let number = parts[3].split(['?', '#']).next()?.parse().ok()?;
        return Some(GhRef {
            owner: parts[0].to_owned(),
            repo: parts[1].to_owned(),
            number,
        });
    }
    None
}

/// Fetch `url` and convert to Markdown, dispatching GitHub issue/PR URLs to the API path.
pub(crate) async fn fetch_source_markdown(url: &str, cfg: &SourcesConfig) -> Result<String> {
    if let Some(gh) = parse_github_issue_or_pr(url) {
        fetch_github(&gh, cfg.timeout_secs, cfg.max_retries).await
    } else {
        fetch_web(url, cfg).await
    }
}

/// Fetch a GitHub issue/PR (title, meta, body, comments) as Markdown via the public API. Uses
/// `GITHUB_TOKEN` if present (higher rate limit); works unauthenticated otherwise.
async fn fetch_github(gh: &GhRef, timeout: u64, retries: u32) -> Result<String> {
    let client = indexa_http_util::http_client(timeout);
    let token = std::env::var("GITHUB_TOKEN").ok().filter(|t| !t.is_empty());
    let api = format!(
        "https://api.github.com/repos/{}/{}/issues/{}",
        gh.owner, gh.repo, gh.number
    );
    let get = |u: &str| {
        let mut rb = client
            .get(u)
            .header("User-Agent", UA)
            .header("Accept", "application/vnd.github+json");
        if let Some(t) = &token {
            rb = rb.bearer_auth(t);
        }
        rb
    };

    let resp = indexa_http_util::send_with_retry(|| get(&api), retries)
        .await
        .context("GitHub API request failed")?;
    if !resp.status().is_success() {
        anyhow::bail!("GitHub API returned HTTP {} for {api}", resp.status());
    }
    let issue_body =
        indexa_http_util::read_body_capped(resp, MAX_FETCH_BYTES, "GitHub issue").await?;
    let issue: serde_json::Value =
        serde_json::from_str(&issue_body).context("parsing GitHub issue JSON")?;
    let title = issue["title"].as_str().unwrap_or("(untitled)");
    let state = issue["state"].as_str().unwrap_or("");
    let user = issue["user"]["login"].as_str().unwrap_or("");
    let body = issue["body"].as_str().unwrap_or("");
    let mut md = format!(
        "# {title}\n\n_GitHub {}/{} #{} · {state} · @{user}_\n\n{body}\n",
        gh.owner, gh.repo, gh.number
    );

    // Comments (best-effort — never fail the whole fetch over them).
    if let Some(curl) = issue["comments_url"].as_str() {
        if let Ok(cresp) = indexa_http_util::send_with_retry(|| get(curl), retries).await {
            if cresp.status().is_success() {
                let parsed = match indexa_http_util::read_body_capped(
                    cresp,
                    MAX_FETCH_BYTES,
                    "GitHub comments",
                )
                .await
                {
                    Ok(b) => serde_json::from_str::<Vec<serde_json::Value>>(&b).ok(),
                    Err(_) => None,
                };
                if let Some(comments) = parsed {
                    if !comments.is_empty() {
                        md.push_str("\n## Comments\n");
                        for c in &comments {
                            let cu = c["user"]["login"].as_str().unwrap_or("");
                            let cb = c["body"].as_str().unwrap_or("");
                            md.push_str(&format!("\n**@{cu}:**\n\n{cb}\n"));
                        }
                    }
                }
            }
        }
    }
    Ok(md)
}

/// Fetch an arbitrary web page and convert it to Markdown (best-effort).
async fn fetch_web(url: &str, cfg: &SourcesConfig) -> Result<String> {
    fetch_web_with(url, cfg, indexa_http_util::system_target_lookup()).await
}

/// [`fetch_web`] with the lookup the proxied path vets targets with (a stub in tests).
async fn fetch_web_with(
    url: &str,
    cfg: &SourcesConfig,
    lookup: indexa_http_util::TargetLookup,
) -> Result<String> {
    // SSRF guard (C11): refuse non-http(s) or a host resolving to a private/loopback/link-local
    // address, and — via the guarded client — any redirect hop to such a host (an external page can
    // otherwise 3xx to 169.254.169.254 / localhost:7620 and pull that into the pack).
    indexa_http_util::validate_public_url_str(url).map_err(|e| anyhow::anyhow!(e))?;
    let (timeout, retries) = (cfg.timeout_secs, cfg.max_retries);
    let resp = match cfg.proxy_url.as_deref() {
        None => {
            let client = indexa_http_util::ssrf_guarded_client_with_lookup(timeout, lookup);
            indexa_http_util::send_with_retry(|| client.get(url).header("User-Agent", UA), retries)
                .await
                .map_err(|e| {
                    let msg =
                        web_fetch_failed(indexa_http_util::is_direct_connect_failure(&e), |k| {
                            std::env::var(k).ok()
                        });
                    anyhow::Error::new(e).context(msg)
                })?
        }
        Some(raw) => {
            // Opt-in: every URL in the redirect chain is checked and its host resolved and
            // vetted locally, and the proxy is only asked to CONNECT to that vetted IP.
            let (proxy, display) =
                indexa_http_util::validate_proxy_url(raw).map_err(|e| anyhow::anyhow!(e))?;
            let pinned =
                indexa_http_util::pinned_proxy(timeout, &proxy).map_err(|e| anyhow::anyhow!(e))?;
            eprintln!("{}", proxied_fetch_warning(&display));
            indexa_http_util::proxied_get_vetted(&pinned, url, UA, retries, lookup)
                .await
                .map_err(|e| {
                    let text = e.to_string();
                    anyhow::anyhow!(scrub_userinfo(&text, proxy.username(), proxy.password()))
                        .context(format!(
                            "web fetch through [sources] proxy_url ({display}) failed"
                        ))
                })?
        }
    };
    if !resp.status().is_success() {
        anyhow::bail!("HTTP {} fetching {url}", resp.status());
    }
    let html = indexa_http_util::read_body_capped(resp, MAX_FETCH_BYTES, "web page").await?;
    // Drop <script>/<style> blocks first so their JS/CSS can't leak into the Markdown.
    let cleaned = strip_blocks(&strip_blocks(&html, "script"), "style");
    let md = htmd::convert(&cleaned).context("converting HTML to Markdown")?;
    if md.trim().is_empty() {
        anyhow::bail!("converted page was empty — not HTML, or no extractable text");
    }
    Ok(md)
}

/// The context for a failed web-page fetch. The SSRF-guarded client bypasses proxies, so when a
/// direct connection failed or timed out (`connect_failed`) and a proxy is configured in the
/// environment, the plain message would hide the likely cause: a network that only allows outbound
/// traffic through that proxy. Any other failure (a deliberate SSRF refusal, a bad response from a
/// server that was reached) gets no proxy hint: the proxy is not why it failed.
fn web_fetch_failed(connect_failed: bool, env: impl Fn(&str) -> Option<String>) -> String {
    if !connect_failed {
        return "web fetch failed".to_owned();
    }
    const PROXY_VARS: [&str; 6] = [
        "HTTPS_PROXY",
        "https_proxy",
        "HTTP_PROXY",
        "http_proxy",
        "ALL_PROXY",
        "all_proxy",
    ];
    match PROXY_VARS
        .into_iter()
        .find(|k| env(k).is_some_and(|v| !v.is_empty()))
    {
        Some(var) => format!(
            "web fetch failed: could not connect directly ({var} is set, but web-page fetches \
             make direct connections by default so the SSRF guard can resolve and check the \
             target itself; behind a trusted outbound proxy that blocks private, loopback and \
             metadata addresses, set `[sources] proxy_url` in config.toml)"
        ),
        None => "web fetch failed".to_owned(),
    }
}

/// The stderr line printed before every proxied web-page fetch. `display` is the
/// credential-free `scheme://host:port` from `validate_proxy_url`.
fn proxied_fetch_warning(display: &str) -> String {
    format!(
        "note: fetching via configured [sources] proxy_url ({display}); each target is \
         resolved and checked locally first, and the proxy is asked to CONNECT to that checked \
         IP only (address pinned; the host name is never sent to the proxy)."
    )
}

/// Defence in depth: remove the proxy's userinfo from an error text, in case a lower layer ever
/// echoes the proxy URL. The password is replaced wherever it appears; the username only in its
/// `user@` / `user:` userinfo forms, so a username that is also an ordinary word elsewhere in the
/// text stays readable.
fn scrub_userinfo(text: &str, username: &str, password: Option<&str>) -> String {
    let mut out = text.to_owned();
    if let Some(pass) = password.filter(|p| !p.is_empty()) {
        out = out.replace(pass, "***");
    }
    if !username.is_empty() {
        out = out.replace(&format!("{username}:***@"), "***@");
        out = out.replace(&format!("{username}@"), "***@");
    }
    out
}

/// Remove every `<tag …>…</tag>` block (case-insensitive) from `html`. Used to drop `<script>`
/// and `<style>` before HTML→Markdown so their bodies don't leak into the output. Byte-offset safe:
/// `to_ascii_lowercase` only changes ASCII case, preserving length + char boundaries.
fn strip_blocks(html: &str, tag: &str) -> String {
    let lower = html.to_ascii_lowercase();
    let open = format!("<{tag}");
    let close = format!("</{tag}>");
    let mut out = String::with_capacity(html.len());
    let mut i = 0;
    while i < html.len() {
        match lower[i..].find(&open) {
            Some(rel) => {
                let start = i + rel;
                out.push_str(&html[i..start]);
                match lower[start..].find(&close) {
                    Some(crel) => i = start + crel + close.len(),
                    None => break, // unterminated — drop the remainder
                }
            }
            None => {
                out.push_str(&html[i..]);
                break;
            }
        }
    }
    out
}

/// Write fetched Markdown to `<data_dir>/sources/<slug>-<sha8>.md` with a provenance header.
/// Returns the cache-file path. `label` overrides the URL-derived slug. The filename keys on the
/// URL hash, so re-fetching the same URL overwrites in place (no duplicate cache files).
pub(crate) fn cache_source(
    data_dir: &Path,
    url: &str,
    label: Option<&str>,
    content: &str,
) -> Result<PathBuf> {
    let dir = data_dir.join("sources");
    std::fs::create_dir_all(&dir).with_context(|| format!("creating {}", dir.display()))?;
    let sha = hex_digest(Sha256::digest(url.as_bytes()));
    let slug = label.map(slugify).unwrap_or_else(|| slug_from_url(url));
    let path = dir.join(format!("{slug}-{}.md", &sha[..8]));
    let body = format!("<!-- indexa remote source: {url} -->\n\n{content}");
    std::fs::write(&path, body).with_context(|| format!("writing {}", path.display()))?;
    Ok(path)
}

/// Lowercase, keep alphanumerics, collapse the rest to single dashes, cap at 48 chars.
fn slugify(s: &str) -> String {
    let mut out = String::with_capacity(s.len().min(48));
    let mut prev_dash = false;
    for ch in s.chars() {
        if ch.is_ascii_alphanumeric() {
            out.push(ch.to_ascii_lowercase());
            prev_dash = false;
        } else if !prev_dash {
            out.push('-');
            prev_dash = true;
        }
        if out.len() >= 48 {
            break;
        }
    }
    let trimmed = out.trim_matches('-').to_owned();
    if trimmed.is_empty() {
        "source".to_owned()
    } else {
        trimmed
    }
}

/// Derive a slug from a URL's host + path (drops the scheme).
fn slug_from_url(url: &str) -> String {
    let no_scheme = url
        .strip_prefix("https://")
        .or_else(|| url.strip_prefix("http://"))
        .unwrap_or(url);
    slugify(no_scheme)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_github_issue_and_pr_urls() {
        let i =
            parse_github_issue_or_pr("https://github.com/harf-promo/indexa/issues/219").unwrap();
        assert_eq!(
            (i.owner.as_str(), i.repo.as_str(), i.number),
            ("harf-promo", "indexa", 219)
        );
        let p =
            parse_github_issue_or_pr("https://github.com/rust-lang/rust/pull/12345?foo=1").unwrap();
        assert_eq!(
            (p.owner.as_str(), p.repo.as_str(), p.number),
            ("rust-lang", "rust", 12345)
        );
        // Non-issue GitHub URLs and other hosts are not GitHub-issue refs.
        assert!(parse_github_issue_or_pr("https://github.com/harf-promo/indexa").is_none());
        assert!(parse_github_issue_or_pr("https://example.com/issues/1").is_none());
    }

    #[test]
    fn web_fetch_failure_names_an_ignored_proxy() {
        let https = |k: &str| (k == "HTTPS_PROXY").then(|| "http://proxy:3128".to_owned());
        let msg = web_fetch_failed(true, https);
        assert!(
            msg.contains("HTTPS_PROXY is set")
                && msg.contains("direct connections by default")
                && msg.contains("[sources] proxy_url"),
            "{msg}"
        );
        assert!(!msg.contains("3128"), "never echo the proxy's value: {msg}");
        assert!(
            !msg.contains('#'),
            "no internal PR numbers in user text: {msg}"
        );
        let msg = web_fetch_failed(true, |k| {
            (k == "all_proxy").then(|| "socks5://proxy:1080".into())
        });
        assert!(msg.contains("all_proxy is set"), "{msg}");
        // No proxy, or only an empty variable: the plain message.
        assert_eq!(web_fetch_failed(true, |_| None), "web fetch failed");
        assert_eq!(
            web_fetch_failed(true, |k| (k == "HTTP_PROXY").then(String::new)),
            "web fetch failed"
        );
        // A failure that is not a failed direct connection (an SSRF refusal, a server that was
        // reached but answered badly) never blames the proxy.
        assert_eq!(web_fetch_failed(false, https), "web fetch failed");
    }

    #[test]
    fn proxied_fetch_warning_and_error_scrub_never_show_credentials() {
        let raw = "http://svc_user:TopSecret123@proxy.corp.example:3128/p?tok=xyz";
        let (proxy, display) = indexa_http_util::validate_proxy_url(raw).unwrap();
        let warning = proxied_fetch_warning(&display);
        assert!(
            warning.contains("http://proxy.corp.example:3128")
                && warning.contains("address pinned")
                && warning.contains("checked locally"),
            "{warning}"
        );
        for secret in ["svc_user", "TopSecret123", "tok=xyz"] {
            assert!(!warning.contains(secret), "{warning}");
        }
        let scrubbed = scrub_userinfo(
            &format!("error connecting to {raw}"),
            proxy.username(),
            proxy.password(),
        );
        assert!(
            !scrubbed.contains("svc_user") && !scrubbed.contains("TopSecret123"),
            "{scrubbed}"
        );
    }

    #[tokio::test]
    async fn web_fetch_goes_through_the_configured_proxy_only_when_set() {
        use std::io::{BufRead, Write};
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let server = std::thread::spawn(move || {
            let (stream, _) = listener.accept().unwrap();
            let mut reader = std::io::BufReader::new(stream.try_clone().unwrap());
            let mut read_head = || {
                let mut first = String::new();
                reader.read_line(&mut first).unwrap();
                let mut line = String::new();
                while reader.read_line(&mut line).unwrap() > 2 {
                    line.clear();
                }
                first
            };
            // A CONNECT proxy: accept the tunnel, then act as the origin inside it.
            let connect_line = read_head();
            write!(&stream, "HTTP/1.1 200 Connection established\r\n\r\n").unwrap();
            let request_line = read_head();
            let body = "<html><body><h1>Guide</h1><p>via proxy</p></body></html>";
            write!(
                &stream,
                "HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nContent-Length: {}\r\n\
                 Connection: close\r\n\r\n{body}",
                body.len()
            )
            .unwrap();
            (connect_line, request_line)
        });
        let cfg = SourcesConfig {
            enabled: true,
            timeout_secs: 5,
            max_retries: 0,
            proxy_url: Some(format!("http://127.0.0.1:{port}")),
        };
        // docs.example.com "resolves" (stub lookup) to a public address that is never contacted
        // directly: the page can only come back through the stub proxy, which is asked to
        // CONNECT to that pinned IP, never the name.
        let md = fetch_web_with(
            "http://docs.example.com/guide",
            &cfg,
            lookup_to("93.184.216.34"),
        )
        .await
        .unwrap();
        assert!(md.contains("Guide") && md.contains("via proxy"), "{md}");
        assert_eq!(
            server.join().unwrap(),
            (
                "CONNECT 93.184.216.34:80 HTTP/1.1\r\n".to_owned(),
                "GET /guide HTTP/1.1\r\n".to_owned()
            )
        );
    }

    #[tokio::test]
    async fn web_fetch_rejects_an_unsupported_proxy_scheme_without_echoing_it() {
        let cfg = SourcesConfig {
            enabled: true,
            timeout_secs: 5,
            max_retries: 0,
            proxy_url: Some("socks5://svc_user:TopSecret123@proxy.corp.example:1080".to_owned()),
        };
        let err = fetch_web("http://docs.example.com/guide", &cfg)
            .await
            .unwrap_err();
        let text = format!("{err:#}");
        assert!(
            text.contains("must start with http:// or https://"),
            "{text}"
        );
        assert!(
            !text.contains("TopSecret123") && !text.contains("svc_user"),
            "{text}"
        );
    }

    /// A target lookup that answers every host with `ip`.
    fn lookup_to(ip: &'static str) -> indexa_http_util::TargetLookup {
        std::sync::Arc::new(move |_host: String| {
            let ip: std::net::IpAddr = ip.parse().unwrap();
            Box::pin(async move { Ok(vec![ip]) })
        })
    }

    #[tokio::test]
    async fn proxied_web_fetch_refuses_a_target_that_resolves_to_a_private_address() {
        let proxy = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let cfg = SourcesConfig {
            enabled: true,
            timeout_secs: 5,
            max_retries: 2,
            proxy_url: Some(format!(
                "http://svc_user:TopSecret123@127.0.0.1:{}",
                proxy.local_addr().unwrap().port()
            )),
        };
        for ip in ["10.0.0.5", "127.0.0.1", "169.254.169.254"] {
            let err = fetch_web_with("http://docs.example.com/guide", &cfg, lookup_to(ip))
                .await
                .unwrap_err();
            let text = format!("{err:#}");
            assert!(text.contains("refused by the SSRF guard"), "{ip}: {text}");
            assert!(
                !text.contains("TopSecret123") && !text.contains("svc_user"),
                "{text}"
            );
        }
        proxy.set_nonblocking(true).unwrap();
        assert_eq!(
            proxy.accept().map(|_| ()).unwrap_err().kind(),
            std::io::ErrorKind::WouldBlock,
            "a refused target never reaches the proxy"
        );
    }

    #[tokio::test]
    async fn web_fetch_without_proxy_url_never_uses_a_proxy() {
        // Default off: with `proxy_url` unset the fetch resolves the target itself through the
        // guarded resolver (which refuses this private answer), so nothing reaches any proxy.
        let proxy = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let cfg = SourcesConfig {
            enabled: true,
            timeout_secs: 5,
            max_retries: 0,
            proxy_url: None,
        };
        assert!(
            SourcesConfig::default().proxy_url.is_none(),
            "off by default"
        );
        let err = fetch_web_with("http://docs.example.com/guide", &cfg, lookup_to("10.0.0.5"))
            .await
            .unwrap_err();
        let text = format!("{err:#}");
        assert!(
            text.contains("resolves to a non-public address (10.0.0.5)"),
            "the direct guarded resolver refused it: {text}"
        );
        proxy.set_nonblocking(true).unwrap();
        assert_eq!(
            proxy.accept().map(|_| ()).unwrap_err().kind(),
            std::io::ErrorKind::WouldBlock,
            "nothing reached a proxy"
        );
    }

    #[test]
    fn strip_blocks_removes_script_and_style() {
        let html =
            "<p>keep</p><style>body{color:red}</style><div>also</div><SCRIPT>evil()</SCRIPT>end";
        let cleaned = strip_blocks(&strip_blocks(html, "script"), "style");
        assert!(!cleaned.contains("color:red"), "css leaked: {cleaned}");
        assert!(!cleaned.contains("evil()"), "js leaked: {cleaned}");
        assert!(cleaned.contains("keep") && cleaned.contains("also") && cleaned.contains("end"));
    }

    #[test]
    fn slug_from_url_is_filesystem_safe() {
        let s = slug_from_url("https://docs.rs/serde/latest/serde/index.html");
        assert!(!s.contains('/') && !s.contains(':') && !s.contains('.'));
        assert!(s.starts_with("docs-rs-serde"));
        assert!(s.len() <= 48);
        assert_eq!(slugify("!!!"), "source"); // degenerate input never yields an empty name
    }
}
