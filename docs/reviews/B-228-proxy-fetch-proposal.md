# B-228 — Opt-in proxy support for `indexa pack add-url` web fetches (proposal)

**Status:** Proposal / security trade-off review — owner product & security decision left open.
**Scope:** Documentation and design only. No runtime behavior, configuration schema, CLI flag, environment variable, Cargo lockfile, or SSRF guard check is changed by this document.

---

## 1. Background and problem statement

`indexa pack add-url` ([crates/cli/src/lib.rs](../../crates/cli/src/lib.rs) lines 1281–1297, dispatched from [apps/indexa/src/main.rs](../../apps/indexa/src/main.rs) line 161 to `cmd_pack_add_url` in [apps/indexa/src/commands/pack.rs](../../apps/indexa/src/commands/pack.rs) lines 141–178) ingests a remote document into a Context Pack as a cached Markdown file under `<data_dir>/sources/`. Remote fetching is off by default and requires `[sources] enabled = true` in `config.toml` ([crates/core/src/config.rs](../../crates/core/src/config.rs) lines 100–118) or `INDEXA_REMOTE_FETCH_ALLOW=1` per invocation (`remote_fetch_allowed` in [apps/indexa/src/commands/sources.rs](../../apps/indexa/src/commands/sources.rs) lines 25–27). MCP (`add_pack_paths` in [crates/mcp/src/packs.rs](../../crates/mcp/src/packs.rs) lines 69–75) accepts local filesystem paths only; `add-url` is CLI-only.

Inside `fetch_source_markdown` ([apps/indexa/src/commands/sources.rs](../../apps/indexa/src/commands/sources.rs) lines 54–60), URLs split into two distinct HTTP client paths:

1. **GitHub issues and PRs (`fetch_github`, lines 64–129):** URLs matching `http(s)://github.com/{owner}/{repo}/(issues|pull)/{n}` (`parse_github_issue_or_pr`, lines 37–51) call `indexa_http_util::http_client(timeout)` ([crates/http-util/src/lib.rs](../../crates/http-util/src/lib.rs) lines 12–18) against `https://api.github.com/repos/{owner}/{repo}/issues/{number}`. Because the origin is fixed to `api.github.com` rather than an arbitrary user-supplied host, `http_client` keeps `reqwest`'s default environment-proxy matching (`HTTP_PROXY`, `HTTPS_PROXY`, `ALL_PROXY`, `NO_PROXY`).
2. **Arbitrary web pages (`fetch_web`, lines 132–158):** Every other URL is checked with `validate_public_url_str(url)` (line 136) and fetched through `indexa_http_util::ssrf_guarded_client(timeout)` (line 137), which calls `.no_proxy()` on the underlying `reqwest::ClientBuilder`.

