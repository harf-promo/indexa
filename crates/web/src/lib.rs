//! Local web server — axum-based API + embedded HTML/JS UI.
//!
//! Serves at `http://localhost:<port>` with:
//! - `GET /`             — the single-page UI
//! - `GET /api/stats`    — { entries, chunks }
//! - `GET /api/map`      — [{ category, entry_count, total_size }]
//! - `POST /api/ask`     — { question } → { answer, sources }
//! - `POST /api/ask/stream` — { question } → SSE: `sources` event, then `fragment` events, then `done`
//! - `POST /api/jobs/index?path=` — start scan→deep→summarize job, returns { job_id }
//! - `GET /api/jobs`     — list active jobs
//! - `GET /api/jobs/{id}/events` — SSE progress stream

mod dto;
mod guard;
pub(crate) mod handlers;
mod jobs;
mod jobs_exec;
mod update_control;
mod update_progress;

pub use update_control::{
    begin_update_prompt, wait_for_command as wait_for_update_command, UpdateCommand,
};
pub use update_progress::{report_update_progress, UpdateProgress};

use anyhow::Result;
use axum::{
    http::header,
    routing::{delete, get, post},
    Router,
};
use indexa_core::{
    config::Config,
    resource::{detect_machine, MachineSpec, TelemetrySampler},
    store::{AnnIndex, Store},
};
use indexa_embed::Embedder;
use indexa_llm::Generator;
use jobs::{JobStatus, Jobs};
use std::sync::Arc;
use tokio::sync::Mutex;
use tracing::info;

use handlers::*;

/// Convert `[[parsers.preprocessor]]` config entries into parsers-crate-local specs (4.4).
/// `indexa-parsers` has no dependency on `indexa-core`, so this conversion lives at each
/// registry-construction call site — the same pattern `[chunking]` -> `ChunkParams` already
/// uses (mirrored in `apps/indexa`'s own `helpers::preprocessor_specs`).
pub(crate) fn preprocessor_specs(
    cfg: &Config,
) -> Vec<indexa_parsers::preprocess::PreprocessorSpec> {
    cfg.parsers
        .preprocessor
        .iter()
        .map(|p| indexa_parsers::preprocess::PreprocessorSpec {
            glob: p.glob.clone(),
            command: p.command.clone(),
            timeout: std::time::Duration::from_secs(p.timeout_s),
            max_output_bytes: p.max_output_mb.saturating_mul(1024 * 1024),
        })
        .collect()
}

// ── Shared state ──────────────────────────────────────────────────────────────

#[derive(Clone)]
pub struct AppState {
    pub(crate) store: Arc<Mutex<Store>>,
    pub(crate) embedder: Arc<dyn Embedder + Send + Sync + 'static>,
    pub(crate) llm: Arc<dyn Generator + Send + Sync + 'static>,
    pub(crate) config: Arc<Config>,
    pub(crate) jobs: Jobs,
    pub(crate) db_path: Arc<std::path::PathBuf>,
    /// The config.toml path every config-write handler reads and saves through — mirrors
    /// `db_path`'s pattern of routing handlers through `AppState` instead of a global
    /// resolver. In production this is `indexa_core::config::default_config_path()`, or the CLI's
    /// `--config` path (set in `serve_with_config_path()`, below); the test constructor points it at a unique scratch path per
    /// `AppState` so `cargo test` can never read, chmod, or overwrite the developer's real
    /// `~/Library/Application Support/dev.indexa.Indexa/config.toml` (or platform
    /// equivalent). Before this field existed, every config-write handler called
    /// `indexa_core::config::default_config_path()` directly with no override seam — see the
    /// git history on this file for the incident that motivated it.
    pub(crate) config_path: Arc<std::path::PathBuf>,
    pub(crate) log_dir: Arc<std::path::PathBuf>,
    /// Limits concurrent filesystem walks to prevent rayon global-pool starvation.
    pub(crate) walk_semaphore: Arc<tokio::sync::Semaphore>,
    /// Detected machine spec (RAM, cores, Apple Silicon flag) — used by the watchdog.
    pub(crate) machine_spec: Arc<MachineSpec>,
    /// Latest machine telemetry (CPU/RAM/swap/pressure), refreshed ~1.5 s by a
    /// background sampler. Read by the `/api/telemetry` endpoints.
    pub(crate) telemetry: tokio::sync::watch::Receiver<dto::TelemetrySample>,
    /// Cached in-memory ANN index for dense retrieval (opt-in, `[retrieval] ann`), lazily
    /// built on first Ask and rebuilt when the chunk watermark changes. See `ensure_ann`.
    pub(crate) ann: Arc<tokio::sync::RwLock<AnnCache>>,
    /// Serializes ANN index builds so N concurrent cold/stale Asks don't each allocate a
    /// full index (each build transiently holds all embeddings — N× would risk OOM).
    pub(crate) ann_build_lock: Arc<tokio::sync::Mutex<()>>,
    /// Active filesystem watch sessions keyed by root path. Each task re-embeds changed
    /// files and marks stale summaries for re-generation, exactly as `indexa watch` does.
    pub(crate) watch_sessions:
        Arc<tokio::sync::Mutex<std::collections::HashMap<String, WatchTaskInfo>>>,
}

/// Info about a running watch task so it can be listed and aborted via the web API.
pub(crate) struct WatchTaskInfo {
    /// Unique session generation; stale watchdog cleanup must not remove a replacement session.
    pub(crate) session_id: uuid::Uuid,
    /// Abort signal for the outer async wrapper. Load-bearing only to make the wrapper's
    /// `.await` return promptly (so the watchdog cleanup fires) — it CANNOT cancel the inner
    /// `spawn_blocking` watch loop, which is why `stop` below exists.
    pub(crate) abort: tokio::task::AbortHandle,
    /// Cooperative stop flag for the inner blocking watch loop. Setting it ends the loop,
    /// which drops the debouncer and frees the per-event `Store` connections. This — not
    /// `abort` — is what actually stops watching. See `handlers::watch::api_watch_stop`.
    pub(crate) stop: Arc<std::sync::atomic::AtomicBool>,
    /// Total file-change events processed since the session started.
    pub(crate) events_count: Arc<std::sync::atomic::AtomicU64>,
    /// Unix timestamp when watching started.
    pub(crate) started_at: u64,
}

/// The web server's cached ANN index plus the `(chunk_count, last_indexed_at)` watermark it
/// was built at — a mismatch means `deep` changed the table and the index must be rebuilt.
#[derive(Default)]
pub(crate) struct AnnCache {
    pub(crate) index: Option<Arc<AnnIndex>>,
    pub(crate) watermark: (i64, i64),
}

// ── Embedded UI (split into asset files, included at compile time) ──────────

pub(crate) const UI_HTML: &str = include_str!("../assets/ui/index.html");

/// The Indexa mark (green Harf apostrophe on an ink ground) served as the browser favicon.
pub(crate) const FAVICON_SVG: &str = include_str!("../assets/ui/favicon.svg");

/// Self-hosted webfonts (OFL Geist + Geist Mono, latin-subset variable WOFF2), embedded and served
/// from `/assets/fonts/*` so the UI never fetches from `fonts.googleapis.com` — a "nothing leaves
/// your machine" product must not leak the user's IP/timing to Google, and it must work offline.
pub(crate) const GEIST_WOFF2: &[u8] = include_bytes!("../assets/ui/fonts/Geist-latin.woff2");
pub(crate) const GEIST_MONO_WOFF2: &[u8] =
    include_bytes!("../assets/ui/fonts/GeistMono-latin.woff2");

// app.css and app.js are split into ordered source fragments for maintainability
// and reassembled here at compile time. The concat! order below is the canonical
// on-disk order (zero-padded prefixes); the served bytes are byte-identical to the
// pre-split single files. Do not reorder without re-verifying byte-for-byte.
pub(crate) const UI_CSS: &str = concat!(
    include_str!("../assets/ui/css/01-tokens.css"),
    include_str!("../assets/ui/css/02-base.css"),
    include_str!("../assets/ui/css/03-topbar.css"),
    include_str!("../assets/ui/css/04-layout.css"),
    include_str!("../assets/ui/css/05-views.css"),
    include_str!("../assets/ui/css/06-overlays.css"),
    include_str!("../assets/ui/css/07-jobs.css"),
    include_str!("../assets/ui/css/08-engine.css"),
    include_str!("../assets/ui/css/09-model-fit-popover.css"),
    include_str!("../assets/ui/css/10-treemap.css"),
    include_str!("../assets/ui/css/11-graph.css"),
    include_str!("../assets/ui/css/12-review.css"),
    include_str!("../assets/ui/css/13-responsive.css"),
    include_str!("../assets/ui/css/14-update-overlay.css"),
    include_str!("../assets/ui/css/15-file-preview.css"),
    include_str!("../assets/ui/css/16-update-changelog.css"),
    include_str!("../assets/ui/css/17-legible.css"),
    include_str!("../assets/ui/css/18-graph-explore.css"),
    include_str!("../assets/ui/css/20-graph-layers.css"),
    include_str!("../assets/ui/css/21-graph-communities.css"),
    include_str!("../assets/ui/css/19-conversation.css"),
    include_str!("../assets/ui/css/22-graph-modules.css"),
    include_str!("../assets/ui/css/23-graph-layers-cluster.css"),
);
pub(crate) const UI_JS: &str = concat!(
    include_str!("../assets/ui/js/00-auth-bootstrap.js"),
    include_str!("../assets/ui/js/01-state-theme-tabs.js"),
    include_str!("../assets/ui/js/02-stats-tree.js"),
    include_str!("../assets/ui/js/03-jobs-search.js"),
    include_str!("../assets/ui/js/04-jobs-views.js"),
    include_str!("../assets/ui/js/05-summary.js"),
    include_str!("../assets/ui/js/06-chat-settings.js"),
    include_str!("../assets/ui/js/07-map.js"),
    include_str!("../assets/ui/js/08-util-palette-init.js"),
    include_str!("../assets/ui/js/09-engine.js"),
    include_str!("../assets/ui/js/10-model-fit-popover.js"),
    include_str!("../assets/ui/js/11-onboarding.js"),
    include_str!("../assets/ui/js/12-treemap.js"),
    include_str!("../assets/ui/js/13-classify.js"),
    include_str!("../assets/ui/js/14-watch.js"),
    include_str!("../assets/ui/js/15-update.js"),
    include_str!("../assets/ui/js/16-context-packs.js"),
    include_str!("../assets/ui/js/17-weights.js"),
    include_str!("../assets/ui/js/18-insights.js"),
    include_str!("../assets/ui/js/19-graph.js"),
    include_str!("../assets/ui/js/20-review.js"),
    include_str!("../assets/ui/js/21-impact.js"),
    include_str!("../assets/ui/js/22-responsive.js"),
    include_str!("../assets/ui/js/23-sidebar-resize.js"),
    include_str!("../assets/ui/js/24-file-preview.js"),
    include_str!("../assets/ui/js/25-graph-explore.js"),
    include_str!("../assets/ui/js/26-url-state.js"),
    include_str!("../assets/ui/js/27-health.js"),
    include_str!("../assets/ui/js/28-graph-layers.js"),
    include_str!("../assets/ui/js/29-graph-communities.js"),
    include_str!("../assets/ui/js/30-graph-modules.js"),
    include_str!("../assets/ui/js/31-graph-layers-cluster.js"),
    include_str!("../assets/ui/js/32-pack-inclusion-mode.js"),
);

// ── Public API ────────────────────────────────────────────────────────────────

/// Start the web UI server on `host:port`. Runs until Ctrl-C or the process exits.
///
/// `host` defaults to `"127.0.0.1"` (localhost-only). Pass `"0.0.0.0"` for LAN access.
/// **Warning:** binding to `0.0.0.0` exposes the web UI on IPv4 interfaces; `::` binds
/// IPv6 only (`IPV6_V6ONLY`) and does not also accept IPv4 connections.
pub async fn serve(
    port: u16,
    host: &str,
    store: Store,
    embedder: Arc<dyn Embedder + Send + Sync + 'static>,
    llm: Arc<dyn Generator + Send + Sync + 'static>,
    config: Config,
) -> Result<()> {
    serve_with_config_path(
        port,
        host,
        store,
        embedder,
        llm,
        config,
        indexa_core::config::default_config_path(),
    )
    .await
}

/// [`serve`], but the config-write handlers save to `config_path` instead of the default
/// location. `indexa --config /path/custom.toml serve` must pass its resolved path here, or the
/// UI reads one file and silently writes another.
pub async fn serve_with_config_path(
    port: u16,
    host: &str,
    mut store: Store,
    embedder: Arc<dyn Embedder + Send + Sync + 'static>,
    llm: Arc<dyn Generator + Send + Sync + 'static>,
    config: Config,
    config_path: std::path::PathBuf,
) -> Result<()> {
    let db_path = Arc::new(store.db_path().to_path_buf());
    let config_path = Arc::new(config_path);
    let log_dir = Arc::new(
        indexa_core::config::default_data_dir()
            .map(|d| d.join("logs"))
            .unwrap_or_else(|| std::env::temp_dir().join("indexa-logs")),
    );

    // Startup sweep: reset any queue items left `in_flight` by a previous run that crashed
    // or was killed mid-summarize. Safe to do here — no summarize job can be running yet.
    match store.requeue_stale_in_flight(3) {
        Ok((requeued, failed)) if requeued > 0 || failed > 0 => {
            tracing::info!("startup: requeued {requeued} stale in-flight summary items, failed {failed} over the attempt cap");
        }
        Ok(_) => {}
        Err(e) => tracing::warn!("startup: failed to sweep stale in-flight queue items: {e}"),
    }

    let config = Arc::new(config);
    let machine_spec = Arc::new(detect_machine());
    let jobs: Jobs = Arc::new(tokio::sync::RwLock::new(std::collections::HashMap::new()));

    // Always-on machine telemetry: sample CPU + memory every ~1.5 s (even when
    // idle) and publish to a watch channel the /api/telemetry endpoints read.
    // Runs on its OWN low-frequency task — never in the per-file job hot loop —
    // so the gauges are never blank and the extra refresh_cpu() cost stays cheap.
    let (telemetry_tx, telemetry_rx) = tokio::sync::watch::channel(dto::TelemetrySample::default());
    {
        let spec = machine_spec.clone();
        let cfg = config.clone();
        let jobs = jobs.clone();
        tokio::spawn(async move {
            let mut sampler = TelemetrySampler::new();
            let mut ticker = tokio::time::interval(std::time::Duration::from_millis(1500));
            loop {
                ticker.tick().await;
                let (cpu, mem) = sampler.sample();
                let headroom = cfg.resource.effective_headroom_bytes();
                let active_job = {
                    let map = jobs.read().await;
                    map.values()
                        .find(|h| h.status() == JobStatus::Running)
                        .map(|h| dto::ActiveJobDto {
                            job_id: h.id,
                            kind: h.kind.clone(),
                            path: h.path.clone(),
                        })
                };
                let ts = std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .map(|d| d.as_secs())
                    .unwrap_or(0);
                let sample =
                    dto::TelemetrySample::build(&spec, &mem, cpu, headroom, active_job, ts);
                // Ignored: `send` only fails once every receiver has dropped (shutdown).
                let _ = telemetry_tx.send(sample);
            }
        });
    }

    let state = AppState {
        store: Arc::new(Mutex::new(store)),
        embedder,
        llm,
        config,
        jobs,
        db_path,
        config_path,
        log_dir,
        walk_semaphore: Arc::new(tokio::sync::Semaphore::new(2)),
        machine_spec,
        telemetry: telemetry_rx,
        ann: Arc::new(tokio::sync::RwLock::new(AnnCache::default())),
        ann_build_lock: Arc::new(tokio::sync::Mutex::new(())),
        watch_sessions: Arc::new(tokio::sync::Mutex::new(std::collections::HashMap::new())),
    };

    // Request guard: on a loopback bind, validate Host/Origin (defeats DNS-rebinding + CSRF); on a
    // LAN bind, require a shared bearer token on `/api/*` (the private data). `0.0.0.0` and any
    // non-loopback IP ⇒ LAN. Loopback (the default) is behaviourally unchanged for legit clients.
    let loopback = host == "localhost"
        || host
            .parse::<std::net::IpAddr>()
            .map(|ip| ip.is_loopback())
            .unwrap_or(false);
    let lan_token = if loopback {
        None
    } else {
        Some(
            std::env::var("INDEXA_WEB_TOKEN")
                .ok()
                .filter(|s| !s.is_empty())
                .unwrap_or_else(guard::generate_token),
        )
    };
    let authority_host = if host.contains(':') && !host.starts_with('[') {
        format!("[{host}]")
    } else {
        host.to_owned()
    };
    let bound_origin = format!("http://{authority_host}:{port}");
    let guard_cfg = match &lan_token {
        Some(t) => guard::GuardConfig::lan_origin(t.clone(), port, bound_origin),
        None => guard::GuardConfig::loopback_origin(bound_origin),
    };
    let app = build_router_with_guard(state, port, guard_cfg);

    let addr = bind_address(host, port);
    let listener = bind_listener(host, port).await?;
    info!("Indexa web UI listening on http://{addr}");

    if loopback {
        println!("Open http://localhost:{port} in your browser. Press Ctrl-C to stop.");
    } else {
        // LAN mode: print all non-loopback IPv4/IPv6 addresses so the user knows what to connect to.
        println!("Open http://localhost:{port} in your browser. Press Ctrl-C to stop.");
        println!("⚠  LAN mode active — also accessible at:");
        if let Ok(ifaces) = if_addrs::get_if_addrs() {
            // crate: if-addrs
            for iface in ifaces {
                let ip = iface.ip();
                if !ip.is_loopback() {
                    println!("   http://{}", std::net::SocketAddr::new(ip, port));
                }
            }
        }
        if let Some(t) = &lan_token {
            // The private `/api/*` routes require this token over LAN. The web UI picks it up from
            // the `?token=` query on first load; append it when sharing the URL.
            println!("   Access token (required for LAN API access):");
            println!("      open  http://<ipv4-address>:{port}/?token={t}");
            println!("      open  http://[<ipv6-address>]:{port}/?token={t}");
            println!("      or set header  Authorization: Bearer {t}");
        }
        println!("   Ensure your network is trusted before sharing this URL.");
    }

    axum::serve(listener, app).await?;
    Ok(())
}

// ── Security response headers ───────────────────────────────────────────────

/// Defense-in-depth `Content-Security-Policy` for the embedded web UI, added by
/// [`add_security_headers`] to every response.
///
/// The stored-XSS fix in this same change is source-level: the three real sinks
/// (`13-classify.js`, `16-context-packs.js`, `17-weights.js` — see
/// `fixed_xss_sink_fragments_build_no_onclick_attributes` below) no longer build
/// `onclick="..."` HTML from untrusted filenames/pack names/weight targets at all, closure
/// capture replaced string interpolation, so there's nothing left for a stricter
/// `script-src` to catch there. This header is the second line of defense for if a similar
/// bug is ever reintroduced elsewhere.
///
/// `script-src`/`style-src` still need `'unsafe-inline'`: dozens of *other*, unrelated UI
/// fragments — and `index.html` itself (83+ occurrences) — use literal (non-interpolated)
/// `onclick="..."` and `style="..."` attributes as an ordinary UI mechanism, not as an XSS
/// sink. Dropping `'unsafe-inline'` would break navigation, every drawer, the command
/// palette, and most buttons in the app; eliminating inline handlers repo-wide so
/// `script-src` can go strict is real work, out of scope for this fix, and tracked as a
/// follow-up in CHANGELOG.md. Even with `'unsafe-inline'` present, this policy still buys:
/// no script/style/object/frame ever loaded from a third-party origin, no embedding of this
/// page in someone else's frame, and no exfiltration of index contents to an
/// attacker-controlled host over `connect-src`/`img-src` if a stored-XSS bug recurs.
const CONTENT_SECURITY_POLICY_VALUE: &str = concat!(
    "default-src 'self'; ",
    "script-src 'self' 'unsafe-inline'; ",
    "style-src 'self' 'unsafe-inline'; ",
    "img-src 'self' data:; ",
    "font-src 'self'; ",
    "connect-src 'self'; ",
    "object-src 'none'; ",
    "base-uri 'self'; ",
    "frame-ancestors 'none'; ",
    "form-action 'self'",
);

/// Middleware layer: stamps every response with a `Content-Security-Policy` plus two cheap,
/// zero-behavior-risk hardening headers. Applied inside [`build_router`] (not only in
/// [`serve`]) so the test router built by `build_router` in `#[cfg(test)]` carries it too.
async fn add_security_headers(
    req: axum::extract::Request,
    next: axum::middleware::Next,
) -> axum::response::Response {
    let mut resp = next.run(req).await;
    let headers = resp.headers_mut();
    headers.insert(
        header::CONTENT_SECURITY_POLICY,
        axum::http::HeaderValue::from_static(CONTENT_SECURITY_POLICY_VALUE),
    );
    // Blocks MIME-sniffing a response into executable content.
    headers.insert(
        header::X_CONTENT_TYPE_OPTIONS,
        axum::http::HeaderValue::from_static("nosniff"),
    );
    // Belt-and-suspenders alongside `frame-ancestors 'none'` above, for browsers that only
    // honor the legacy header. The app is never framed anywhere (`grep -r iframe` is empty).
    headers.insert(
        header::X_FRAME_OPTIONS,
        axum::http::HeaderValue::from_static("DENY"),
    );
    headers.insert(
        header::REFERRER_POLICY,
        axum::http::HeaderValue::from_static("no-referrer"),
    );
    resp
}

/// Build the full axum router (all routes + layers) for the given app state.
///
/// `port` is used only to lock the CORS allow-origin to `http://localhost:<port>`.
/// Extracted from [`serve`] so integration tests can drive handlers through the real
/// router (routing + extractors + layers) via `tower::ServiceExt::oneshot`.
#[cfg(test)]
pub(crate) fn build_router(state: AppState, port: u16) -> Router {
    build_router_with_guard(
        state,
        port,
        guard::GuardConfig::loopback_origin(format!("http://localhost:{port}")),
    )
}

fn build_router_with_guard(state: AppState, port: u16, guard_cfg: guard::GuardConfig) -> Router {
    // Restrict CORS to localhost only — prevents drive-by sites from reading the
    // user's private index via cross-origin requests to the local server.
    let origin = format!("http://localhost:{port}")
        .parse::<axum::http::HeaderValue>()
        .expect("valid localhost origin header");

    Router::new()
        .route("/", get(serve_ui))
        .route("/assets/app.css", get(serve_ui_css))
        .route("/assets/app.js", get(serve_ui_js))
        .route("/assets/fonts/geist.woff2", get(serve_font_geist))
        .route("/assets/fonts/geist-mono.woff2", get(serve_font_geist_mono))
        .route("/favicon.svg", get(serve_favicon))
        .route("/api/stats", get(api_stats))
        .route("/api/impact", get(api_impact))
        .route("/api/session-impact/{session_id}", get(api_session_impact))
        .route("/api/classifications", get(api_classifications_list))
        .route(
            "/api/classifications/confirm",
            post(api_classifications_confirm),
        )
        .route(
            "/api/classifications/ignore",
            post(api_classifications_ignore),
        )
        .route(
            "/api/classifications/reset",
            post(api_classifications_reset),
        )
        .route("/api/export", get(api_export))
        .route("/api/map", get(api_map))
        .route("/api/map/treemap", get(api_map_treemap))
        .route("/api/graph", get(api_graph))
        .route("/api/graph/modules", get(api_graph_modules))
        .route("/api/roots", get(api_roots))
        .route("/api/projects", get(api_projects))
        .route("/api/search", get(api_search))
        .route("/api/fs/ls", get(api_fs_ls))
        .route("/api/file", get(api_file_preview))
        .route("/api/inspect", get(api_inspect))
        .route("/api/health", get(api_health))
        .route("/api/ask", post(api_ask))
        .route("/api/ask/stream", post(api_ask_stream))
        .route("/api/ask/explain", post(api_ask_explain))
        .route("/api/tree", get(api_tree))
        .route("/api/summary", get(api_summary))
        .route("/api/summarize", post(api_summarize_enqueue))
        .route("/api/queue", get(api_queue_stats))
        .route("/api/queue/failed", get(api_queue_failed))
        .route("/api/queue/retry", post(api_queue_retry))
        .route("/api/config", get(api_config_get))
        .route("/api/config/passes", post(api_config_passes))
        .route("/api/config/provider", post(api_config_provider_set))
        .route(
            "/api/config/resource",
            get(api_config_resource_get).post(api_config_resource_set),
        )
        .route(
            "/api/config/features",
            get(api_config_features_get).post(api_config_features_set),
        )
        .route("/api/telemetry", get(api_telemetry))
        .route("/api/telemetry/stream", get(api_telemetry_stream))
        .route("/api/engine/release", post(api_engine_release))
        .route("/api/engine/processes", get(api_engine_processes))
        .route("/api/models", get(api_models))
        .route("/api/models/installed", get(api_models_installed))
        .route("/api/models/pull", post(api_models_pull))
        .route(
            "/api/models/catalog/refresh",
            post(api_models_catalog_refresh),
        )
        .route("/api/keys", get(api_keys_get).post(api_keys_set))
        .route("/api/providers/status", get(api_providers_status))
        .route("/api/jobs", get(api_jobs_list))
        .route("/api/jobs/scan", post(api_job_scan))
        .route("/api/jobs/deep", post(api_job_deep))
        .route("/api/jobs/summarize", post(api_job_summarize))
        .route("/api/jobs/index", post(api_job_index))
        .route("/api/jobs/estimate", get(api_job_estimate))
        .route("/api/jobs/{id}/events", get(api_jobs_events))
        .route("/api/jobs/{id}", get(api_job_get).delete(api_job_delete))
        .route("/api/entry", delete(api_delete_entry))
        .route("/api/version", get(api_version))
        .route("/api/update/check", get(api_update_check))
        .route("/api/update/apply", post(api_update_apply))
        .route("/api/update/control", post(api_update_control))
        .route(
            "/api/update/progress/stream",
            get(api_update_progress_stream),
        )
        .route("/api/logs/tail", get(api_logs_tail))
        .route("/api/watch/status", get(api_watch_status))
        .route("/api/watch/start", post(api_watch_start))
        .route("/api/watch/stop", post(api_watch_stop))
        .route("/api/packs", get(api_packs_list).post(api_packs_create))
        .route("/api/packs/suggest", post(api_packs_suggest))
        .route("/api/packs/{name}", delete(api_packs_delete))
        .route(
            "/api/packs/{name}/paths",
            get(api_packs_paths_get)
                .post(api_packs_paths_add)
                .delete(api_packs_paths_remove),
        )
        .route("/api/packs/{name}/items", get(api_packs_items_get))
        .route(
            "/api/packs/{name}/items/mode",
            post(api_packs_items_set_mode),
        )
        .route("/api/packs/{name}/export", get(api_packs_export))
        .route("/api/packs/{name}/refresh", post(api_packs_refresh))
        .route("/api/packs/{name}/note", post(api_packs_note))
        .route("/api/packs/{name}/search", get(api_packs_search))
        .route(
            "/api/weights",
            get(api_weights_list)
                .post(api_weights_set)
                .delete(api_weights_delete),
        )
        .route("/api/weights/suggest", get(api_weights_suggest))
        .route("/api/review", get(api_review_list))
        .route("/api/review/answer", post(api_review_answer))
        .route("/api/review/answer-batch", post(api_review_answer_batch))
        .route("/api/review/dismiss", post(api_review_dismiss))
        .route("/api/review/history", get(api_review_history))
        .route("/api/review/revert", post(api_review_revert))
        .route("/api/review/count", get(api_review_count))
        .route(
            "/api/review/dismiss-evidence",
            post(api_review_dismiss_evidence),
        )
        .route("/api/saved", get(api_saved_list).post(api_saved_set))
        .route("/api/saved/{name}", delete(api_saved_delete))
        .route("/api/insights/duplicates", get(api_insights_duplicates))
        .route("/api/insights/stale", get(api_insights_stale))
        .route("/api/insights/diff", get(api_insights_diff))
        .route("/api/insights/largest", get(api_insights_largest))
        .route("/api/insights/languages", get(api_insights_languages))
        .with_state(state)
        // Pin the request-body cap explicitly. axum's built-in default is also 2 MB, but
        // stating it documents the limit and survives a future default change. Every
        // legitimate POST body here (ask question, config, pack path lists, weights) is far
        // under 2 MB, so this rejects oversized bodies before they're buffered into memory.
        .layer(axum::extract::DefaultBodyLimit::max(2 * 1024 * 1024))
        .layer(
            tower_http::cors::CorsLayer::new()
                .allow_origin(origin)
                .allow_methods([
                    axum::http::Method::GET,
                    axum::http::Method::POST,
                    axum::http::Method::DELETE,
                ])
                .allow_headers([header::CONTENT_TYPE]),
        )
        .layer(axum::middleware::from_fn_with_state(
            guard_cfg,
            guard::request_guard,
        ))
        // Axum applies the last layer outermost: security headers must wrap the request guard
        // so its early denial responses receive the same headers as routed responses.
        .layer(axum::middleware::from_fn(add_security_headers))
}

fn bind_address(host: &str, port: u16) -> String {
    let unbracketed = host
        .strip_prefix('[')
        .and_then(|h| h.strip_suffix(']'))
        .unwrap_or(host);
    match unbracketed.parse::<std::net::IpAddr>() {
        Ok(ip) => std::net::SocketAddr::new(ip, port).to_string(),
        Err(_) => format!("{host}:{port}"),
    }
}