Users behind a mandatory corporate egress proxy or restricted container/VM network (where direct outbound TCP to `:80`/`:443` is dropped by firewall policy and all internet access must traverse an HTTP `CONNECT`/forward proxy) cannot use `indexa pack add-url` for non-GitHub URLs. When that direct connection fails or times out, Indexa already detects the ignored proxy environment variable and explains why it failed (`web_fetch_failed` in [apps/indexa/src/commands/sources.rs](../../apps/indexa/src/commands/sources.rs) lines 165–188; documented in [docs/config.md](../config.md#remote-sources) lines 515–519), without offering a way to route generic web fetches through a proxy.

This proposal documents why `.no_proxy()` is load-bearing for the current SSRF invariant, compares keeping the current client against an explicit default-off proxy path and safer alternatives, enumerates what can and cannot be validated when DNS resolves at a proxy (including redirect and private-address attack vectors), and specifies a concrete default-off design and regression-test plan if the owner decides to support proxied fetches.

---

## 2. Why `.no_proxy()` exists in `ssrf_guarded_client` (exact source citations)

### 2.1 Guard architecture in `crates/http-util/src/lib.rs`

`ssrf_guarded_client` ([crates/http-util/src/lib.rs](../../crates/http-util/src/lib.rs) lines 345–354) and `ssrf_guarded_client_with_lookup` (lines 356–374) enforce a multi-layer SSRF defense introduced in `#574` (`c430b37`) and hardened in `#577` (`e6da19e`), `#582` (`8ff314e`), and `#618` (`227b115`):

- **Non-public IP blocklists (`BLOCKED_V4`, `BLOCKED_V6`, `ip_is_blocked`, lines 43–131):**
  - `BLOCKED_V4` (lines 43–65) blocks 18 non-public IPv4 prefixes, including `0.0.0.0/8`, RFC 1918 private space (`10.0.0.0/8`, `172.16.0.0/12`, `192.168.0.0/16`), CGNAT (`100.64.0.0/10`), loopback (`127.0.0.0/8`), link-local / cloud metadata (`169.254.0.0/16`, covering `169.254.169.254`), IETF protocol assignments, `TEST-NET-1/2/3`, AS112, AMT, 6to4 relay anycast, benchmarking (`198.18.0.0/15`), multicast (`224.0.0.0/4`), and reserved/broadcast (`240.0.0.0/4`).
  - `BLOCKED_V6` (lines 71–95) blocks 20 non-public IPv6 prefixes, including `::/96` (`::` and `::1`), local-use NAT64 (`64:ff9b:1::/48`), discard (`100::/64`), dummy (`100:0:0:1::/64`), Teredo (`2001::/32`), PCP/TURN/DNS-SD anycast (`2001:1::/32`), benchmarking (`2001:2::/48`), AMT (`2001:3::/32`), AS112 (`2001:4:112::/48`, `2620:4f:8000::/48`), ORCHID/ORCHIDv2 (`2001:10::/28`, `2001:20::/28`), DRIP (`2001:30::/28`), documentation (`2001:db8::/32`, `3fff::/20`), SRv6 (`5f00::/16`), unique-local (`fc00::/7`), link-local (`fe80::/10`), deprecated site-local (`fec0::/10`), and multicast (`ff00::/8`).
  - `ip_is_blocked` (lines 101–131) checks `BLOCKED_V4`/`BLOCKED_V6` and extracts embedded IPv4 addresses from IPv4-mapped (`::ffff:0:0/96`), well-known NAT64 (`64:ff9b::/96`), and 6to4 (`2002::/16`) IPv6 addresses so `64:ff9b::a9fe:a9fe` (`169.254.169.254`) and `::ffff:127.0.0.1` are blocked while NAT64 synthesis of public IPv4 destinations still works.
- **No-DNS URL pre-validation (`validate_public_url`, lines 253–274; `validate_public_url_str`, lines 277–280):**
  - Enforces `"http" | "https"` schemes (lines 254–257) and non-empty host (line 258).
  - Parses IP-literal hosts after `reqwest::Url::parse` canonicalizes alternate IPv4 notations (`http://2130706433/`, `http://0x7f.1/`, `http://0177.0.0.1/`, `http://127.1/`) and bracketed IPv6 literals, rejecting any address matching `ip_is_blocked` (lines 260–272).
  - **Crucial detail (line 265):** Non-IP hostnames (including `localhost`) return `Ok(())` without touching DNS so there is no check-then-connect TOCTOU / DNS-rebinding window; hostname vetting is deferred entirely to `SsrfGuardResolver` at connect time.
- **Connect-time DNS vetting and address pinning (`SsrfGuardResolver`, lines 308–343; `vet_resolved`, lines 228–242):**
  - Implements `reqwest::dns::Resolve`. Resolves each hostname once via `system_lookup()` (`tokio::net::lookup_host`, lines 293–302).
  - `vet_resolved` (lines 228–242) rejects empty answers and **refuses the entire RRset if any returned IP is blocked** (preventing happy-eyeballs / connection-fallback attacks from an unreachable public IP to a live private IP in a mixed DNS answer).
  - Returns the exact vetted `SocketAddr` iterator to `reqwest`/`hyper`, pinning the TCP dial to the checked IPs so an attacker's authoritative DNS server cannot rebind between validation and `connect()`.
- **Per-hop redirect validation (`ssrf_guarded_client_with_lookup`, lines 357–365):**
  - `reqwest::redirect::Policy::custom` caps redirects at 5 hops (`attempt.previous().len() >= 5`) and runs `validate_public_url(attempt.url())` on every hop, wrapping policy refusals in `SsrfBlocked` (lines 137–145). Any redirect to a hostname subsequently resolves through `SsrfGuardResolver`.
- **Proxy bypass (`.no_proxy()`, line 371, and doc comment lines 348–349):**
  - `ssrf_guarded_client`'s rustdoc states the invariant directly: *"Proxies are disabled: a proxy resolves the target itself, out of the guard's sight."*
- **Non-retry and error classification (`send_with_retry`, lines 400–430; `is_ssrf_refusal`, lines 188–190; `is_direct_connect_failure`, lines 197–199):**
  - `send_with_retry` never retries `SsrfBlocked` (`!is_ssrf_block(&e)`, line 421) or definitive NXDOMAIN/NODATA answers (`!chain_has::<Unresolvable>(&e)`, line 422; `is_no_such_host`, lines 209–223).
  - `is_direct_connect_failure` returns `(err.is_connect() || err.is_timeout()) && !is_ssrf_block(err)` so callers distinguish pre-server network failures from deliberate SSRF blocks or upstream HTTP errors.

### 2.2 Existing caller and proxy-hint behavior in `apps/indexa/src/commands/sources.rs`

In `fetch_web` ([apps/indexa/src/commands/sources.rs](../../apps/indexa/src/commands/sources.rs) lines 132–158):

1. `validate_public_url_str(url)` runs up front (line 136).
2. `ssrf_guarded_client(timeout)` executes the GET via `send_with_retry` (lines 137–146).
3. On error, `web_fetch_failed(indexa_http_util::is_direct_connect_failure(&e), |k| std::env::var(k).ok())` (lines 142–144, 165–188) checks `HTTPS_PROXY`, `https_proxy`, `HTTP_PROXY`, `http_proxy`, `ALL_PROXY`, and `all_proxy` in order **only when `is_direct_connect_failure(&e)` is true**. When one is non-empty, it attaches:
   > `web fetch failed: could not connect directly (<VAR> is set, but web-page fetches make direct connections only; proxies are bypassed so the SSRF guard can resolve and check the target itself)`
   It never echoes the proxy variable's value (which may embed `user:password@` credentials), verified by `web_fetch_failure_names_an_ignored_proxy` (lines 294–321) and `only_a_failure_to_reach_any_server_counts_as_a_direct_connect_failure` ([crates/http-util/src/lib.rs](../../crates/http-util/src/lib.rs) lines 964–1019).

### 2.3 Why simply removing `.no_proxy()` breaks both security and functionality in `reqwest 0.13`

`crates/http-util/Cargo.toml` (line 15) builds `reqwest 0.13` with `default-features = false, features = ["json", "rustls"]`. Even with `default-features = false`, `reqwest::ClientBuilder::new()` defaults `auto_sys_proxy: true` via `hyper-util`'s `client-proxy` matcher (reading `HTTP_PROXY`, `HTTPS_PROXY`, `ALL_PROXY`, and `NO_PROXY` from the process environment; note that `socks` and OS-registry `system-proxy` are **not** compiled in).

When `reqwest` routes a request through an HTTP/HTTPS proxy:

- **Target DNS moves off-box:** For `https://` URLs, `reqwest` opens a `hyper_util::client::legacy::connect::proxy::Tunnel` to the **proxy's** URI and sends `CONNECT <target-host>:<port> HTTP/1.1` without resolving `<target-host>` locally. For `http://` URLs, `reqwest` dials the **proxy's** URI and sends an absolute-form `GET http://<target-host>/... HTTP/1.1`. In both cases, `SsrfGuardResolver` is **never invoked for `<target-host>`**.
- **`SsrfGuardResolver` runs against the proxy's own hostname instead:** `HttpConnector` uses the client's configured `dns_resolver` to resolve the **proxy URI's host**. Simply dropping `.no_proxy()` on `ssrf_guarded_client` causes two simultaneous failures:
  1. A proxy configured by corporate hostname (e.g. `http://proxy.corp.internal:3128` resolving to `10.x.x.x` or `http://localhost:8080` resolving to `127.0.0.1`) is **refused by `SsrfGuardResolver` itself** as an SSRF block.
  2. A proxy configured by IP literal (e.g. `http://10.0.0.2:3128` or `http://127.0.0.1:8080`) skips DNS resolution in `HttpConnector`, connects to the private/loopback proxy without calling `SsrfGuardResolver` at all, and silently disables all hostname SSRF and DNS-rebinding checks whenever `HTTP(S)_PROXY` happens to be set in the user's shell.

---

## 3. Options comparison

| Dimension | Option A: Retain direct-only `ssrf_guarded_client` (status quo) | Option B: Explicit default-off opt-in proxy path (`[sources] proxy_url`) | Option C1: Fetch externally (`curl` / browser) + `indexa pack add` | Option C2: Mandatory egress-filtering proxy (Smokescreen / Squid ACLs) + Option B or external tool |
| --- | --- | --- | --- | --- |
| **Default SSRF posture** | Full local URL + connect-time DNS pinning (`SsrfGuardResolver`) on every hop. | Identical to Option A when unset (default). When opted in, keeps URL/scheme/IP-literal/`localhost`/redirect-URL checks; delegates target DNS/IP vetting to the proxy. | Full local posture preserved; Indexa makes zero proxied web requests. | Restores full IP-level SSRF blocking **at the proxy** while allowing proxied egress. |
| **Works behind mandatory corporate HTTP(S) proxy?** | No (fails with `web_fetch_failed` proxy hint; GitHub issue/PR API fetches still work). | Yes, once the operator explicitly configures the proxy in `config.toml`. | Yes (operator runs `curl -L --max-filesize 8M <url> -o page.html` and `indexa pack add`). | Yes, with strongest enterprise security posture. |
| **Protection against public domain → `127.0.0.1` / `169.254.169.254` / RFC 1918 via DNS** | Enforced in-process by `vet_resolved` + DNS pinning. | **Not enforceable in-process**; depends entirely on the proxy's destination-IP ACLs (and optional `allowed_hosts`). | N/A inside Indexa (shifts risk to user's manual `curl` command, where user inspects output). | Enforced at proxy connect time (e.g. Smokescreen `--deny-range` or Squid `dst` ACLs). |
| **Protection against `3xx` redirect to IP literals (`169.254.169.254`, `0x7f.1`)** | Enforced by custom `redirect::Policy` (`validate_public_url`). | **Preserved** in-process by keeping the same custom `redirect::Policy` on every hop. | Depends on external tool (`curl` follows redirects to private IPs unless `--proto-redir` / proxy blocks). | Enforced both client-side (if paired with Option B) and at the proxy. |
| **Protection against internal corporate hostnames (`wiki.corp.internal`)** | Blocked if internal DNS resolves to RFC 1918/ULA. | **Reachable** if the proxy can resolve and reach intranet hosts (unless `allowed_hosts` restricts domains or proxy denies intranet). | User explicitly chooses what they download. | Blocked only if egress proxy sits in an untrusted DMZ or denies intranet subnets. |
| **Engineering & dependency cost** | Zero. | Small, self-contained (`crates/http-util`, `crates/core`, `apps/indexa/src/commands/sources.rs`, docs); zero new crates for `http`/`https` proxies. | Zero code changes; doc recipe in `docs/config.md` / `docs/TROUBLESHOOTING.md`. | Ops/infra requirement on the user's proxy; pairs with Option B or C1. |

### Why "resolve locally, then rewrite the proxied request to an IP literal" is NOT a viable Option C3

A tempting hybrid is resolving `example.com` locally via `SsrfGuardResolver`, vetting `93.184.216.34`, and asking the proxy to `CONNECT 93.184.216.34:443`. That fails in real proxy deployments for three independent reasons:

1. **Split-horizon / no external DNS on the client:** Many corporate networks that block direct `:80`/`:443` egress also provide **no external DNS resolution** on workstations; only the proxy resolves internet names. Local `lookup_host` fails with `EAI_NONAME` / timeout before a single packet reaches the proxy.
2. **TLS SNI and proxy hostname ACLs:** Sending `CONNECT 93.184.216.34:443` deprives domain-filtering proxies of the target hostname in `CONNECT` and commonly triggers corporate proxy policy blocks ("raw IP `CONNECT` denied").
3. **CDN / virtual-host routing and TLS verification:** Wrapping a custom `rustls` handshake with the original `ServerName` over a raw-IP `CONNECT` tunnel breaks HTTP proxies that inspect/match `CONNECT` authority against TLS SNI.

---

## 4. What can and cannot be validated when DNS resolves at the proxy

When an HTTP/HTTPS proxy performs target name resolution (`CONNECT host:port` or `GET http://host/...`), the trust boundary moves from Indexa's socket dialer to the proxy's socket dialer.

### 4.1 Checks Indexa CAN still enforce client-side (before request and on every `3xx` hop)

| Check | Mechanism | Current status in `crates/http-util` |
| --- | --- | --- |
| **URL scheme allowlist (`http`, `https` only)** | `validate_public_url` ([crates/http-util/src/lib.rs](../../crates/http-util/src/lib.rs) lines 254–257) | Already enforced on initial URL and every redirect hop (`file://`, `ftp://`, `data:`, `gopher://` refused). |
| **Non-empty host** | `validate_public_url` (line 258) | Already enforced. |
| **Canonical & obfuscated IPv4/IPv6 literals** | `reqwest::Url::parse` + `validate_public_url` + `ip_is_blocked` (lines 101–131, 259–272) | Already blocks `127.0.0.1`, `169.254.169.254`, RFC 1918, CGNAT, decimal `2130706433`, hex `0x7f.1`, octal `0177.0.0.1`, shortened `127.1`, `[::1]`, `[::ffff:127.0.0.1]`, `[64:ff9b::a9fe:a9fe]`, `[2002:7f00:1::1]`, and all 38 v4/v6 ranges on both initial URLs and redirect `Location` headers. |
| **RFC 6761 reserved local hostnames (`localhost`, `*.localhost`, `.local`)** | **Must be added to `validate_public_url` if Option B ships** (see §6.2) | **Gap today without DNS:** `validate_public_url` (line 265) currently passes `"localhost"` through as a hostname because `SsrfGuardResolver` catches `127.0.0.1`/`::1` at connect time. Without `SsrfGuardResolver`, `http://localhost:7620/` must be rejected syntactically (case-insensitive, stripping trailing `.`). |
| **Redirect hop cap (max 5) & per-hop URL re-validation** | `reqwest::redirect::Policy::custom` (lines 357–365) | Preserved if the proxied client uses the exact same `redirect::Policy`. |
| **No-bypass proxy pinning (preventing silent fallback to unpinned direct dial)** | `reqwest::Proxy::all(proxy_url)?.no_proxy(None)` | Enforces that **every** `http` and `https` request/hop traverses the configured proxy, ignoring `NO_PROXY` so no hop falls back to an unpinned local `GaiResolver`. |
| **Optional hostname allowlist (`allowed_hosts`)** | Pre-request + per-redirect-hop suffix/exact domain check | Can restrict proxied fetches (and redirect hops) to approved public domains (e.g. `docs.rs`, `github.com`). |
| **End-to-end TLS verification (`https://`)** | `rustls` + `rustls-platform-verifier` inside `CONNECT` tunnel | Verified end-to-end against OS trust roots (unless the host trusts an enterprise TLS-inspection CA). |
| **Timeouts, no-retry on SSRF refusal, 8 MB body cap, `<script>`/`<style>` strip, export secret redaction** | `connect_timeout(10s)`, `timeout(timeout_secs)`, `send_with_retry`, `read_body_capped(MAX_FETCH_BYTES)`, `strip_blocks`, pack export redactor | Fully preserved in-process. |

### 4.2 Checks Indexa CANNOT enforce client-side when DNS resolves at the proxy

1. **Arbitrary hostnames whose `A`/`AAAA`/`CNAME` records resolve to blocked IPs:**
   - Wildcard/attacker DNS services (e.g. `http://127.0.0.1.nip.io/`, `http://169.254.169.254.nip.io/`, or an attacker-owned domain with `A 169.254.169.254` or `A 10.0.0.5`) look identical to ordinary public hostnames syntactically. Indexa cannot distinguish `docs.example.com` from `metadata.attacker.example` without resolving DNS from the same vantage point as the proxy and pinning the proxy's outbound socket — which standard HTTP `CONNECT`/forward proxies do not expose.
2. **Internal / split-horizon intranet hostnames reachable by the proxy ("confused deputy"):**
   - Corporate proxies frequently sit on networks that can resolve and reach internal hostnames (`https://intranet.corp.example/`, `http://jenkins.internal:8080/`, `http://metadata.google.internal/`). Because `pack add-url` converts the response body into Markdown cached under `<data_dir>/sources/` and adds it to a Context Pack that may later be exported to a cloud LLM, fetching an attacker-influenced URL (or following an open redirect from a public blog post to an internal corporate URL) can pull internal content into an exportable pack if the proxy permits intranet destinations.
3. **Loopback and cloud metadata on the proxy host itself (or workstation localhost via a local proxy):**
   - If the user points `proxy_url` at a **local** proxy running on their own machine (`127.0.0.1:8080` — e.g. `mitmproxy`, Clash, Proxifier, an SSH tunnel, or a corporate agent) that does not block loopback/private targets, a hostname resolving to `127.0.0.1` reaches services bound to `127.0.0.1` on the user's workstation (including `indexa serve` on `:7620` or Ollama on `:11434`).
   - If the proxy runs on a cloud VM (EC2/GCE/Azure) without egress IP filtering, a hostname resolving to `169.254.169.254` reaches **the proxy VM's own instance metadata service**.
4. **DNS rebinding at the proxy's resolver:**
   - Even if a proxy performs a naive pre-check lookup without pinning its own outbound `connect()` IP, a low-TTL DNS record can rebind at the proxy. Only proxies that check the resolved IP they actually dial (such as Smokescreen or Squid ACLs evaluated on resolved `dst` IPs without re-lookup) prevent this.

---

## 5. Concrete redirect and private-address attack cases

| # | Attack scenario | Direct `ssrf_guarded_client` today | Opt-in proxied client (with proposed guards) | Residual requirement |
| --- | --- | --- | --- | --- |
| **A1** | Initial URL or `302` hop to private/loopback/metadata IP literal (`http://169.254.169.254/latest/meta-data/`, `http://10.0.0.5/`, `http://[::1]:7620/`) | **Blocked** (`validate_public_url` on initial URL and in `redirect::Policy`, tested at [crates/http-util/src/lib.rs](../../crates/http-util/src/lib.rs) lines 470–513, 889–961). | **Blocked locally** before contacting the proxy (initial) or before following the `302` (hop), with `is_ssrf_refusal == true` and zero retries. | None (handled client-side). |
| **A2** | Initial URL or `302` hop to alternate-notation IP literal (`http://0x7f.1:7620/`, `http://2130706433/`, `http://0251.0376.0251.0376/`, `http://[64:ff9b::a9fe:a9fe]/`) | **Blocked** (`Url::parse` normalizes; `ip_is_blocked` checks embedded v4; tested at lines 481–493, 854–872). | **Blocked locally** by the same `validate_public_url` + custom `redirect::Policy`. | None (handled client-side). |
| **A3** | Initial URL or `302` hop to `http://localhost:7620/`, `http://LOCALHOST./`, `http://admin.localhost/`, or `http://nas.local/` | **Blocked at connect time** by `SsrfGuardResolver` when OS resolves `localhost` → `127.0.0.1`/`::1` or `.local` → `169.254.x.x`/`fe80::`. | **Would leak to proxy unless `validate_public_url` is tightened!** With proposed syntactic local-name rejection (§6.2), **blocked locally** before proxy contact. | Tighten `validate_public_url` to reject `localhost`, `*.localhost`, and `*.local` (stripping trailing dots, ASCII case-insensitive). |
| **A4** | Public page `https://blog.example/post` returns `302 Location: http://rebind.attacker.example/secret` whose `A` record is `169.254.169.254` or `127.0.0.1` | **Blocked** (`SsrfGuardResolver` resolves hop once and refuses `169.254.169.254`/`127.0.0.1`; tested at lines 824–851, 889–961). | **NOT blocked by Indexa** unless `allowed_hosts` excludes `rebind.attacker.example`. Request goes to proxy; outcome depends on proxy egress ACLs. | Proxy must deny RFC 1918 / loopback / link-local / metadata destination IPs (and/or user sets `allowed_hosts`). |
| **A5** | Public page returns `302 Location: https://payroll.corp.internal/export` | **Blocked** when internal DNS resolves to RFC 1918 / ULA. | **NOT blocked by Indexa** unless `allowed_hosts` is configured. Corporate proxy with intranet route may fetch internal page into the pack. | Proxy must be internet-egress-only (no hairpin into intranet), or operator sets `allowed_hosts`. |
| **A6** | Proxy-bypass downgrade: `http://attacker.example/` (proxied via `HTTP_PROXY`) redirects `302` to `https://rebind.attacker.example/` when `HTTPS_PROXY` is unset or `NO_PROXY` matches | N/A (`.no_proxy()` disables all proxies; `SsrfGuardResolver` pins every hop). | **Prevented in proposed design** by configuring a single explicit `Proxy::all(proxy_url)` with `.no_proxy(None)` — **no hop can bypass the proxy** to an unguarded direct socket. | Do **not** implement proxy support by merely deleting `.no_proxy()` + `SsrfGuardResolver`. |
| **A7** | Non-HTTP redirect (`302 Location: file:///etc/passwd` or `ftp://internal/`) or redirect loop (>5 hops) | **Blocked** (`validate_public_url` scheme check + 5-hop cap, lines 358–364). | **Blocked locally** by the shared `redirect::Policy`. | None (handled client-side). |
| **A8** | Proxy URL contains credentials (`http://alice:s3cr3t@proxy.corp:3128`) and connection/auth fails | `web_fetch_failed` prints only variable name (`HTTPS_PROXY`), never value (tested at [apps/indexa/src/commands/sources.rs](../../apps/indexa/src/commands/sources.rs) line 303). | **Must redact userinfo** (`http://proxy.corp:3128`) in all error contexts, stderr warnings, `doctor` output, and web config APIs. | Helper `redact_url_userinfo(&Url) -> String` tested against credentialed URLs. |

---

## 6. Proposed default-off interface and warning design (if Option B is approved)

### 6.1 Configuration surface (`config.toml` only — default off, no ambient env auto-enable)

If the owner chooses to support proxied web fetches, the safest opt-in surface is an **explicit proxy URL** under `[sources]` in `config.toml` (`0600` permissions), plus an optional `allowed_hosts` defense-in-depth list:

```toml
[sources]
enabled       = false  # existing gate (also per-run via INDEXA_REMOTE_FETCH_ALLOW=1)
timeout_secs  = 30
max_retries   = 2

# OPT-IN ONLY (default: unset — direct connection with local SSRF DNS pinning).
# When set to an http:// or https:// proxy URL, `indexa pack add-url` routes generic
# web-page fetches through this proxy. Because the proxy resolves target hostnames
# itself, Indexa CANNOT verify that a target or redirect hostname resolves to a public
# IP — use ONLY with an egress proxy that blocks loopback, link-local (169.254.169.254),
# and private/intranet IP ranges. Never point this at a local dev proxy or SSH tunnel.
# proxy_url     = "http://proxy.corp.example:3128"

# Optional host allowlist for `pack add-url` web fetches (initial URL + every redirect
# hop). Recommended whenever `proxy_url` is set so an untrusted page cannot 3xx-redirect
# into arbitrary internal or external domains. Exact host or ".suffix" subdomain match.
# allowed_hosts = ["docs.rs", "doc.rust-lang.org", ".mozilla.org"]
```

#### Design rationale for explicit `sources.proxy_url` over ambient `HTTP(S)_PROXY`

1. **Immune to forgotten shell/MCP proxy variables:** Developers routinely run local debugging proxies (`HTTP_PROXY=http://127.0.0.1:8080`, SSH tunnels, Clash/VPN split proxies) in shell profiles. Requiring an explicit `sources.proxy_url` in `config.toml` — and **deliberately providing no `INDEXA_REMOTE_FETCH_PROXY` environment override** — ensures neither an inherited shell variable nor a subprocess environment passed to a CLI/agent invocation can silently disable connect-time DNS pinning.
2. **Eliminates `NO_PROXY` and single-scheme downgrade hazards (Attack A6):** A single `proxy_url` builds `reqwest::Proxy::all(&parsed)?.no_proxy(None)`, guaranteeing every `http://` and `https://` request and redirect hop uses that proxy. There is no partial `HTTP_PROXY`-without-`HTTPS_PROXY` or `NO_PROXY` path that falls back to an unpinned direct connection.
3. **Zero Cargo feature or lockfile churn:** Restricting `proxy_url` to `http://` and `https://` works with the existing `reqwest = { version = "0.13", default-features = false, features = ["json", "rustls"] }` dependency in [crates/http-util/Cargo.toml](../../crates/http-util/Cargo.toml) (line 15), keeping the `openssl`-free tree and `apps/indexa-desktop/Cargo.lock` untouched. (`socks5://` / `socks5h://` would require enabling `reqwest`'s `socks` feature and regenerating `apps/indexa-desktop/Cargo.lock`, and `socks5://` without `h` resolves DNS locally anyway.)
4. **Web API isolation:** [crates/web/src/handlers/config.rs](../../crates/web/src/handlers/config.rs) (`api_config_get`, lines 16–35) exposes only a narrow `ConfigResponse` DTO and gates provider-endpoint writes behind `INDEXA_WEB_ALLOW_KEY_EDIT=1` (`api_config_provider_set`, lines 42–48). `sources.proxy_url` must stay **excluded** from unauthenticated `GET /api/config` (so proxy credentials never leak to browser tabs) and **unwritable** from `POST /api/config/*` unless gated identically to `INDEXA_WEB_ALLOW_KEY_EDIT=1`.

### 6.2 Tightening `validate_public_url` for both direct and proxied callers

Before building any proxied client, `validate_public_url` ([crates/http-util/src/lib.rs](../../crates/http-util/src/lib.rs) lines 253–274) should reject reserved local domain names syntactically (after stripping trailing `.` and ASCII-lowercasing):

- `localhost` and `*.localhost` (RFC 6761 §6.3 — always loopback)
- `*.local` and `local` (RFC 6762 mDNS link-local)
- `metadata.google.internal` and `instance-data` (well-known cloud metadata aliases; defense-in-depth, not a substitute for IP vetting)

This is strictly a **narrowing** improvement for direct fetches (failing fast before `getaddrinfo`) and closes Attack A3 (`http://localhost:7620/`) for proxied fetches.

### 6.3 Proposed warning text across surfaces

1. **Stderr warning on every proxied `pack add-url` web fetch** (`apps/indexa/src/commands/sources.rs`, printed once before sending when `cfg.proxy_url.is_some()`):
   ```text
   warning: fetching via configured [sources] proxy_url (<scheme>://<host>:<port>); target DNS resolves at the proxy, so local private/loopback/metadata IP pinning is inactive. Ensure the proxy blocks non-public destination IPs.
   ```
   *(Userinfo `user:pass@` and query/path components are stripped before formatting `<scheme>://<host>:<port>`.)*
2. **Updated `web_fetch_failed` hint when `proxy_url` is unset and `HTTP(S)_PROXY`/`ALL_PROXY` is set** (`apps/indexa/src/commands/sources.rs` lines 181–185):
   ```text
   web fetch failed: could not connect directly (<VAR> is set, but web-page fetches make direct connections by default so the SSRF guard can resolve and check the target itself; behind a trusted outbound proxy that blocks private/loopback/metadata IPs, set `[sources] proxy_url` in config.toml)
   ```
3. **`docs/config.md` warning callout** (under `## Remote sources`):
   > **Security warning — `[sources] proxy_url` delegates SSRF IP checks to the proxy.** When `proxy_url` is unset (the default), Indexa ignores `HTTP_PROXY`/`HTTPS_PROXY`/`ALL_PROXY`, resolves target hostnames itself, and refuses any resolution or redirect hop to loopback (`127.0.0.0/8`, `::1`), link-local / cloud metadata (`169.254.169.254`), RFC 1918 private space, or other reserved ranges. When `proxy_url` is set, Indexa still blocks non-`http(s)` schemes, blocked IP literals, `localhost`/`.local` names, and disallowed redirect URLs (max 5 hops), **but the proxy resolves target hostnames**. An untrusted URL or `3xx` redirect to an internal corporate hostname (`*.internal`) or a public domain resolving to `127.0.0.1` / `169.254.169.254` will reach whatever destinations the proxy allows, and the response is cached into the Context Pack. Enable `proxy_url` **only** for an egress proxy that blocks non-public destination IPs, and set `allowed_hosts` whenever possible.

---

## 7. Later implementation and regression-test plan (post-decision)

If the owner approves Option B, implementation should ship in a single focused PR with test-first coverage:

### 7.1 Implementation steps

1. **`crates/http-util/src/lib.rs`:**
   - Extract the shared 5-hop `validate_public_url` redirect policy into a private `ssrf_redirect_policy(allowed_hosts: Option<&[String]>) -> reqwest::redirect::Policy` helper so direct and opt-in proxied clients cannot drift.
   - Tighten `validate_public_url` to reject `localhost`, `*.localhost`, `local`, `*.local`, and `metadata.google.internal` (case-insensitive, trailing-dot-normalized).
   - Add `validate_proxy_url(raw: &str) -> Result<(reqwest::Url, String), String>` accepting only `http` or `https` with a non-empty host, returning both the parsed `Url` and a credential-redacted display authority (`scheme://host[:port]`).
   - Add `pub fn ssrf_url_checked_proxy_client(timeout_secs: u64, proxy_url: &reqwest::Url, allowed_hosts: &[String]) -> Result<reqwest::Client, String>` building a `reqwest::Client` with:
     - `.timeout(Duration::from_secs(timeout_secs))` and `.connect_timeout(Duration::from_secs(10))`
     - `.redirect(ssrf_redirect_policy(Some(allowed_hosts)))`
     - `.no_proxy()` first (clearing `auto_sys_proxy` so ambient env vars and `NO_PROXY` are never consulted), followed by `.proxy(reqwest::Proxy::all(proxy_url.clone())?.no_proxy(None))` so 100% of `http`/`https` requests use the explicit proxy.
   - Leave `pub fn ssrf_guarded_client(timeout_secs: u64)` unchanged for the default path (or add an optional `allowed_hosts` variant).
2. **`crates/core/src/config.rs`:**
   - Add `pub proxy_url: Option<String>` (default `None`) and `pub allowed_hosts: Vec<String>` (default `Vec::new()`) to `SourcesConfig` (lines 100–118).
   - Register `"sources.proxy_url"` and `"sources.allowed_hosts"` in `ALL_CONFIG_FIELDS` (lines 1736–1738) so `all_config_fields_list_stays_in_sync_with_the_struct` and `docs/config.md` coverage tests stay green.
   - Ensure `Config`'s `Debug` / logging paths never print raw `proxy_url` credentials.
3. **`apps/indexa/src/commands/sources.rs` & `apps/indexa/src/commands/doctor.rs`:**
   - Update `fetch_web` to take `&SourcesConfig`: validate `allowed_hosts` + `validate_public_url_str` up front; when `cfg.proxy_url` is `None`, keep `ssrf_guarded_client(cfg.timeout_secs)` unchanged; when `Some(raw)`, validate the proxy URL, emit the redacted stderr warning, and run `send_with_retry` with `ssrf_url_checked_proxy_client`.
   - Redact any proxy URL credentials from error chains before surfacing `anyhow::Error`, and update `web_fetch_failed` when `proxy_url` is `None`.
   - Surface a `⚠️` line in `indexa doctor` ([apps/indexa/src/commands/doctor.rs](../../apps/indexa/src/commands/doctor.rs)) when `cfg.sources.enabled && cfg.sources.proxy_url.is_some()`.
4. **Docs:**
   - Document `sources.proxy_url` and `sources.allowed_hosts` with the security callout in [docs/config.md](../config.md#remote-sources) and add an `[Unreleased]` entry in [CHANGELOG.md](../../CHANGELOG.md).

### 7.2 Hermetic regression-test plan (no external network or live proxy)

All tests use in-process `127.0.0.1:0` `TcpListener` stub servers (following `redirect_once` in [crates/http-util/src/lib.rs](../../crates/http-util/src/lib.rs) lines 795–821) and must fail before the implementation (`fleet-testfirst-check.py`):

1. **`default_client_still_ignores_env_proxies`:** With proxy env closures / stub proxy listener and `proxy_url = None`, `ssrf_guarded_client` continues to ignore proxies and pin DNS via `SsrfGuardResolver`.
2. **`validate_public_url_rejects_localhost_and_local_domains`:** `http://localhost/`, `http://LOCALHOST:7620/`, `http://localhost./`, `http://sub.localhost/`, `http://printer.local/`, and `http://metadata.google.internal/` all fail `validate_public_url_str` without DNS.
3. **`proxied_client_routes_http_and_ignores_no_proxy_env`:** Stand up a local stub HTTP forward proxy on `127.0.0.1:<proxy_port>` returning a canned HTML page for `GET http://docs.example.com/guide HTTP/1.1`; assert the request arrives at the stub proxy even when `NO_PROXY=*` or `NO_PROXY=docs.example.com` is set in the environment, and never attempts a direct lookup/connect to `docs.example.com`.
4. **`proxied_client_refuses_initial_and_redirect_hops_to_blocked_literals_and_localhost`:** Stub proxy answers `GET http://docs.example.com/start HTTP/1.1` with `302 Location` pointing in turn to `http://169.254.169.254/latest/meta-data/`, `http://127.0.0.1:<port>/`, `http://10.0.0.5/`, `http://0x7f.1/`, `http://[::ffff:10.0.0.1]/`, `http://localhost:7620/`, and `file:///etc/passwd`. Assert `is_ssrf_refusal(&err)` is `true`, `send_with_retry` makes exactly 1 request to the stub proxy (never forwarding the blocked hop to the proxy and never retrying), and hop #6 in a public redirect chain fails with `"too many redirects (max 5)"`.
5. **`proxied_client_enforces_allowed_hosts_across_redirects`:** With `allowed_hosts = ["docs.example.com"]`, `GET http://docs.example.com/start` → `302 Location: https://intranet.corp.example/secret` is refused client-side as `SsrfBlocked` before the second request ever reaches the stub proxy.
6. **`proxy_url_validation_and_credential_redaction`:** Reject `socks5://...`, `ftp://...`, and hostless proxy URLs; for `http://svc_user:TopSecret123@proxy.corp.example:3128/path?tok=xyz`, assert the redacted display string, stderr warning, and connection-refused error output contain `http://proxy.corp.example:3128` and never contain `svc_user`, `TopSecret123`, or `tok=xyz`.
7. **`web_config_endpoints_do_not_expose_or_ungated_mutate_proxy_url`:** In `crates/web`, assert `GET /api/config` omits `proxy_url` even when configured on disk.

---

## 8. Open owner decisions

No code changes should proceed until the owner selects among the following product and security choices:

1. **Ship opt-in proxy support or keep direct-only?**
   - **Keep Option A + Option C1 docs:** Zero weakening of Indexa's in-process SSRF boundary; document `curl` + `indexa pack add` in `docs/config.md` for users behind mandatory proxies.
   - **Approve Option B:** Add default-off `[sources] proxy_url` with the warnings and guards in §6–§7, accepting that when an operator opts in, hostname-to-private-IP blocking becomes the proxy's responsibility.
2. **Require `allowed_hosts` whenever `proxy_url` is set?**
   - **Strict (recommended if Option B ships):** Refuse `[sources] proxy_url` unless `[sources] allowed_hosts` is also non-empty, bounding `3xx` open-redirect exposure on corporate intranets to explicitly named domains.
   - **Permissive:** Keep `allowed_hosts` optional and rely on the runtime/doc warnings plus proxy-side ACLs.
3. **Configuration source:**
   - **Explicit `config.toml` `proxy_url` only (recommended):** Immune to ambient `HTTP_PROXY`/`HTTPS_PROXY`/`ALL_PROXY` and `NO_PROXY` footguns.
   - **Boolean `allow_env_proxy = false`:** Reuses `HTTP(S)_PROXY` env vars, at higher risk of accidental local-proxy bypass and `NO_PROXY` / scheme-split interactions.
4. **Proxy schemes:**
   - **`http://` and `https://` only (recommended):** Zero Cargo feature or desktop lockfile changes.
   - **Also support `socks5h://`:** Requires enabling `reqwest`'s `socks` feature and updating both workspace and `apps/indexa-desktop` lockfiles (must still reject `socks4://`/`socks5://` if local-vs-proxy DNS semantics are ambiguous, or route `socks5://` through `SsrfGuardResolver`).