/// Bind the IPv6 wildcard as IPv6-only. Tokio's convenience bind leaves the platform's
/// dual-stack default in effect, which can make `--host ::` accept IPv4 too.
async fn bind_listener(host: &str, port: u16) -> std::io::Result<tokio::net::TcpListener> {
    let unbracketed = host
        .strip_prefix('[')
        .and_then(|h| h.strip_suffix(']'))
        .unwrap_or(host);
    if unbracketed == "::" {
        use socket2::{Domain, Protocol, Socket, Type};
        let socket = Socket::new(Domain::IPV6, Type::STREAM, Some(Protocol::TCP))?;
        socket.set_only_v6(true)?;
        socket.set_reuse_address(true)?;
        socket.bind(
            &std::net::SocketAddr::new(std::net::IpAddr::V6(std::net::Ipv6Addr::UNSPECIFIED), port)
                .into(),
        )?;
        socket.listen(1024)?;
        socket.set_nonblocking(true)?;
        return tokio::net::TcpListener::from_std(socket.into());
    }
    tokio::net::TcpListener::bind(bind_address(host, port)).await
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::body::Body;
    use axum::http::{Request, StatusCode};
    use indexa_core::store::ChunkRecord;
    use indexa_core::walker::{Entry, EntryKind};
    use std::path::PathBuf;
    use tower::ServiceExt; // brings `Router::oneshot`

    #[test]
    fn ui_assets_non_empty() {
        assert!(!UI_HTML.is_empty());
        assert!(UI_HTML.contains("Indexa"));
        assert!(!UI_CSS.is_empty());
        assert!(!UI_JS.is_empty());
        assert!(UI_JS.contains("/api/ask"));
    }

    /// Every `NN-name.js` fragment shares one global scope once concatenated (no modules,
    /// no build step) — a `function NAME(...)` declared in two fragments silently shadows
    /// the earlier one (JS: last top-level declaration at a scope wins), invisible to
    /// fmt/clippy/test and to any linter, since each fragment parses fine on its own. This
    /// is exactly how `toggleSound`/`reindexAll` went dead in two fragments for a real
    /// release before being caught by hand. `UI_JS` is `concat!` of the fragments with no
    /// separator inserted — each source file ends in its own trailing newline, so scanning
    /// for start-of-line `function NAME(` in the joined string is equivalent to scanning
    /// every fragment individually.
    #[test]
    fn no_top_level_function_is_declared_in_two_js_fragments() {
        let mut counts: std::collections::HashMap<&str, u32> = std::collections::HashMap::new();
        for line in UI_JS.split('\n') {
            let Some(rest) = line.strip_prefix("function ") else {
                continue;
            };
            let name_end = rest
                .find(|c: char| !(c.is_alphanumeric() || c == '_' || c == '$'))
                .unwrap_or(rest.len());
            let name = &rest[..name_end];
            // A bare `function (` (anonymous) or a name immediately followed by something
            // other than `(` (e.g. `function foo` mid-comment) isn't a real declaration.
            if name.is_empty() || !rest[name_end..].starts_with('(') {
                continue;
            }
            *counts.entry(name).or_insert(0) += 1;
        }
        let dupes: Vec<&str> = counts
            .into_iter()
            .filter(|(_, n)| *n > 1)
            .map(|(name, _)| name)
            .collect();
        assert!(
            dupes.is_empty(),
            "top-level function(s) declared in more than one JS fragment (the later one \
             silently wins, the earlier is dead code): {dupes:?}"
        );
    }

    /// Every `NN-name.js`/`.css` file in `assets/ui/{js,css}` must be listed in this file's
    /// `UI_JS`/`UI_CSS` `concat!` — a new fragment added to the directory but never wired
    /// into the concat list compiles fine and is simply never served, dead on arrival.
    #[test]
    fn every_ui_fragment_on_disk_is_wired_into_the_concat_list() {
        let lib_rs_src = include_str!("lib.rs");
        for sub in ["js", "css"] {
            let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("assets/ui")
                .join(sub);
            let mut missing = Vec::new();
            for entry in std::fs::read_dir(&dir).unwrap() {
                let path = entry.unwrap().path();
                if path.extension().and_then(|e| e.to_str()) != Some(sub) {
                    continue;
                }
                let name = path.file_name().unwrap().to_str().unwrap();
                let needle = format!("assets/ui/{sub}/{name}\")");
                if !lib_rs_src.contains(&needle) {
                    missing.push(name.to_owned());
                }
            }
            assert!(
                missing.is_empty(),
                "{sub} fragment(s) on disk but not include_str!'d into UI_{}: {missing:?}",
                sub.to_uppercase()
            );
        }
    }

    /// `id`s the JS bundle creates at runtime — via `document.createElement(...); el.id =
    /// '...'` or by building an `innerHTML` template string containing `id="..."` — rather
    /// than a static `id="..."` in `index.html`. `getElementById` calls against these are
    /// real code, not dead references; each entry below was confirmed by reading the
    /// surrounding JS. Add an id here only after that confirmation, never just to silence a
    /// failure — a genuine dead reference belongs fixed in `UI_JS`/`UI_HTML`, not allowlisted.
    const DYNAMICALLY_CREATED_IDS: &[&str] = &[
        // 27-health.js `makeBanner()`: `document.createElement('div'); bar.id = id;`.
        "health-banner",
        "cli-skew-banner",
        "thin-context-banner",
        // 05-summary.js: built into the summary panel's `innerHTML` template string.
        "export-since",
        "export-cat",
        "summary-classify",
    ];

    /// A `getElementById('missing-id')` call returns `null`, and every guarded branch after
    /// it (`if (el) ...`) silently no-ops forever — invisible to fmt/clippy/test, and to a
    /// human until the feature is reported broken. This is exactly the guard class that
    /// would have caught the dead-container defects #417 fixed. Cross-checks every literal
    /// `getElementById('…')`/`getElementById("…")` call in `UI_JS` against the static
    /// `id="…"` attributes in `UI_HTML`; ids created at runtime are exempted via
    /// `DYNAMICALLY_CREATED_IDS` above.
    ///
    /// Deliberate blind spot: a call built from a concatenated/computed id
    /// (`getElementById('panel-' + tab)`) is not a *literal* call, so it's skipped
    /// entirely rather than false-flagged — this guard only ever proves something about
    /// calls whose id argument is a hardcoded string literal.
    #[test]
    fn every_get_element_by_id_call_resolves_to_a_real_html_id() {
        let mut html_ids = std::collections::HashSet::new();
        let marker = "id=\"";
        let mut from = 0usize;
        while let Some(rel) = UI_HTML[from..].find(marker) {
            let start = from + rel + marker.len();
            let Some(end_rel) = UI_HTML[start..].find('"') else {
                break;
            };
            html_ids.insert(&UI_HTML[start..start + end_rel]);
            from = start + end_rel;
        }

        let mut calls = 0u32;
        let mut dead: Vec<&str> = Vec::new();
        let call = "getElementById(";
        let mut from = 0usize;
        while let Some(rel) = UI_JS[from..].find(call) {
            let start = from + rel + call.len();
            from = start;
            let Some(quote) = UI_JS[start..].chars().next() else {
                break;
            };
            if quote != '\'' && quote != '"' {
                continue;
            }
            let val_start = start + quote.len_utf8();
            let Some(end_rel) = UI_JS[val_start..].find(quote) else {
                continue;
            };
            let val_end = val_start + end_rel;
            // Only a literal call — `getElementById('id')` with nothing else inside the
            // parens — counts. `getElementById('prefix-' + x)` has more after the closing
            // quote before `)`, so it's a computed id, not a literal one; skip it rather
            // than false-flag a computed suffix as a dead reference.
            if !UI_JS[val_end + quote.len_utf8()..].starts_with(')') {
                continue;
            }
            calls += 1;
            let id = &UI_JS[val_start..val_end];
            if !html_ids.contains(id) && !DYNAMICALLY_CREATED_IDS.contains(&id) {
                dead.push(id);
            }
        }
        // A floor, not an exact count: if a refactor (e.g. a `$(id)` helper) changes how
        // most calls are written, this catches the guard silently going vacuous instead of
        // passing by accident. (248 literal calls at the time this test was written.)
        assert!(
            calls >= 100,
            "only found {calls} literal getElementById(...) calls in UI_JS — the parser \
             above may no longer match how the bundle calls it (expected 100+)"
        );
        dead.sort_unstable();
        dead.dedup();
        assert!(
            dead.is_empty(),
            "getElementById(...) call(s) in UI_JS reference an id with no static id=\"...\" \
             in UI_HTML and not in DYNAMICALLY_CREATED_IDS — either a dead reference (fix \
             the JS) or a genuinely dynamic id (add it to the allowlist above after \
             confirming it's created at runtime): {dead:?}"
        );
    }

    /// Regression guard for the stored-XSS sinks fixed in this change (Wave 0 of the review
    /// sweep). These three fragments used to build `onclick="fn(" + JSON.stringify(untrusted)
    /// + ")"` HTML strings from filenames, pack names, and weight targets and `innerHTML`
    /// them into the live DOM — a payload as simple as a file literally named
    /// `a"><img src=x onerror=...>` executed with full authenticated API access the moment
    /// its summary was opened. The fix routes every one of those sinks through
    /// `addEventListener` with the value captured in a closure instead, so none of these
    /// fragments should build an `onclick="..."` HTML attribute any more.
    ///
    /// The one allowed exception is the pre-existing, unrelated idiom
    /// `document.querySelector('button[onclick="literalFn()"]')` — locating a *static*
    /// button already declared with a literal, non-interpolated onclick in `index.html`, not
    /// a live sink — allowlisted per-line rather than dropped from the scan entirely.
    #[test]
    fn fixed_xss_sink_fragments_build_no_onclick_attributes() {
        let fragments: &[(&str, &str)] = &[
            (
                "13-classify.js",
                include_str!("../assets/ui/js/13-classify.js"),
            ),
            (
                "16-context-packs.js",
                include_str!("../assets/ui/js/16-context-packs.js"),
            ),
            (
                "17-weights.js",
                include_str!("../assets/ui/js/17-weights.js"),
            ),
        ];
        for (name, src) in fragments {
            for (i, line) in src.lines().enumerate() {
                if !line.contains("onclick=\"") {
                    continue;
                }
                // The one allowlisted idiom, matched by its exact substring rather than by
                // "this line happens to also mention querySelector somewhere" — a future line
                // that both looks up an element AND builds hostile HTML on the same line must
                // still fail this check.
                if line.contains("querySelector('button[onclick=\"") {
                    continue;
                }
                panic!(
                    "{name}:{}: re-introduced an onclick=\"...\" HTML attribute — route the \
                     handler through addEventListener with the value captured in a closure \
                     instead (this is exactly the stored-XSS pattern fixed in this file's git \
                     history): {line}",
                    i + 1
                );
            }
        }
    }

    // ── Test scaffolding ────────────────────────────────────────────────────────
    // Stub AI backends: the handlers exercised below (stats/search/keys) never call
    // them, but `AppState` requires concrete trait objects.
    struct StubEmbedder(f32);
    #[async_trait::async_trait]
    impl Embedder for StubEmbedder {
        async fn embed(&self, _text: &str) -> anyhow::Result<Vec<f32>> {
            Ok(vec![self.0; 8])
        }
        fn dim(&self) -> usize {
            8
        }
    }
    struct StubGenerator;
    #[async_trait::async_trait]
    impl Generator for StubGenerator {
        async fn generate(&self, _prompt: &str) -> anyhow::Result<String> {
            Ok("stub".to_owned())
        }
    }

    fn entry(path: &str, kind: EntryKind) -> Entry {
        Entry {
            path: PathBuf::from(path),
            kind,
            size: 10,
            modified: None,
            hint: None,
            is_binary: false,
        }
    }
    fn chunk(path: &str, seq: usize, text: &str) -> ChunkRecord {
        ChunkRecord {
            entry_path: path.to_owned(),
            seq,
            heading: String::new(),
            text: text.to_owned(),
            language: None,
            embedding: None,
            embed_model: None,
            content_hash: None,
        }
    }

    fn state_with(store: Store) -> AppState {
        state_with_db(store, PathBuf::from(":memory:"))
    }

    /// A unique temp DB path for tests that need a real file (so a handler's
    /// `Store::open(db_path)` reopens the SAME database — `:memory:` would not).
    fn temp_db_path(tag: &str) -> PathBuf {
        let mut p = std::env::temp_dir();
        p.push(format!("indexa-web-test-{}-{}.db", std::process::id(), tag));
        let _ = std::fs::remove_file(&p);
        p
    }

    /// A unique temp config.toml path for tests that reach a config-write handler. Mirrors
    /// `temp_db_path`'s process-id-keyed uniqueness (parallel `cargo test` runs must never
    /// collide) and — critically — must NEVER be able to resolve to the real OS config path
    /// (`indexa_core::config::default_config_path()`), which is exactly what
    /// `state_with_db` below is for: routing every `AppState` built in this test module
    /// through a fresh scratch file instead.
    fn temp_config_path(tag: &str) -> PathBuf {
        let mut p = std::env::temp_dir();
        p.push(format!(
            "indexa-web-test-config-{}-{}.toml",
            std::process::id(),
            tag
        ));
        let _ = std::fs::remove_file(&p);
        p
    }

    fn state_with_db(store: Store, db_path: PathBuf) -> AppState {
        state_with_embedder(store, db_path, Arc::new(StubEmbedder(0.0)))
    }

    /// An `AppState` whose store lives in a real temp FILE rather than `:memory:`.
    ///
    /// Required by every handler that opens its OWN connection through `state.db_path`
    /// instead of taking the shared mutex (`handlers/graph.rs`, `handlers/insights_handler.rs`,
    /// and — since the store-lock fix — `api_packs_export` / `api_map_treemap`). With
    /// `:memory:` each `Store::open` creates a brand-new EMPTY database, so such a handler
    /// would never see what the test seeded.
    fn state_with_file_db(tag: &str, seed: impl FnOnce(&mut Store)) -> AppState {
        let path = temp_db_path(tag);
        let mut store = Store::open(&path).expect("temp db opens");
        seed(&mut store);
        state_with_db(store, path)
    }

    /// Same as `state_with_db`, but with a caller-supplied embedder — the seam
    /// `api_packs_search_does_not_hold_store_lock_across_embed` needs to inject a
    /// `GatedEmbedder` whose `embed()` blocks until signaled, without touching `StubEmbedder`
    /// (which every other test in this module implicitly relies on completing instantly).
    fn state_with_embedder(
        store: Store,
        db_path: PathBuf,
        embedder: Arc<dyn Embedder + Send + Sync + 'static>,
    ) -> AppState {
        // The sender is dropped immediately; the receiver still yields its last value on
        // `borrow()`, and none of the tested handlers read telemetry anyway.
        let (_tx, telemetry) = tokio::sync::watch::channel(crate::dto::TelemetrySample::default());
        // Every AppState built for a test gets its OWN scratch config path, never the real
        // one. `db_path` alone can't seed this — most callers pass the shared literal
        // `":memory:"` — so a per-call counter keeps every state's config_path unique even
        // across concurrently-running tests.
        static CONFIG_TAG: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        let tag = CONFIG_TAG.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let config_path = Arc::new(temp_config_path(&format!("state-{tag}")));
        AppState {
            store: Arc::new(Mutex::new(store)),
            embedder,
            llm: Arc::new(StubGenerator),
            config: Arc::new(Config::default()),
            jobs: Arc::new(tokio::sync::RwLock::new(std::collections::HashMap::new())),
            db_path: Arc::new(db_path),
            config_path,
            log_dir: Arc::new(std::env::temp_dir()),
            walk_semaphore: Arc::new(tokio::sync::Semaphore::new(2)),
            machine_spec: Arc::new(indexa_core::resource::detect_machine()),
            telemetry,
            ann: Arc::new(tokio::sync::RwLock::new(AnnCache::default())),
            ann_build_lock: Arc::new(tokio::sync::Mutex::new(())),
            watch_sessions: Arc::new(tokio::sync::Mutex::new(std::collections::HashMap::new())),
        }
    }

    /// GET `uri` through the real router; return (status, parsed-JSON-body).
    async fn get_json(app: Router, uri: &str) -> (StatusCode, serde_json::Value) {
        let resp = app
            .oneshot(Request::builder().uri(uri).body(Body::empty()).unwrap())
            .await
            .unwrap();
        let status = resp.status();
        let bytes = axum::body::to_bytes(resp.into_body(), usize::MAX)
            .await
            .unwrap();
        let json = serde_json::from_slice(&bytes).unwrap_or(serde_json::Value::Null);
        (status, json)
    }

    // ── Tests ────────────────────────────────────────────────────────────────────

    /// The `Content-Security-Policy` header (added by `add_security_headers`, defense in
    /// depth for the stored-XSS fix above) must actually reach responses served through the
    /// real router, not just be defined and unwired.
    #[tokio::test]
    async fn root_response_carries_a_content_security_policy_header() {
        let app = build_router(state_with(Store::open_in_memory().unwrap()), 7620);
        let resp = app
            .oneshot(Request::builder().uri("/").body(Body::empty()).unwrap())
            .await
            .unwrap();
        let csp = resp
            .headers()
            .get(header::CONTENT_SECURITY_POLICY)
            .expect("CSP header missing from the UI response")
            .to_str()
            .unwrap();
        assert!(csp.contains("default-src 'self'"));
        assert!(csp.contains("object-src 'none'"));
        assert!(csp.contains("frame-ancestors 'none'"));
        assert_eq!(
            resp.headers()
                .get(header::REFERRER_POLICY)
                .unwrap()
                .to_str()
                .unwrap(),
            "no-referrer"
        );
    }

    #[tokio::test]
    async fn guard_denial_carries_referrer_policy_header() {
        let app = build_router(state_with(Store::open_in_memory().unwrap()), 7620);
        let resp = app
            .oneshot(
                Request::builder()
                    .uri("/api/status")
                    .header(header::HOST, "attacker.example")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::FORBIDDEN);
        assert_eq!(
            resp.headers()
                .get(header::REFERRER_POLICY)
                .unwrap()
                .to_str()
                .unwrap(),
            "no-referrer"
        );
    }

    /// The static UI bundle (JS, and by construction CSS/HTML too — `cached_asset` is shared
    /// code) must send a content-hash `ETag` and honor `If-None-Match` with a bodyless `304`,
    /// so a repeat page load doesn't re-download the whole bundle every time.
    #[tokio::test]
    async fn ui_asset_sends_etag_and_304_on_match() {
        use axum::http::header::{ETAG, IF_NONE_MATCH};
        let app = build_router(state_with(Store::open_in_memory().unwrap()), 7620);

        // First load, no If-None-Match → 200 with a quoted content-hash ETag.
        let resp = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri("/assets/app.js")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::OK);
        assert_eq!(
            resp.headers()
                .get(header::REFERRER_POLICY)
                .unwrap()
                .to_str()
                .unwrap(),
            "no-referrer"
        );
        let etag = resp
            .headers()
            .get(ETAG)
            .expect("ETag header missing from asset response")
            .to_str()
            .unwrap()
            .to_owned();
        assert!(
            etag.starts_with('"') && etag.ends_with('"'),
            "expected a quoted strong ETag, got: {etag}"
        );
        let body_bytes = axum::body::to_bytes(resp.into_body(), usize::MAX)
            .await
            .unwrap();
        assert!(
            !body_bytes.is_empty(),
            "first load must return the full bundle body"
        );

        // Repeat with a MATCHING If-None-Match → 304 Not Modified, empty body.
        let resp2 = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri("/assets/app.js")
                    .header(IF_NONE_MATCH, &etag)
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(resp2.status(), StatusCode::NOT_MODIFIED);
        assert_eq!(
            resp2
                .headers()
                .get(header::REFERRER_POLICY)
                .unwrap()
                .to_str()
                .unwrap(),
            "no-referrer"
        );
        let body2 = axum::body::to_bytes(resp2.into_body(), usize::MAX)
            .await
            .unwrap();
        assert!(body2.is_empty(), "304 response must not carry a body");

        // A STALE/missing If-None-Match → full 200 with a fresh, matching ETag header again.
        let resp3 = app
            .oneshot(
                Request::builder()
                    .uri("/assets/app.js")
                    .header(IF_NONE_MATCH, "\"not-the-real-etag\"")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(resp3.status(), StatusCode::OK);
        let etag3 = resp3
            .headers()
            .get(ETAG)
            .expect("ETag header missing on stale-If-None-Match response")
            .to_str()
            .unwrap();
        assert_eq!(
            etag3, etag,
            "ETag must be stable across requests for an unchanged bundle"
        );
        let body3 = axum::body::to_bytes(resp3.into_body(), usize::MAX)
            .await
            .unwrap();
        assert!(
            !body3.is_empty(),
            "stale If-None-Match must still return the full body"
        );
    }

    #[tokio::test]
    async fn api_stats_empty_store_is_zero() {
        let app = build_router(state_with_file_db("stats-empty", |_| {}), 7620);
        let (status, json) = get_json(app, "/api/stats").await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(json["entries"], 0);
        assert_eq!(json["chunks"], 0);
    }

    #[tokio::test]
    async fn api_stats_counts_seeded_rows() {
        let state = state_with_file_db("stats-seeded", |store| {
            store
                .upsert_entries(&[
                    entry("/r", EntryKind::Dir),
                    entry("/r/a.rs", EntryKind::File),
                ])
                .unwrap();
            store
                .upsert_chunks(&[chunk("/r/a.rs", 0, "fn main() {}")])
                .unwrap();
        });
        let app = build_router(state, 7620);
        let (status, json) = get_json(app, "/api/stats").await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(json["entries"], 2);
        assert_eq!(json["chunks"], 1);
    }

    #[tokio::test]
    async fn api_search_empty_query_returns_empty_array() {
        let app = build_router(state_with(Store::open_in_memory().unwrap()), 7620);
        let (status, json) = get_json(app, "/api/search?q=").await;
        assert_eq!(status, StatusCode::OK);
        assert!(json.is_array());
        assert_eq!(json.as_array().unwrap().len(), 0);
    }

    #[tokio::test]
    async fn api_search_query_returns_ok_array() {
        let mut store = Store::open_in_memory().unwrap();
        store
            .upsert_entries(&[entry("/r/alpha.rs", EntryKind::File)])
            .unwrap();
        store
            .upsert_chunks(&[chunk("/r/alpha.rs", 0, "the quick brown fox")])
            .unwrap();
        let app = build_router(state_with(store), 7620);
        let (status, json) = get_json(app, "/api/search?q=alpha").await;
        assert_eq!(status, StatusCode::OK);
        assert!(json.is_array());
    }

    #[tokio::test]
    async fn api_review_lists_and_answers_open_decisions() {
        let mut store = Store::open_in_memory().unwrap();
        store
            .record_decision(indexa_core::store::NewDecision {
                decision_type: "classification".to_owned(),
                subject: "/r/proj".to_owned(),
                params: serde_json::json!({"category": "code", "confidence": 0.7}),
                options: serde_json::json!(["work", "code", "ignore"]),
                auto_value: Some("code".to_owned()),
                confidence: Some(0.7),
                evidence_hash: "fp1".to_owned(),
                priority: 50,
                paths: vec!["/r/proj".to_owned()],
            })
            .unwrap()
            .unwrap();
        let state = state_with(store);
        let app = build_router(state.clone(), 7620);

        let (status, json) = get_json(app.clone(), "/api/review").await;
        assert_eq!(status, StatusCode::OK);
        let q = &json.as_array().unwrap()[0];
        assert_eq!(q["decision_type"], "classification");
        assert!(q["title"].as_str().unwrap().contains("/r/proj"));
        let id = q["id"].as_i64().unwrap();

        let (status, json) = get_json(app.clone(), "/api/review/count").await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(json["open"], 1);

        // Answer through the real route: the projection must land in classifications.
        let body = serde_json::json!({ "id": id, "chosen": "work" });
        let resp = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .header("origin", "http://localhost:7620")
                    .uri("/api/review/answer")
                    .header("content-type", "application/json")
                    .body(Body::from(serde_json::to_vec(&body).unwrap()))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::OK);
        let bytes = axum::body::to_bytes(resp.into_body(), usize::MAX)
            .await
            .unwrap();
        let json: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(json["answered"], true);
        assert_eq!(json["effects"]["classification"], "work");

        {
            let store = state.store.lock().await;
            let c = store.classification_for("/r/proj").unwrap().unwrap();
            assert_eq!((c.category.as_str(), c.source.as_str()), ("work", "user"));
            assert_eq!(store.open_decision_count().unwrap(), 0);
        }
        let (status, json) = get_json(app, "/api/review/history?subject=/r/proj").await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(json.as_array().unwrap().len(), 1);
        assert_eq!(json[0]["status"], "decided");
        assert_eq!(json[0]["chosen"], "work");
    }

    #[tokio::test]
    async fn api_review_revert_restores_a_superseded_answer() {
        // Build a chain: decided "work" → re-ask decided "code" (supersedes it),
        // then revert the original via the real route. The endpoint shares
        // core::decisions::revert_decision with the CLI.
        let mut store = Store::open_in_memory().unwrap();
        let q = |hash: &str, priority: i64| indexa_core::store::NewDecision {
            decision_type: "classification".to_owned(),
            subject: "/r/proj".to_owned(),
            params: serde_json::json!({"category": "code", "confidence": 0.7}),
            options: serde_json::json!(["work", "code", "ignore"]),
            auto_value: Some("code".to_owned()),
            confidence: Some(0.7),
            evidence_hash: hash.to_owned(),
            priority,
            paths: vec!["/r/proj".to_owned()],
        };
        let p = store.record_decision(q("fp1", 50)).unwrap().unwrap();
        indexa_core::decisions::decide_and_apply(&mut store, p, "work", "user").unwrap();
        let c = store.supersede_with(p, q("fp2", 100)).unwrap().unwrap();
        indexa_core::decisions::decide_and_apply(&mut store, c, "code", "user").unwrap();
        let state = state_with(store);
        let app = build_router(state.clone(), 7620);

        let body = serde_json::json!({ "id": p });
        let resp = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .header("origin", "http://localhost:7620")
                    .uri("/api/review/revert")
                    .header("content-type", "application/json")
                    .body(Body::from(serde_json::to_vec(&body).unwrap()))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::OK);
        let bytes = axum::body::to_bytes(resp.into_body(), usize::MAX)
            .await
            .unwrap();
        let json: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(json["reverted"], true);
        assert_eq!(json["chosen"], "work");
        assert_eq!(json["superseded_id"], c);
        assert_eq!(json["effects"]["classification"], "work");
        {
            let store = state.store.lock().await;
            let cls = store.classification_for("/r/proj").unwrap().unwrap();
            assert_eq!(cls.category, "work");
        }

        // The history route (the chain view's data source) shows 3 revisions.
        let (status, json) = get_json(app, "/api/review/history?subject=/r/proj").await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(json.as_array().unwrap().len(), 3);
    }

    #[tokio::test]
    async fn api_review_dismiss_evidence_records_sticky_dismissal() {
        // The endpoint re-derives the cluster from the detector's own scan, so
        // the duplicate evidence must really exist (shared content hash).
        let mut seeded = Store::open_in_memory().unwrap();
        for p in ["/r/a.txt", "/r/b.txt"] {
            seeded
                .upsert_summary(&indexa_core::store::SummaryRecord {
                    path: p.to_owned(),
                    kind: "file".into(),
                    parent_path: Some("/r".into()),
                    depth: 2,
                    summary: format!("summary of {p}"),
                    summary_l0: None,
                    embedding: None,
                    child_count: 0,
                    byte_size: 10,
                    model: "test".into(),
                    source_hash: "H1".into(),
                    generated_at: 1,
                })
                .unwrap();
        }
        let state = state_with(seeded);
        let app = build_router(state.clone(), 7620);

        async fn post_dismiss(
            app: Router,
            body: serde_json::Value,
        ) -> (StatusCode, serde_json::Value) {
            let resp = app
                .oneshot(
                    Request::builder()
                        .method("POST")
                        .header("origin", "http://localhost:7620")
                        .uri("/api/review/dismiss-evidence")
                        .header("content-type", "application/json")
                        .body(Body::from(serde_json::to_vec(&body).unwrap()))
                        .unwrap(),
                )
                .await
                .unwrap();
            let status = resp.status();
            let bytes = axum::body::to_bytes(resp.into_body(), usize::MAX)
                .await
                .unwrap();
            (
                status,
                serde_json::from_slice(&bytes).unwrap_or(serde_json::Value::Null),
            )
        }

        let body = serde_json::json!({
            "kind": "duplicate",
            "paths": ["/r/a.txt", "/r/b.txt"],
        });
        let (status, json) = post_dismiss(app.clone(), body).await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(json["dismissed"], 1);

        // The dismissal never surfaces as an open question.
        {
            let store = state.store.lock().await;
            assert_eq!(store.open_decision_count().unwrap(), 0);
            let hist = store.decision_history("duplicate", "/r/a.txt").unwrap();
            assert_eq!(hist.len(), 1);
            assert_eq!(hist[0].status, "dismissed");
        }

        // Client-input shaped errors are 400s, never 500s.
        let (status, _) = post_dismiss(
            app.clone(),
            serde_json::json!({"kind": "nonsense", "paths": ["/x"]}),
        )
        .await;
        assert_eq!(status, StatusCode::BAD_REQUEST);
        let (status, _) = post_dismiss(
            app,
            serde_json::json!({"kind": "duplicate", "paths": ["/only-one"]}),
        )
        .await;
        assert_eq!(status, StatusCode::BAD_REQUEST);
    }

    #[tokio::test]
    async fn api_keys_post_is_forbidden_without_env_gate() {
        // The write gate must reject when INDEXA_WEB_ALLOW_KEY_EDIT != "1". CI leaves it
        // unset and no test in this binary sets it, so the closed-gate path is deterministic.
        let app = build_router(state_with(Store::open_in_memory().unwrap()), 7620);
        let body = serde_json::json!({ "provider": "openai", "key": "sk-test" });
        let resp = app
            .oneshot(
                Request::builder()
                    .method("POST")
                    .header("origin", "http://localhost:7620")
                    .uri("/api/keys")
                    .header("content-type", "application/json")
                    .body(Body::from(serde_json::to_vec(&body).unwrap()))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::FORBIDDEN);
    }

    #[tokio::test]
    async fn api_config_features_audio_binary_change_is_forbidden_without_env_gate() {
        // H7: audio_binary names an executable path the indexer later spawns. Setting a
        // NEW value must be gated the same as api_keys/api_config_provider_set. CI leaves
        // INDEXA_WEB_ALLOW_KEY_EDIT unset and no test in this binary sets it, so the
        // closed-gate path is deterministic (same convention as api_keys_post_is_forbidden…
        // above).
        //
        // The handler reads state.config_path to compare against (see
        // api_config_features_set's doc comment — comparing against a freshly-loaded value
        // rather than the AppState snapshot is deliberate, closes a stale-snapshot bypass)
        // and only rejects when the posted value differs from what's on disk. Since
        // `state_with` points config_path at a scratch file that starts absent, the load
        // resolves to Config::default() (audio.binary == None), so ANY non-empty posted
        // value already reads as "changed" here — the canary no longer needs to dodge a
        // real on-disk value to stay deterministic, it's just belt-and-suspenders. Keep it
        // obviously fake anyway: do not change this to a plausible-looking path.
        let app = build_router(state_with(Store::open_in_memory().unwrap()), 7620);
        let (status, json) = post_json(
            app,
            "/api/config/features",
            serde_json::json!({ "audio_binary": "/nonexistent/h7-test-canary-binary-do-not-reuse" }),
        )
        .await;
        assert_eq!(status, StatusCode::FORBIDDEN);
        assert!(json["error"]
            .as_str()
            .unwrap_or_default()
            .contains("INDEXA_WEB_ALLOW_KEY_EDIT"));
    }

    // No unit test exercises api_config_features_set's own success path (the "no-op resend
    // isn't gated" behavior) — that stays verified live instead, via `indexa serve` against
    // a HOME-overridden scratch profile (see the H7 PR description for the transcript).
    // But every config-write handler now goes through `state.config_path` (see AppState's
    // doc comment and `state_with_db` above) rather than the global
    // `config::default_config_path()`, so a test CAN safely reach past a gate into
    // `config::save` without ever touching the developer's real config.toml. The test below
    // proves the seam actually routes writes there, using the one handler that needs no env
    // gate to reach `config::save` (api_config_resource_set is deliberately ungated — see
    // its doc comment in handlers/config.rs).

    #[tokio::test]
    async fn api_config_resource_set_writes_the_scratch_path_never_the_real_config() {
        // Regression proof for the config-path test-injection seam (see AppState's
        // `config_path` doc comment above): before this field existed, this handler called
        // the GLOBAL indexa_core::config::default_config_path() directly and unconditionally
        // — this exact test, run against that code, would have silently written into the
        // developer's real OS config file. api_config_resource_set is the sharpest case: it
        // has NO env gate at all (by design, see handlers/config.rs), so it was the handler
        // the plan flagged as "no test hits it today; the first one that does corrupts the
        // live config with no canary and no warning."
        let state = state_with(Store::open_in_memory().unwrap());
        let scratch = state.config_path.clone();
        assert_ne!(
            *scratch,
            indexa_core::config::default_config_path(),
            "a test AppState's config_path must never equal the real OS config path"
        );
        assert!(
            !scratch.exists(),
            "scratch config path must start absent, not reuse a leftover file"
        );

        let app = build_router(state.clone(), 7620);
        let (status, json) = post_json(
            app,
            "/api/config/resource",
            serde_json::json!({ "profile": "performance", "headroom_gb": 2.0 }),
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(json["saved"], true);

        // The write landed on the scratch path, with the posted values applied...
        let saved = indexa_core::config::load(&scratch).unwrap();
        assert_eq!(saved.resource.profile.as_str(), "performance");
        assert_eq!(saved.resource.headroom_gb, 2.0);
        let (status, current) =
            get_json(build_router(state.clone(), 7620), "/api/config/resource").await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(current["profile"], "performance");
        assert_eq!(current["headroom_gb"], 2.0);
        // ...and the real OS config path is untouched: this test never called
        // config::save with any path other than the scratch one above.
        let _ = std::fs::remove_file(&*scratch);
    }

    #[tokio::test]
    async fn api_packs_export_redacts_secrets() {
        // Regression guard: the pack export route must scrub secrets before content
        // leaves the machine over HTTP — the same invariant the whole-tree export,
        // MCP export_pack, and CLI `pack export` enforce. A summary carrying an AWS
        // key must come back redacted, never verbatim. v0.78: pack exports also relabel the
        // marker to the pack-only `[redacted:<kind>]` style (display-only, applied after
        // redact_secrets — see `relabel_pack_redaction_markers`), so the marker checked below
        // is that style, not the shared `[REDACTED-<kind>]` one `redact_secrets` itself emits.
        let state = state_with_file_db("export-redacts", |store| {
            store
                .upsert_summary(&indexa_core::store::SummaryRecord {
                    path: "/r/creds.txt".into(),
                    kind: "file".into(),
                    parent_path: Some("/r".into()),
                    depth: 2,
                    summary: "deploy config: aws_key = AKIAIOSFODNN7EXAMPLE".into(),
                    summary_l0: None,
                    embedding: None,
                    child_count: 0,
                    byte_size: 10,
                    model: "test".into(),
                    source_hash: "H1".into(),
                    generated_at: 1,
                })
                .unwrap();
            let pack_id = store.create_pack("secrets", None).unwrap();
            store
                .add_pack_paths(&pack_id, &["/r/creds.txt".to_owned()])
                .unwrap();
        });
        let app = build_router(state, 7620);
        let resp = app
            .oneshot(
                Request::builder()
                    .uri("/api/packs/secrets/export?format=md")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::OK);
        let bytes = axum::body::to_bytes(resp.into_body(), usize::MAX)
            .await
            .unwrap();
        let body = String::from_utf8(bytes.to_vec()).unwrap();
        assert!(
            !body.contains("AKIAIOSFODNN7EXAMPLE"),
            "AWS key leaked through pack export: {body}"
        );
        assert!(
            !body.contains("[REDACTED-"),
            "pack exports must relabel to the pack-only style, not the shared marker: {body}"
        );
        assert!(
            body.contains("[redacted:aws-key]"),
            "expected the pack-style redaction marker in pack export, got: {body}"
        );
    }

    #[tokio::test]
    async fn api_packs_items_get_and_set_mode() {
        let mut store = Store::open_in_memory().unwrap();
        let pack_id = store.create_pack("modes", None).unwrap();
        store
            .add_pack_paths(&pack_id, &["/a.rs".to_owned()])
            .unwrap();
        store
            .upsert_chunks(&[chunk("/a.rs", 0, "fn a() {}")])
            .unwrap();

        let app = build_router(state_with(store), 7620);

        // Defaults to "reference".
        let (status, json) = get_json(app.clone(), "/api/packs/modes/items").await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(json["items"][0]["path"], "/a.rs");
        assert_eq!(json["items"][0]["inclusion_mode"], "reference");
        assert_eq!(json["items"][0]["has_pinned_snapshot"], false);

        // Pin it.
        let (status, json) = post_json(
            app.clone(),
            "/api/packs/modes/items/mode",
            serde_json::json!({ "path": "/a.rs", "mode": "pinned" }),
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(json["inclusion_mode"], "pinned");

        let (_, json) = get_json(app.clone(), "/api/packs/modes/items").await;
        assert_eq!(json["items"][0]["inclusion_mode"], "pinned");
        assert_eq!(json["items"][0]["has_pinned_snapshot"], true);

        // An invalid mode is rejected with 400, not silently accepted.
        let (status, _) = post_json(
            app.clone(),
            "/api/packs/modes/items/mode",
            serde_json::json!({ "path": "/a.rs", "mode": "bogus" }),
        )
        .await;
        assert_eq!(status, StatusCode::BAD_REQUEST);

        // A path not in the pack 404s.
        let (status, _) = post_json(
            app,
            "/api/packs/modes/items/mode",
            serde_json::json!({ "path": "/never-added.rs", "mode": "pinned" }),
        )
        .await;
        assert_eq!(status, StatusCode::NOT_FOUND);
    }

    #[tokio::test]
    async fn api_packs_export_dry_run_reports_size_and_writes_no_exported_event() {
        let state = state_with_file_db("export-dry", |store| {
            store
                .upsert_summary(&indexa_core::store::SummaryRecord {
                    path: "/r/a.rs".into(),
                    kind: "file".into(),
                    parent_path: Some("/r".into()),
                    depth: 1,
                    summary: "a summary".into(),
                    summary_l0: None,
                    embedding: None,
                    child_count: 0,
                    byte_size: 10,
                    model: "test".into(),
                    source_hash: "H1".into(),
                    generated_at: 1,
                })
                .unwrap();
            let pack_id = store.create_pack("dry", None).unwrap();
            store
                .add_pack_paths(&pack_id, &["/r/a.rs".to_owned()])
                .unwrap();
        });
        let app = build_router(state, 7620);
        let (status, json) = get_json(app, "/api/packs/dry/export?format=xml&dry_run=true").await;
        assert_eq!(status, StatusCode::OK);
        assert!(json["approx_tokens"].as_u64().unwrap() > 0, "got: {json}");
        assert!(json["bytes"].as_u64().unwrap() > 0, "got: {json}");
        assert_eq!(json["items_exported"], 1);
    }

    #[tokio::test]
    async fn api_packs_export_dry_run_okf_on_a_missing_pack_reports_404_not_400() {
        // Regression: the "dry_run unsupported with format=okf" 400 check used to run BEFORE
        // the pack-existence lookup, so probing a typo'd pack name with that combination
        // returned 400 instead of 404 — a resource that doesn't exist takes priority over a
        // param-combination complaint that implies the pack itself was found.
        let app = build_router(state_with_file_db("export-okf-404", |_| {}), 7620);
        let (status, json) = get_json(
            app,
            "/api/packs/does-not-exist/export?format=okf&dry_run=true",
        )
        .await;
        assert_eq!(status, StatusCode::NOT_FOUND, "got: {json}");
    }

    /// A dedicated temp directory per test tag (mirrors `temp_db_path`'s style) — real files
    /// are needed here since `stale_pack_paths` stats the live disk, unlike the in-memory DB.
    fn temp_fixture_dir(tag: &str) -> PathBuf {
        let mut p = std::env::temp_dir();
        p.push(format!(
            "indexa-web-test-{}-{}-dir",
            std::process::id(),
            tag
        ));
        let _ = std::fs::remove_dir_all(&p);
        std::fs::create_dir_all(&p).unwrap();
        p
    }

    #[tokio::test]
    async fn api_packs_export_reports_stale_files_count() {
        let dir = temp_fixture_dir("export-stale");
        let file = dir.join("a.rs");
        std::fs::write(&file, b"fn foo() {}").unwrap();
        let file_s = file.to_string_lossy().to_string();

        let state = state_with_file_db("export-stale", |store| {
            // The web export route builds its tree from summaries (not chunks — unlike CLI/MCP's
            // `--signatures`), so a summary is required for `exported > 0`.
            store
                .upsert_summary(&indexa_core::store::SummaryRecord {
                    path: file_s.clone(),
                    kind: "file".into(),
                    parent_path: Some(dir.to_string_lossy().into_owned()),
                    depth: 2,
                    summary: "a test file".into(),
                    summary_l0: None,
                    embedding: None,
                    child_count: 0,
                    byte_size: 10,
                    model: "test".into(),
                    source_hash: "H1".into(),
                    generated_at: 1,
                })
                .unwrap();
            store
                .upsert_chunks(&[ChunkRecord {
                    embedding: Some(vec![0.1, 0.2, 0.3]),
                    embed_model: Some("test".to_owned()),
                    language: Some("rust".to_owned()),
                    ..chunk(&file_s, 0, "fn foo() {}")
                }])
                .unwrap();
            // Pin indexed_at to the epoch — long before the file's real mtime — so it reads stale.
            store
                .db_connection()
                .execute(
                    "UPDATE chunks SET indexed_at = 1 WHERE entry_path = ?1",
                    rusqlite::params![file_s],
                )
                .unwrap();
            let pack_id = store.create_pack("code", None).unwrap();
            store
                .add_pack_paths(&pack_id, std::slice::from_ref(&file_s))
                .unwrap();
        });
        let app = build_router(state, 7620);
        let resp = app
            .oneshot(
                Request::builder()
                    .uri("/api/packs/code/export?format=xml")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::OK);
        let bytes = axum::body::to_bytes(resp.into_body(), usize::MAX)
            .await
            .unwrap();
        let body = String::from_utf8(bytes.to_vec()).unwrap();
        assert!(
            body.contains("stale_files=\"1\""),
            "expected stale_files=\"1\" in the export header, got: {body}"
        );
    }

    #[tokio::test]
    async fn api_packs_refresh_replaces_vectors_from_a_different_runtime_model() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().canonicalize().unwrap().join("member.txt");
        std::fs::write(
            &file,
            "Synthetic content for the pack refresh fixture. ".repeat(40),
        )
        .unwrap();
        let path = file.to_str().unwrap();
        let db_path = dir.path().join("index.db");
        let mut store = Store::open(&db_path).unwrap();
        store
            .upsert_chunks(&[chunk(path, 0, "seed chunk")])
            .unwrap();
        store
            .upsert_summary(&summary(path, "file", None, 0))
            .unwrap();
        let pack = store.create_pack("fixture", None).unwrap();
        store.add_pack_paths(&pack, &[path.to_owned()]).unwrap();

        let mut state = state_with_db(store, db_path);
        let config = Arc::make_mut(&mut state.config);
        config.embedding.model = "model-a".into();
        config.embedding.dim = 8;
        config.resource.headroom_gb = 0.001;

        let refresh = |state: AppState| async move {
            let app = build_router(state.clone(), 7620);
            let (status, json) =
                post_json(app, "/api/packs/fixture/refresh", serde_json::json!({})).await;
            assert_eq!(status, StatusCode::OK, "{json}");
            let id =
                uuid::Uuid::parse_str(json["job_id"].as_str().expect("refresh job ID")).unwrap();
            let handle = state.jobs.read().await.get(&id).unwrap().clone();
            tokio::time::timeout(std::time::Duration::from_secs(10), async {
                while handle.status() == JobStatus::Running {
                    tokio::time::sleep(std::time::Duration::from_millis(10)).await;
                }
            })
            .await
            .expect("pack refresh completed");
            let events = handle.history_snapshot();
            assert_eq!(handle.status(), JobStatus::Done, "{events:?}");
        };

        // Generate model A's cached vectors with the same hashes the next refresh will ask for.
        refresh(state.clone()).await;
        let old_embeddings = {
            let store = state.store.lock().await;
            store
                .db_connection()
                .execute("UPDATE chunks SET indexed_at = 4102444800", [])
                .unwrap();
            let cached = store
                .cached_embeddings_by_hash_for_model(path, "model-a")
                .unwrap();
            assert!(!cached.is_empty());
            assert!(cached.values().all(|vector| vector == &[0.0; 8]));
            cached
        };

        Arc::make_mut(&mut state.config).embedding.model = "model-b".into();
        state.embedder = Arc::new(StubEmbedder(0.25));
        let app = build_router(state.clone(), 7620);
        let export = Request::get("/api/packs/fixture/export?format=xml")
            .body(Body::empty())
            .unwrap();
        let response = app.clone().oneshot(export).await.unwrap();
        assert_eq!(response.status(), StatusCode::OK);
        let body = axum::body::to_bytes(response.into_body(), usize::MAX)
            .await
            .unwrap();
        let body = std::str::from_utf8(&body).unwrap();
        assert!(body.contains("stale_files=\"1\""), "{body}");

        refresh(state.clone()).await;
        {
            let store = state.store.lock().await;
            let new_embeddings = store
                .cached_embeddings_by_hash_for_model(path, "model-b")
                .unwrap();
            assert_eq!(new_embeddings.len(), old_embeddings.len());
            for hash in old_embeddings.keys() {
                assert_eq!(new_embeddings[hash], [0.25; 8]);
            }
            let wrong_model_rows: i64 = store.db_connection().query_row(
                "SELECT COUNT(*) FROM chunks WHERE entry_path = ?1 AND embed_model IS NOT 'model-b'",
                [path], |row| row.get(0),
            ).unwrap();
            assert_eq!(wrong_model_rows, 0);
        }
        let (status, json) =
            post_json(app, "/api/packs/fixture/refresh", serde_json::json!({})).await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(json, serde_json::json!({ "stale_files": 0 }));
    }

    #[tokio::test]
    async fn api_packs_refresh_is_a_noop_when_nothing_stale() {
        let dir = temp_fixture_dir("refresh-clean");
        let file = dir.join("b.rs");
        std::fs::write(&file, b"fn bar() {}").unwrap();
        let file_s = file.to_string_lossy().to_string();

        let app = build_router(
            state_with_file_db("refresh-clean", |store| {
                store
                    .upsert_chunks(&[ChunkRecord {
                        embedding: Some(vec![0.1, 0.2, 0.3]),
                        embed_model: Some(Config::default().embedding.model),
                        language: Some("rust".to_owned()),
                        ..chunk(&file_s, 0, "fn bar() {}")
                    }])
                    .unwrap();
                // Pin indexed_at far in the future — current relative to the file's real mtime.
                store
                    .db_connection()
                    .execute(
                        "UPDATE chunks SET indexed_at = 4102444800 WHERE entry_path = ?1",
                        rusqlite::params![file_s],
                    )
                    .unwrap();
                let pack_id = store.create_pack("clean", None).unwrap();
                store
                    .add_pack_paths(&pack_id, std::slice::from_ref(&file_s))
                    .unwrap();
            }),
            7620,
        );
        let (status, json) =
            post_json(app, "/api/packs/clean/refresh", serde_json::json!({})).await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(
            json.get("stale_files").and_then(|v| v.as_i64()),
            Some(0),
            "expected {{stale_files: 0}} with no job started, got: {json}"
        );
        assert!(
            json.get("job_id").is_none(),
            "no job should start when nothing is stale, got: {json}"
        );
    }

    #[tokio::test]
    async fn api_packs_refresh_missing_pack_is_404() {
        let store = Store::open_in_memory().unwrap();
        let app = build_router(state_with(store), 7620);
        let (status, json) = post_json(app, "/api/packs/nope/refresh", serde_json::json!({})).await;
        assert_eq!(status, StatusCode::NOT_FOUND);
        assert!(json.get("error").is_some());
    }

    #[tokio::test]
    async fn api_packs_note_saves_file_and_registers_pack_member() {
        // `db_path` only needs to point at a real, writable directory — `write_note_file` derives
        // `data_dir` from its parent — the store engine itself can stay in-memory.
        let dir = temp_fixture_dir("note-add");
        let db_path = dir.join("index.db");

        let mut store = Store::open_in_memory().unwrap();
        store.create_pack("MyPack", None).unwrap();

        let app = build_router(state_with_db(store, db_path), 7620);
        let (status, json) = post_json(
            app,
            "/api/packs/MyPack/note",
            serde_json::json!({
                "title": "Reset flow",
                "body": "Users reset via a signed email link.",
            }),
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(json.get("saved").and_then(|v| v.as_bool()), Some(true));
        let path = json
            .get("path")
            .and_then(|v| v.as_str())
            .expect("path in response");
        assert!(
            std::path::Path::new(path).exists(),
            "note file should exist on disk: {path}"
        );
        let content = std::fs::read_to_string(path).unwrap();
        assert!(content.contains("# Reset flow"));
        assert!(content.contains("Users reset via a signed email link."));
    }

    #[tokio::test]
    async fn api_packs_note_404s_on_unknown_pack() {
        let dir = temp_fixture_dir("note-unknown-pack");
        let db_path = dir.join("index.db");
        let store = Store::open_in_memory().unwrap();

        let app = build_router(state_with_db(store, db_path), 7620);
        let (status, _json) = post_json(
            app,
            "/api/packs/Ghost/note",
            serde_json::json!({ "title": "T", "body": "B" }),
        )
        .await;
        assert_eq!(status, StatusCode::NOT_FOUND);
    }

    /// An `Embedder` whose `embed()` blocks until released, notifying a caller-supplied
    /// `Notify` on entry so a test can deterministically wait for the call to actually start
    /// (rather than merely having been spawned) before asserting anything about concurrency.
    struct GatedEmbedder {
        entered: Arc<tokio::sync::Notify>,
        release: Arc<tokio::sync::Notify>,
    }
    #[async_trait::async_trait]
    impl Embedder for GatedEmbedder {
        async fn embed(&self, _text: &str) -> anyhow::Result<Vec<f32>> {
            self.entered.notify_one();
            self.release.notified().await;
            Ok(vec![0.0; 8])
        }
        fn dim(&self) -> usize {
            8
        }
    }

    #[tokio::test]
    async fn api_packs_search_does_not_hold_store_lock_across_embed() {
        // Regression guard: `api_packs_search` used to take the store lock BEFORE embedding
        // the query, holding the mutex across the entire embed round-trip and blocking every
        // other request (e.g. a concurrent `GET /api/packs`) for its full duration. Proved
        // deterministically — no elapsed-time assertion, which would flake under CI load —
        // by gating the embed call on a `Notify` and asserting a second, unrelated lock-only
        // request completes promptly while that embed call is still blocked in flight.
        // Pre-fix, this test hangs until the 5s timeout and fails; post-fix it completes fast.
        let dir = temp_fixture_dir("pack-search-gated");
        let db_path = dir.join("index.db");
        let mut store = Store::open(&db_path).unwrap();
        let pack_id = store.create_pack("gated", None).unwrap();
        store
            .add_pack_paths(&pack_id, &["/r/a.rs".to_owned()])
            .unwrap();

        let entered = Arc::new(tokio::sync::Notify::new());
        let release = Arc::new(tokio::sync::Notify::new());
        let embedder = Arc::new(GatedEmbedder {
            entered: entered.clone(),
            release: release.clone(),
        });
        let state = state_with_embedder(store, db_path, embedder);
        let app = build_router(state, 7620);

        // Fire the search request; it blocks inside embed() until `release` fires.
        let search_app = app.clone();
        let search = tokio::spawn(async move {
            search_app
                .oneshot(
                    Request::builder()
                        .uri("/api/packs/gated/search?q=foo")
                        .body(Body::empty())
                        .unwrap(),
                )
                .await
                .unwrap()
        });

        // Wait until the search request has genuinely entered embed(), not just been spawned.
        entered.notified().await;

        // While that embed call is still blocked, an unrelated lock-only request (list packs)
        // must complete promptly — only possible if `api_packs_search` released (or never
        // took) the store lock before calling embed().
        let list_resp = tokio::time::timeout(
            std::time::Duration::from_secs(5),
            app.clone().oneshot(
                Request::builder()
                    .uri("/api/packs")
                    .body(Body::empty())
                    .unwrap(),
            ),
        )
        .await
        .expect(
            "a concurrent GET /api/packs should complete promptly while a pack search's \
             embed() is in flight — the store lock must not be held across the embed call",
        )
        .unwrap();
        assert_eq!(list_resp.status(), StatusCode::OK);

        // Release the blocked embed() and confirm the original search completes cleanly.
        release.notify_one();
        let search_resp = tokio::time::timeout(std::time::Duration::from_secs(5), search)
            .await
            .expect("search request should complete once embed() unblocks")
            .unwrap();
        assert_eq!(search_resp.status(), StatusCode::OK);
    }

    #[tokio::test]
    async fn pack_export_and_treemap_do_not_need_the_shared_store_mutex() {
        // Regression guard for the two heaviest read handlers. `api_packs_export` held
        // `state.store` locked across a freshness stat sweep AND a per-item build_tree +
        // render loop (its own comment conceded the point); `api_map_treemap` held it across
        // `all_coverage_entries`, a full walk of every indexed entry. While either ran, EVERY
        // other request on the local server — health checks, SSE polling, the Activity drawer
        // — was stuck waiting on that one mutex.
        //
        // Proved deterministically, with no elapsed-time assertion: the test itself holds the
        // shared lock for the whole request and asserts both routes still answer. Pre-fix both
        // block until the 5s timeout and fail; post-fix they run on their own connection.
        let state = state_with_file_db("nolock", |store| {
            store
                .upsert_summary(&indexa_core::store::SummaryRecord {
                    path: "/r/a.rs".into(),
                    kind: "file".into(),
                    parent_path: Some("/r".into()),
                    depth: 1,
                    summary: "a summary".into(),
                    summary_l0: None,
                    embedding: None,
                    child_count: 0,
                    byte_size: 10,
                    model: "test".into(),
                    source_hash: "H1".into(),
                    generated_at: 1,
                })
                .unwrap();
            let pack_id = store.create_pack("held", None).unwrap();
            store
                .add_pack_paths(&pack_id, &["/r/a.rs".to_owned()])
                .unwrap();
        });
        let app = build_router(state.clone(), 7620);

        // Hold the shared mutex for the duration of both requests.
        let _guard = state.store.lock().await;

        for uri in ["/api/packs/held/export?format=md", "/api/map/treemap"] {
            let resp = tokio::time::timeout(
                std::time::Duration::from_secs(5),
                app.clone()
                    .oneshot(Request::builder().uri(uri).body(Body::empty()).unwrap()),
            )
            .await
            .unwrap_or_else(|_| {
                panic!("{uri} blocked on the shared store mutex — it must open its own connection")
            })
            .unwrap();
            assert_eq!(resp.status(), StatusCode::OK, "{uri}");
        }
    }

    #[tokio::test]
    async fn treemap_reports_per_file_chunk_counts() {
        // Covers `all_coverage_entries`' grouped-JOIN chunk count end-to-end through the
        // route (the query it replaced used a per-row correlated subquery). A file with two
        // chunks must size larger than one with none.
        let state = state_with_file_db("treemap", |store| {
            store
                .upsert_entries(&[
                    indexa_core::walker::Entry {
                        path: "/r".into(),
                        kind: indexa_core::walker::EntryKind::Dir,
                        size: 0,
                        modified: None,
                        hint: None,
                        is_binary: false,
                    },
                    indexa_core::walker::Entry {
                        path: "/r/a.rs".into(),
                        kind: indexa_core::walker::EntryKind::File,
                        size: 10,
                        modified: None,
                        hint: None,
                        is_binary: false,
                    },
                    indexa_core::walker::Entry {
                        path: "/r/b.rs".into(),
                        kind: indexa_core::walker::EntryKind::File,
                        size: 10,
                        modified: None,
                        hint: None,
                        is_binary: false,
                    },
                ])
                .unwrap();
            store
                .upsert_chunks(&[chunk("/r/a.rs", 0, "one"), chunk("/r/a.rs", 1, "two")])
                .unwrap();
        });
        let app = build_router(state, 7620);
        let (status, json) = get_json(app, "/api/map/treemap").await;
        assert_eq!(status, StatusCode::OK, "got: {json}");
        // The builder rolls files up into their directory node, so assert on the propagated
        // subtree chunk count: 2 (both from a.rs; b.rs has none). A regression that lost the
        // per-file chunk count would report 0 here.
        let root = &json.as_array().unwrap()[0];
        assert_eq!(root["path"], "/", "got: {json}");
        assert_eq!(root["size"], 2, "subtree chunk count, got: {json}");
        assert_eq!(root["file_count"], 2, "got: {json}");
    }

    // ── WS8 additions: ask scope/agentic/empty, export empty/depth, stats summaries,
    //    review batch, and the new /api/impact telemetry endpoint ────────────────────

    /// POST `uri` with a JSON body through the real router; return (status, JSON body).
    async fn post_json(
        app: Router,
        uri: &str,
        body: serde_json::Value,
    ) -> (StatusCode, serde_json::Value) {
        let resp = app
            .oneshot(
                Request::builder()
                    .method("POST")
                    .header("origin", "http://localhost:7620")
                    .uri(uri)
                    .header("content-type", "application/json")
                    .body(Body::from(serde_json::to_vec(&body).unwrap()))
                    .unwrap(),
            )
            .await
            .unwrap();
        let status = resp.status();
        let bytes = axum::body::to_bytes(resp.into_body(), usize::MAX)
            .await
            .unwrap();
        let json = serde_json::from_slice(&bytes).unwrap_or(serde_json::Value::Null);
        (status, json)
    }

    fn summary(
        path: &str,
        kind: &str,
        parent: Option<&str>,
        depth: i64,
    ) -> indexa_core::store::SummaryRecord {
        indexa_core::store::SummaryRecord {
            path: path.to_owned(),
            kind: kind.to_owned(),
            parent_path: parent.map(str::to_owned),
            depth,
            summary: format!("Summary of {path}."),
            summary_l0: None,
            embedding: None,
            child_count: 0,
            byte_size: 100,
            model: "test".to_owned(),
            source_hash: String::new(),
            generated_at: 0,
        }
    }

    #[tokio::test]
    async fn api_impact_empty_store_has_no_usage() {
        let app = build_router(state_with(Store::open_in_memory().unwrap()), 7620);
        let (status, json) = get_json(app, "/api/impact").await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(json["calls"], 0);
        assert!(json["by_tool"].as_array().unwrap().is_empty());
        assert!(json["by_basis"].as_array().unwrap().is_empty());
        // No usage ⇒ no savings sentence (matches UsageSummary::savings_line → None).
        assert!(json["savings_line"].is_null());
    }

    #[tokio::test]
    async fn api_impact_reports_per_tool_breakdown_most_saving_first() {
        let state = state_with_file_db("impact-per-tool", |store| {
            store
                .record_tool_usage("web", "ask", 100, 4000, None)
                .unwrap();
            store
                .record_tool_usage("mcp", "search", 50, 2000, None)
                .unwrap();
            store
                .record_tool_usage("web", "ask", 100, 4000, None)
                .unwrap();
        });
        let app = build_router(state, 7620);
        let (status, json) = get_json(app, "/api/impact").await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(json["calls"], 3);
        let by_tool = json["by_tool"].as_array().unwrap();
        assert_eq!(by_tool.len(), 2);
        // Ordered by avoided bytes desc: ask (2×3900) outranks search (1950).
        assert_eq!(by_tool[0]["tool"], "ask");
        assert_eq!(by_tool[0]["calls"], 2);
        assert!(json["savings_line"]
            .as_str()
            .unwrap()
            .contains("tokens saved"));
    }

    #[tokio::test]
    async fn api_impact_reports_per_basis_breakdown_most_saving_first() {
        // `served_basis` tags what `bytes_served` measured (surfaces disagree — see
        // store::usage); `/api/impact` must split the blended weekly aggregate by it,
        // same as it already does for `by_tool`.
        let state = state_with_file_db("impact-per-basis", |store| {
            store
                .record_tool_usage_with_basis("web", "ask", 100, 4000, None, "answer_citations")
                .unwrap();
            store
                .record_tool_usage_with_basis("cli", "search", 50, 2000, None, "rendered_response")
                .unwrap();
            store
                .record_tool_usage_with_basis("web", "ask", 100, 4000, None, "answer_citations")
                .unwrap();
            store
                .record_tool_usage("cli", "search", 10, 100, None)
                .unwrap();
        });
        let app = build_router(state, 7620);
        let (status, json) = get_json(app, "/api/impact").await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(json["calls"], 4);
        let by_basis = json["by_basis"].as_array().unwrap();
        assert_eq!(by_basis.len(), 3);
        // Ordered by avoided bytes desc: answer_citations (2×3900) outranks the rest.
        assert_eq!(by_basis[0]["basis"], "answer_citations");
        assert_eq!(by_basis[0]["calls"], 2);
        assert!(by_basis
            .iter()
            .any(|b| b["basis"] == "rendered_response" && b["calls"] == 1));
        assert!(by_basis
            .iter()
            .any(|b| b["basis"] == "unspecified" && b["calls"] == 1));
    }

    #[tokio::test]
    async fn api_ask_empty_index_answers_without_error() {
        // No chunks ⇒ the pipeline short-circuits with a graceful answer (Ok, not 500)
        // and zero sources. Exercises the buffered handler with the stub backends.
        let app = build_router(state_with(Store::open_in_memory().unwrap()), 7620);
        let (status, json) = post_json(
            app,
            "/api/ask",
            serde_json::json!({ "question": "where is auth?" }),
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        assert!(json["answer"].is_string());
        assert!(json["sources"].as_array().unwrap().is_empty());
    }

    #[tokio::test]
    async fn api_ask_accepts_scope_and_agentic_flags() {
        // The v0.27 scope seam and v0.20 agentic flag must both be accepted and reach a
        // successful (empty-index) answer rather than a deserialize/500 error.
        let app = build_router(state_with(Store::open_in_memory().unwrap()), 7620);
        let (status, json) = post_json(
            app,
            "/api/ask",
            serde_json::json!({ "question": "what is here?", "scope": "/r/sub", "agentic": true }),
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        assert!(json["answer"].is_string());
    }

    #[tokio::test]
    async fn api_ask_with_session_id_persists_turns() {
        // Conversational Ask: two POSTs with the same session_id record two turns; the
        // response echoes the id. Needs a file-backed DB so the handler's own connection
        // reopens the same database the AppState store points at.
        let db = temp_db_path("session-roundtrip");
        let store = Store::open(&db).unwrap();
        let app = || build_router(state_with_db(Store::open(&db).unwrap(), db.clone()), 7620);

        let (s1, j1) = post_json(
            app(),
            "/api/ask",
            serde_json::json!({ "question": "first?", "session_id": "sess-1" }),
        )
        .await;
        assert_eq!(s1, StatusCode::OK);
        assert_eq!(j1["session_id"], "sess-1", "response echoes the session id");

        let (s2, _j2) = post_json(
            app(),
            "/api/ask",
            serde_json::json!({ "question": "second?", "session_id": "sess-1" }),
        )
        .await;
        assert_eq!(s2, StatusCode::OK);

        let turns = store.turns_for_session("sess-1").unwrap();
        assert_eq!(turns.len(), 2, "both turns persisted under the session");
        assert_eq!(turns[0].question, "first?");
        assert_eq!(turns[1].question, "second?");
        let _ = std::fs::remove_file(&db);
    }

    #[tokio::test]
    async fn api_ask_without_session_id_creates_no_session() {
        // Backward-compat: a stateless ask records no conversation rows and echoes no id.
        let db = temp_db_path("no-session");
        let store = Store::open(&db).unwrap();
        let app = build_router(state_with_db(Store::open(&db).unwrap(), db.clone()), 7620);
        let (status, json) = post_json(
            app,
            "/api/ask",
            serde_json::json!({ "question": "stateless?" }),
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        assert!(json.get("session_id").is_none() || json["session_id"].is_null());
        assert!(store.turns_for_session("anything").unwrap().is_empty());
        let _ = std::fs::remove_file(&db);
    }

    #[tokio::test]
    async fn api_ask_flags_a_stale_source() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("widget.rs");
        std::fs::write(&file, "fn widget_gadget() {}").unwrap();
        let path = file.to_str().unwrap().to_owned();

        let db = dir.path().join("idx.db");
        {
            let mut store = Store::open(&db).unwrap();
            store
                .upsert_chunks(&[ChunkRecord {
                    entry_path: path.clone(),
                    seq: 0,
                    heading: String::new(),
                    text: "a widget gadget function".to_owned(),
                    language: None,
                    embedding: Some(vec![0.1_f32; 8]),
                    embed_model: Some("test".to_owned()),
                    content_hash: None,
                }])
                .unwrap();
        }
        let question = serde_json::json!({ "question": "widget gadget", "synthesize": false });
        for (indexed_at, model, expected_stale) in [
            (1, "test", true),
            (4102444800_i64, "test", false),
            (4102444800, "switched-model", true),
            (4102444800, "", false),
        ] {
            let store = Store::open(&db).unwrap();
            store
                .db_connection()
                .execute("UPDATE chunks SET indexed_at = ?1", [indexed_at])
                .unwrap();
            let mut state = state_with_db(store, db.clone());
            Arc::make_mut(&mut state.config).embedding.model = model.into();
            let app = build_router(state, 7620);
            let (status, json) = post_json(app.clone(), "/api/ask", question.clone()).await;
            assert_eq!(status, StatusCode::OK);
            assert_eq!(json["sources"][0]["path"], path);
            assert_eq!(
                json["sources"][0]["stale"], expected_stale,
                "{model}: {json}"
            );

            let response = app
                .oneshot(
                    Request::post("/api/ask/stream")
                        .header("origin", "http://localhost:7620")
                        .header("content-type", "application/json")
                        .body(Body::from(question.to_string()))
                        .unwrap(),
                )
                .await
                .unwrap();
            assert_eq!(response.status(), StatusCode::OK);
            let body = axum::body::to_bytes(response.into_body(), usize::MAX)
                .await
                .unwrap();
            let event = std::str::from_utf8(&body)
                .unwrap()
                .lines()
                .filter_map(|line| line.strip_prefix("data: "))
                .map(|data| serde_json::from_str::<serde_json::Value>(data).unwrap())
                .find(|event| event["type"] == "sources")
                .expect("sources event");
            assert_eq!(event["sources"][0]["path"], path);
            assert_eq!(
                event["sources"][0]["stale"], expected_stale,
                "{model}: {event}"
            );
        }
    }

    #[tokio::test]
    async fn api_export_empty_index_is_not_found() {
        let app = build_router(state_with(Store::open_in_memory().unwrap()), 7620);
        let (status, json) = get_json(app, "/api/export").await;
        assert_eq!(status, StatusCode::NOT_FOUND);
        assert!(json["error"].as_str().unwrap_or("").contains("summarize"));
    }

    #[tokio::test]
    async fn api_export_renders_seeded_summary_respecting_depth() {
        // Export reads through its own `db_path` connection, so the seed must live in a file.
        let state = state_with_file_db("export-depth", |store| {
            store
                .upsert_entries(&[
                    entry("/r", EntryKind::Dir),
                    entry("/r/a.rs", EntryKind::File),
                ])
                .unwrap();
            store
                .upsert_summary(&summary("/r", "dir", None, 0))
                .unwrap();
            store
                .upsert_summary(&summary("/r/a.rs", "file", Some("/r"), 1))
                .unwrap();
        });
        let app = build_router(state, 7620);
        // depth=0 ⇒ root summary only; format defaults to XML.
        let resp = app
            .oneshot(
                Request::builder()
                    .uri("/api/export?path=/r&depth=0")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::OK);
        let ct = resp
            .headers()
            .get("content-type")
            .unwrap()
            .to_str()
            .unwrap()
            .to_owned();
        assert!(ct.contains("xml"), "default export format is XML, got {ct}");
        let bytes = axum::body::to_bytes(resp.into_body(), usize::MAX)
            .await
            .unwrap();
        let body = String::from_utf8_lossy(&bytes);
        assert!(body.contains("Summary of /r"));
    }

    #[tokio::test]
    async fn api_export_does_not_hold_the_store_lock() {
        // Regression guard: `/api/export` held the shared store mutex for the whole export,
        // freezing every other handler that takes it. With the mutex held elsewhere, the export
        // must still complete (it reads on its own connection). Pre-fix this hangs until the
        // timeout below.
        let state = state_with_file_db("export-lock", |store| {
            store
                .upsert_entries(&[entry("/r", EntryKind::Dir)])
                .unwrap();
            store
                .upsert_summary(&summary("/r", "dir", None, 0))
                .unwrap();
        });
        let held = state.store.clone();
        let _guard = held.lock().await;
        let app = build_router(state, 7620);
        let resp = tokio::time::timeout(
            std::time::Duration::from_secs(5),
            app.oneshot(
                Request::builder()
                    .uri("/api/export?path=/r&format=md")
                    .body(Body::empty())
                    .unwrap(),
            ),
        )
        .await
        .expect("export must not wait on the shared store mutex")
        .unwrap();
        assert_eq!(resp.status(), StatusCode::OK);
        let bytes = axum::body::to_bytes(resp.into_body(), usize::MAX)
            .await
            .unwrap();
        assert!(String::from_utf8_lossy(&bytes).contains("Summary of /r"));
    }

    #[tokio::test]
    async fn api_stats_counts_summaries() {
        let state = state_with_file_db("stats-summaries", |store| {
            store
                .upsert_summary(&summary("/r", "dir", None, 0))
                .unwrap();
        });
        let app = build_router(state, 7620);
        let (status, json) = get_json(app, "/api/stats").await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(json["summaries"], 1);
    }

    #[tokio::test]
    async fn api_health_reports_thin_context_and_summaries() {
        let state = state_with_file_db("health-thin-context", |store| {
            store
                .upsert_entries(&[entry("/r", EntryKind::Dir)])
                .unwrap();
            store
                .upsert_chunks(&[chunk("/r/a.rs", 0, "fn main() {}")])
                .unwrap();
        });
        let app = build_router(state, 7620);
        let (status, json) = get_json(app, "/api/health").await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(json["summaries"], 0);
        assert_eq!(json["chunks"], 1);
        assert_eq!(json["thin_context"], true);
        assert!(json.get("stale").is_some());
    }

    #[tokio::test]
    async fn api_projects_returns_top_apps_with_coverage() {
        use indexa_core::store::DetectedApp;
        // File-backed, not in-memory: api_projects (M4) opens its own fresh connection to
        // state.db_path instead of locking the shared store, so the handler's connection
        // must reopen the SAME database this setup writes into (:memory: would not).
        let db = temp_db_path("projects-coverage");
        let mut store = Store::open(&db).unwrap();
        store
            .upsert_entries(&[
                entry("/dev/indexa", EntryKind::Dir),
                entry("/dev/indexa/a.rs", EntryKind::File),
                entry("/dev/other", EntryKind::Dir),
            ])
            .unwrap();
        store
            .upsert_chunks(&[chunk("/dev/indexa/a.rs", 0, "fn main() {}")])
            .unwrap();
        store
            .replace_apps_for_dir(
                "/dev/indexa",
                &[DetectedApp {
                    path: "/dev/indexa".into(),
                    app_kind: "rust_crate".into(),
                    app_name: "Rust crate".into(),
                    family: "code".into(),
                    specificity: 10,
                    is_primary: true,
                    markers_json: "[]".into(),
                    source: "builtin".into(),
                    detected_at: 0,
                }],
            )
            .unwrap();
        store
            .replace_apps_for_dir(
                "/dev/indexa/crates/core",
                &[DetectedApp {
                    path: "/dev/indexa/crates/core".into(),
                    app_kind: "rust_crate".into(),
                    app_name: "Rust crate".into(),
                    family: "code".into(),
                    specificity: 10,
                    is_primary: true,
                    markers_json: "[]".into(),
                    source: "builtin".into(),
                    detected_at: 0,
                }],
            )
            .unwrap();
        store
            .upsert_summary(&summary("/dev/indexa", "dir", Some("/dev"), 1))
            .unwrap();
        let app = build_router(state_with_db(store, db.clone()), 7620);
        let (status, json) = get_json(app, "/api/projects?path=/dev").await;
        assert_eq!(status, StatusCode::OK);
        let rows = json.as_array().expect("projects is an array");
        assert_eq!(rows.len(), 1, "nested crate must be collapsed: {json}");
        assert_eq!(rows[0]["path"], "/dev/indexa");
        assert_eq!(rows[0]["has_summary"], true);
        assert_eq!(rows[0]["chunk_count"], 1);
        assert_eq!(rows[0]["app_name"], "Rust crate");
        let _ = std::fs::remove_file(&db);
    }

    #[tokio::test]
    async fn api_review_answer_batch_answers_all_under_prefix() {
        let mut store = Store::open_in_memory().unwrap();
        let mk = |subject: &str, hash: &str| indexa_core::store::NewDecision {
            decision_type: "classification".to_owned(),
            subject: subject.to_owned(),
            params: serde_json::json!({"category": "code", "confidence": 0.7}),
            options: serde_json::json!(["work", "code", "ignore"]),
            auto_value: Some("code".to_owned()),
            confidence: Some(0.7),
            evidence_hash: hash.to_owned(),
            priority: 50,
            paths: vec![subject.to_owned()],
        };
        store.record_decision(mk("/r/a", "h1")).unwrap().unwrap();
        store.record_decision(mk("/r/b", "h2")).unwrap().unwrap();
        let state = state_with(store);
        let app = build_router(state.clone(), 7620);

        // "work" is a batch-safe classification category (batch_answer_refusal allows it).
        let (status, json) = post_json(
            app,
            "/api/review/answer-batch",
            serde_json::json!({ "type": "classification", "under": "/r", "chosen": "work" }),
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(json["answered"], 2);
        assert_eq!(json["applied"], 2);
        {
            let store = state.store.lock().await;
            assert_eq!(store.open_decision_count().unwrap(), 0);
            assert_eq!(
                store.classification_for("/r/a").unwrap().unwrap().category,
                "work"
            );
        }
    }

    #[tokio::test]
    async fn api_review_answer_batch_rejects_unsafe_choice() {
        // A canonical-pick answer is per-cluster, never batch-safe — the handler must 400
        // before touching the store (shares batch_answer_refusal with the CLI).
        let app = build_router(state_with(Store::open_in_memory().unwrap()), 7620);
        let (status, _json) = post_json(
            app,
            "/api/review/answer-batch",
            serde_json::json!({ "type": "duplicate", "under": "/r", "chosen": "keep_this_one" }),
        )
        .await;
        assert_eq!(status, StatusCode::BAD_REQUEST);
    }

    #[test]
    fn update_progress_serializes_phase_title_and_bytes() {
        let p = UpdateProgress::downloading("Indexa 9.9.9", 12, Some(34));
        let v = serde_json::to_value(&p).unwrap();
        assert_eq!(v["phase"], "downloading");
        assert_eq!(v["title"], "Indexa 9.9.9");
        assert_eq!(v["downloaded"], 12);
        assert_eq!(v["total"], 34);
        // The v0.34 changelog fields are null except on the `available` phase.
        assert_eq!(v["notes"], serde_json::Value::Null);
        assert_eq!(v["version"], serde_json::Value::Null);

        let e = UpdateProgress::error("X", "boom");
        let ev = serde_json::to_value(&e).unwrap();
        assert_eq!(ev["phase"], "error");
        assert_eq!(ev["error"], "boom");

        // `available` carries the full changelog + version for the in-app modal.
        let a = UpdateProgress::available("0.34.0", Some("- New update window".to_owned()));
        let av = serde_json::to_value(&a).unwrap();
        assert_eq!(av["phase"], "available");
        assert_eq!(av["version"], "0.34.0");
        assert_eq!(av["notes"], "- New update window");
        assert_eq!(av["title"], "Indexa 0.34.0");
    }

    #[tokio::test]
    async fn api_file_serves_text_within_roots_and_blocks_outside() {
        // A real temp file inside an indexed root must be previewable; a real file outside any
        // indexed root must be refused (path-confinement, mirroring MCP read_file).
        let base = std::env::temp_dir().canonicalize().unwrap();
        let pid = std::process::id();
        let root = base.join(format!("indexa_fp_root_{pid}"));
        let outside = base.join(format!("indexa_fp_out_{pid}"));
        std::fs::create_dir_all(&root).unwrap();
        std::fs::create_dir_all(&outside).unwrap();
        let infile = root.join("a.rs");
        std::fs::write(&infile, "fn main() { let x = 1; }\n").unwrap();
        let outfile = outside.join("b.rs");
        std::fs::write(&outfile, "secret\n").unwrap();

        // File preview opens its own SQLite connection in spawn_blocking, so seed a real DB
        // file just like the production handler does.
        let state = state_with_file_db("file-preview-roots", |store| {
            store
                .upsert_entries(&[
                    entry(root.to_str().unwrap(), EntryKind::Dir),
                    entry(infile.to_str().unwrap(), EntryKind::File),
                ])
                .unwrap();
        });

        let (status, json) = get_json(
            build_router(state.clone(), 7620),
            &format!("/api/file?path={}", infile.display()),
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(json["language"], "rust");
        assert_eq!(json["binary"], false);
        assert!(json["content"].as_str().unwrap().contains("fn main"));

        let (status_out, _json) = get_json(
            build_router(state, 7620),
            &format!("/api/file?path={}", outfile.display()),
        )
        .await;
        assert_eq!(status_out, StatusCode::FORBIDDEN);

        let _ = std::fs::remove_dir_all(&root);
        let _ = std::fs::remove_dir_all(&outside);
    }

    #[tokio::test]
    async fn job_and_watch_paths_are_confined_to_indexed_roots() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().join("indexed");
        let outside = temp.path().join("outside");
        std::fs::create_dir_all(&root).unwrap();
        std::fs::create_dir_all(&outside).unwrap();
        let mut store = Store::open_in_memory().unwrap();
        store
            .upsert_entries(&[entry(root.to_str().unwrap(), EntryKind::Dir)])
            .unwrap();
        let child = root.join("child");
        std::fs::create_dir(&child).unwrap();
        let app = build_router(state_with(store), 7620);

        async fn post_status(app: Router, uri: &str) -> StatusCode {
            app.oneshot(
                Request::builder()
                    .method("POST")
                    .header("origin", "http://localhost:7620")
                    .uri(uri)
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap()
            .status()
        }

        let (inside_status, _) = get_json(
            app.clone(),
            &format!("/api/jobs/estimate?path={}", child.display()),
        )
        .await;
        assert_eq!(
            inside_status,
            StatusCode::OK,
            "indexed-root descendants remain usable"
        );

        let outside_uri = format!("/api/jobs/scan?path={}", outside.display());
        assert_eq!(
            post_status(app.clone(), &outside_uri).await,
            StatusCode::FORBIDDEN,
            "an unindexed path must not start a job"
        );
        let traversal = root.join("..").join("outside");
        let traversal_uri = format!("/api/jobs/deep?path={}", traversal.display());
        assert_eq!(
            post_status(app.clone(), &traversal_uri).await,
            StatusCode::FORBIDDEN,
            ".. must be checked after canonicalization"
        );

        #[cfg(unix)]
        {
            let escape = root.join("escape");
            std::os::unix::fs::symlink(&outside, &escape).unwrap();
            let watch_uri = format!("/api/watch/start?path={}", escape.display());
            assert_eq!(
                post_status(app, &watch_uri).await,
                StatusCode::FORBIDDEN,
                "a symlink that leaves the indexed root must not start a watcher"
            );
        }
    }

    #[tokio::test]
    async fn build_router_enforces_origin_guard_including_invalid_utf8() {
        use axum::http::HeaderValue;

        let app = build_router(state_with(Store::open_in_memory().unwrap()), 7620);
        let invalid = HeaderValue::from_bytes(&[0xff]).unwrap();
        let denied = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/update/control")
                    .header("host", "localhost:7620")
                    .header("origin", invalid)
                    .header("referer", "http://localhost:7620/")
                    .body(Body::from("{}"))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(denied.status(), StatusCode::FORBIDDEN);
        let denied_body = axum::body::to_bytes(denied.into_body(), usize::MAX)
            .await
            .unwrap();
        assert!(String::from_utf8_lossy(&denied_body).contains("cross-origin state-changing"));

        let same_origin = app
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/update/control")
                    .header("host", "localhost:7620")
                    .header("origin", "http://localhost:7620")
                    .header("content-type", "application/json")
                    .body(Body::from(r#"{"action":"start"}"#))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(same_origin.status(), StatusCode::FORBIDDEN);
        let body = axum::body::to_bytes(same_origin.into_body(), usize::MAX)
            .await
            .unwrap();
        assert!(String::from_utf8_lossy(&body).contains("only available inside the desktop app"));
    }

    #[tokio::test]
    async fn build_router_enforces_host_fetch_metadata_and_mutation_origin() {
        let app = build_router(state_with(Store::open_in_memory().unwrap()), 7620);
        let get = |host: &str, site: Option<&str>| {
            let mut request = Request::builder().uri("/api/stats").header("host", host);
            if let Some(site) = site {
                request = request.header("sec-fetch-site", site);
            }
            request.body(Body::empty()).unwrap()
        };
        for request in [
            get("rebound.attacker.test", Some("same-origin")),
            get("localhost:7620", Some("cross-site")),
        ] {
            assert_eq!(
                app.clone().oneshot(request).await.unwrap().status(),
                StatusCode::FORBIDDEN
            );
        }
        assert_eq!(
            app.clone()
                .oneshot(get("localhost:7620", Some("same-origin")))
                .await
                .unwrap()
                .status(),
            StatusCode::OK
        );

        let no_origin = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/update/control")
                    .header("host", "localhost:7620")
                    .body(Body::from(r#"{"action":"start"}"#))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(no_origin.status(), StatusCode::FORBIDDEN);
        let cross_origin = app
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/update/control")
                    .header("host", "localhost:7620")
                    .header("origin", "http://attacker.test")
                    .body(Body::from(r#"{"action":"start"}"#))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(cross_origin.status(), StatusCode::FORBIDDEN);
    }

    #[test]
    fn ipv6_bind_addresses_are_bracketed_for_binding_and_urls() {
        assert_eq!(bind_address("::", 7620), "[::]:7620");
        assert_eq!(bind_address("[2001:db8::1]", 7620), "[2001:db8::1]:7620");
        assert_eq!(bind_address("0.0.0.0", 7620), "0.0.0.0:7620");
        assert!("http://[::]:7620".parse::<axum::http::Uri>().is_ok());
        let url = format!(
            "http://{}",
            std::net::SocketAddr::new("2001:db8::1".parse().unwrap(), 7620)
        );
        assert_eq!(url, "http://[2001:db8::1]:7620");
    }

    #[tokio::test]
    async fn ipv6_wildcard_address_is_accepted_by_tokio_listener() {
        let listener = bind_listener("::", 0)
            .await
            .expect("the IPv6-only wildcard address must bind");
        let address = listener.local_addr().unwrap();
        assert!(address.ip().is_ipv6());
        assert!(address.ip().is_unspecified());
        assert!(
            matches!(
                tokio::time::timeout(
                    std::time::Duration::from_millis(200),
                    tokio::net::TcpStream::connect((std::net::Ipv4Addr::LOCALHOST, address.port()))
                )
                .await,
                Err(_) | Ok(Err(_))
            ),
            "an IPv6-only wildcard listener must refuse IPv4 connections"
        );
    }

    #[tokio::test]
    async fn api_inspect_reports_facts_or_404() {
        let state = state_with_file_db("inspect-facts", |store| {
            store
                .upsert_entries(&[entry("/r/a.rs", EntryKind::File)])
                .unwrap();
            store
                .upsert_chunks(&[chunk("/r/a.rs", 0, "fn main() {}")])
                .unwrap();
        });
        let app = build_router(state, 7620);

        let (status, json) = get_json(app.clone(), "/api/inspect?path=/r/a.rs").await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(json["kind"], "file");
        assert_eq!(json["chunk_count"], 1);
        assert_eq!(json["has_summary"], false);

        let (status_missing, _json) = get_json(app, "/api/inspect?path=/r/nope.rs").await;
        assert_eq!(status_missing, StatusCode::NOT_FOUND);
    }

    #[tokio::test]
    async fn api_ask_explain_returns_stage_shaped_json() {
        // Smoke: the explain endpoint is wired and returns the trace shape. (The handler opens its
        // own db from db_path = ":memory:" → empty, so stages have no hits, but the shape is fixed.)
        let app = build_router(state_with(Store::open_in_memory().unwrap()), 7620);
        let (status, json) = post_json(
            app,
            "/api/ask/explain",
            serde_json::json!({ "question": "where is auth?" }),
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        assert!(json["stages"].is_array(), "stages array present");
        assert!(json["mode"].is_string(), "mode present");
    }

    #[tokio::test]
    async fn update_control_is_desktop_gated() {
        // Outside the desktop app (INDEXA_DESKTOP unset — the test default), the control endpoint
        // refuses with 403: there's no updater task listening under plain `indexa serve`.
        let app = build_router(state_with(Store::open_in_memory().unwrap()), 7620);
        let (status, _json) = post_json(
            app,
            "/api/update/control",
            serde_json::json!({ "action": "start" }),
        )
        .await;
        assert_eq!(status, StatusCode::FORBIDDEN);
    }

    #[tokio::test]
    async fn update_progress_stream_emits_reported_value() {
        use futures_util::StreamExt;

        // Publish BEFORE subscribing — WatchStream yields the latest value to a new subscriber,
        // so the first SSE frame carries it (no startup gap).
        report_update_progress(UpdateProgress::downloading("Indexa test", 50, Some(100)));
        let app = build_router(state_with(Store::open_in_memory().unwrap()), 7620);
        let resp = app
            .oneshot(
                Request::builder()
                    .uri("/api/update/progress/stream")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::OK);
        let ct = resp
            .headers()
            .get("content-type")
            .and_then(|v| v.to_str().ok())
            .unwrap_or_default()
            .to_owned();
        assert!(ct.starts_with("text/event-stream"), "content-type was {ct}");

        let mut stream = resp.into_body().into_data_stream();
        let first = stream.next().await.expect("an SSE frame").unwrap();
        let text = String::from_utf8_lossy(&first);
        assert!(text.contains("\"phase\":\"downloading\""), "frame: {text}");
        assert!(text.contains("\"downloaded\":50"), "frame: {text}");

        // Reset the process-global channel so it doesn't leak a stale value to other tests.
        report_update_progress(UpdateProgress::idle());
    }

    // ── /api/file guards: indexed-only, no secret files, redaction, bounded reads ──────────────

    /// A router over an index whose root `root` is a Dir entry and whose File entries are `files`.
    fn preview_router(root: &std::path::Path, files: &[&std::path::Path]) -> Router {
        static NEXT_PREVIEW_DB: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        let tag = format!(
            "preview-router-{}",
            NEXT_PREVIEW_DB.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
        );
        let mut entries = vec![entry(root.to_str().unwrap(), EntryKind::Dir)];
        entries.extend(
            files
                .iter()
                .map(|f| entry(f.to_str().unwrap(), EntryKind::File)),
        );
        build_router(
            state_with_file_db(&tag, |store| {
                store.upsert_entries(&entries).unwrap();
            }),
            7620,
        )
    }

    fn file_uri(p: &std::path::Path) -> String {
        // Temp paths need no escaping; the existing preview test passes them raw too.
        format!("/api/file?path={}", p.display())
    }

    #[tokio::test]
    async fn api_file_refuses_unindexed_and_secret_files() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        let notes = root.join("notes.md");
        std::fs::write(&notes, "# notes\nplain text\n").unwrap();
        // Under the root on disk, but never indexed.
        let stray = root.join("stray.txt");
        std::fs::write(&stray, "not in the index\n").unwrap();
        // Secret files: scan records them as entries, but their contents must never be served.
        let env = root.join(".env");
        std::fs::write(&env, "PLACEHOLDER=not-a-real-value\n").unwrap();
        let pem = root.join("deploy.pem");
        std::fs::write(&pem, "placeholder\n").unwrap();
        let app = preview_router(&root, &[&notes, &env, &pem]);

        let (status, json) = get_json(app.clone(), &file_uri(&notes)).await;
        assert_eq!(status, StatusCode::OK);
        assert!(json["content"].as_str().unwrap().contains("plain text"));

        let (status, json) = get_json(app.clone(), &file_uri(&stray)).await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{json}");
        assert!(json.to_string().contains("not an indexed file"), "{json}");
        for secret in [&env, &pem] {
            let (status, json) = get_json(app.clone(), &file_uri(secret)).await;
            assert_eq!(status, StatusCode::FORBIDDEN, "{json}");
            assert!(json.to_string().contains("secret/credential"), "{json}");
            assert!(!json.to_string().contains("not-a-real-value"), "{json}");
        }
    }

    #[tokio::test]
    async fn api_file_redacts_secrets_and_refuses_private_keys() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        let cfg = root.join("settings.toml");
        std::fs::write(
            &cfg,
            "name = \"demo\"\napi_key = \"abcdefghijklmnop1234\"\n",
        )
        .unwrap();
        // `.key` is Apple Keynote to the indexer, so it isn't refused by name — but PEM
        // private-key content is refused in any file.
        let key = root.join("server.key");
        std::fs::write(
            &key,
            "-----BEGIN PRIVATE KEY-----\nplaceholder\n-----END PRIVATE KEY-----\n",
        )
        .unwrap();
        let app = preview_router(&root, &[&cfg, &key]);

        let (status, json) = get_json(app.clone(), &file_uri(&cfg)).await;
        assert_eq!(status, StatusCode::OK);
        let content = json["content"].as_str().unwrap();
        assert!(content.contains("name = \"demo\""), "{content}");
        assert!(
            !content.contains("abcdefghijklmnop1234"),
            "secret leaked: {content}"
        );
        assert!(content.contains("api_key = [REDACTED-"), "{content}");
        assert_eq!(json["redacted"], 1);

        let (status, json) = get_json(app, &file_uri(&key)).await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{json}");
        assert!(json.to_string().contains("private key"), "{json}");
    }

    #[tokio::test]
    async fn api_file_serves_one_bounded_window_of_a_huge_file() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        let big = root.join("big.log");
        let line = "a log line that repeats until the file is far larger than the preview\n";
        let size = 8 * 1024 * 1024;
        std::fs::write(&big, line.repeat(size / line.len() + 1)).unwrap();
        let app = preview_router(&root, &[&big]);

        let (status, json) = get_json(app, &file_uri(&big)).await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(json["truncated"], true);
        assert!(json["bytes_total"].as_u64().unwrap() > size as u64);
        assert!(json["content"].as_str().unwrap().len() <= 40 * 1024);
    }
}
