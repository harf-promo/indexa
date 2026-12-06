//! Configuration loader for `~/.indexa/config.toml`.
//!
//! All fields have sensible defaults — a missing or empty config file is valid.
//! Unknown keys are silently ignored (deny_unknown_fields is off) so older config
//! files stay compatible with newer binaries.

use crate::resource::ResourceProfile;
use anyhow::{Context, Result};
use directories::ProjectDirs;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

// ── Top-level config ──────────────────────────────────────────────────────────

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Config {
    pub embedding: EmbeddingConfig,
    pub chunking: ChunkingConfig,
    pub retrieval: RetrievalConfig,
    pub describer: DescriberConfig,
    pub parsers: ParsersConfig,
    /// Resource-awareness settings: memory headroom, model selection, ETA.
    pub resource: ResourceConfig,
    /// Optional cloud-provider API keys persisted to config.toml.
    #[serde(default)]
    pub api_keys: ApiKeysConfig,
    /// Model-catalog settings (optional online refresh source).
    #[serde(default)]
    pub models: ModelsConfig,
    /// Scan-time ignore settings (`.gitignore` respect + extra patterns).
    #[serde(default)]
    pub scan: ScanConfig,
    /// Decision-Ledger review settings (v0.22): when uncertainty becomes a question.
    #[serde(default)]
    pub review: ReviewConfig,
    /// Opt-in remote-source ingestion (v0.32): pull a web page / GitHub issue|PR into a pack.
    #[serde(default)]
    pub sources: SourcesConfig,
    /// MCP server settings (3.2): tool-surface profile.
    #[serde(default)]
    pub mcp: McpServerConfig,
    /// Code-graph settings (4.6): persisted architecture-map modules.
    #[serde(default)]
    pub graph: GraphConfig,
    /// Durable-memory settings: whether recorded claims are offered to `ask`, and how.
    #[serde(default)]
    pub memory: MemoryConfig,
}

/// How recorded memories participate in `ask`.
///
/// **Off by default.** Memories are claims, not indexed content — a claim entering a model's
/// prompt changes what it answers, so it must be an explicit choice rather than something that
/// starts happening after an upgrade. With `retrieval = false` the prompt is byte-identical to
/// a build without this feature (asserted by `prompt_is_byte_identical_with_memory_off`).
///
/// When on, memories are rendered as a labelled block ahead of the numbered excerpts — never
/// fused into the citation list. That separation is the point: a trust boundary cannot be drawn
/// around a claim that has already been given a citation number alongside real file content.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct MemoryConfig {
    /// Offer recorded memories to `ask` as background context. Default `false`.
    pub retrieval: bool,
    /// Share of `[retrieval] context_budget` the memory block may occupy, as a percent.
    /// Taken FROM the chunk budget, never added to it — turning memory on trades source bytes
    /// for claim bytes rather than growing the prompt.
    pub budget_pct: usize,
    /// Skip claims below this confidence.
    pub min_confidence: f32,
    /// Which kinds may be offered. Defaults to the three evidenced kinds — `inferred` and
    /// `hypothesis` are excluded, because feeding a model its own unverified guesses back as
    /// context is how a memory system starts compounding its mistakes. Opt in deliberately.
    pub include_kinds: Vec<String>,
    /// Maximum claims in the block.
    pub max_items: usize,
}

impl Default for MemoryConfig {
    fn default() -> Self {
        Self {
            retrieval: false,
            budget_pct: 15,
            min_confidence: 0.5,
            include_kinds: vec![
                "observed".to_owned(),
                "stated".to_owned(),
                "recalled".to_owned(),
            ],
            max_items: 5,
        }
    }
}

/// Settings for opt-in remote-source ingestion (`indexa pack add-url`). Off by default — fetching
/// a URL reaches the network, so it must be explicitly enabled here or via `INDEXA_REMOTE_FETCH_ALLOW=1`.
#[derive(Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct SourcesConfig {
    /// Allow `pack add-url` to fetch remote content. Also unlockable per-run with the
    /// `INDEXA_REMOTE_FETCH_ALLOW=1` environment variable.
    pub enabled: bool,
    /// HTTP timeout (seconds) for a remote fetch.
    pub timeout_secs: u64,
    /// Retry attempts on transient HTTP failures (429/5xx/timeouts).
    pub max_retries: u32,
    /// Opt-in outbound proxy (`http://` or `https://`) for generic web-page fetches. Unset (the
    /// default) keeps direct connections with the local SSRF DNS pinning. When set, the proxy
    /// resolves target hostnames, so it must block private/loopback/metadata destinations.
    /// Deliberately config-file only: no environment variable turns it on. It may carry
    /// `user:pass@` credentials, so it is never printed raw (see the `Debug` impl and
    /// [`non_default_keys`]).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub proxy_url: Option<String>,
}

impl Default for SourcesConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            timeout_secs: 30,
            max_retries: 2,
            proxy_url: None,
        }
    }
}

// Hand-written so a credentialed `proxy_url` never reaches a `{:?}` log line.
impl std::fmt::Debug for SourcesConfig {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SourcesConfig")
            .field("enabled", &self.enabled)
            .field("timeout_secs", &self.timeout_secs)
            .field("max_retries", &self.max_retries)
            .field(
                "proxy_url",
                &self.proxy_url.as_ref().map(|_| "<set, redacted>"),
            )
            .finish()
    }
}

/// MCP server settings (3.2).
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct McpServerConfig {
    /// Tool-surface profile: `"full"` (default — every tool advertised and callable) or
    /// `"core"` (a small task-focused subset — `search`/`ask`/`dependencies`/`who_calls`/
    /// `blast_radius`/`list_packs`/`search_pack`/`export_pack`/`add_note`/
    /// `list_open_decisions`; the rest un-advertised and un-callable). Cuts the per-session
    /// tool-schema token cost for subagents doing bounded work. Unrecognized values fall
    /// open to `"full"`. The `indexa mcp --tool-profile` flag overrides this per-invocation.
    pub tool_profile: String,
}

impl Default for McpServerConfig {
    fn default() -> Self {
        Self {
            tool_profile: "full".to_owned(),
        }
    }
}

/// Code-graph settings (4.6).
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct GraphConfig {
    /// Persisted architecture-map modules: cluster the code graph (Louvain, directory-prior-
    /// boosted) into named functional areas, labeled via a short local-LLM call per cluster from
    /// member L0 abstracts. Populated by `indexa graph --compute-modules`, read by `code_graph`'s
    /// `modules: true` and `indexa graph --modules`. Default false — spends local-LLM time at
    /// compute time; this flag only gates whether those read surfaces report the persisted table
    /// (empty/absent otherwise), not whether `--compute-modules` can be run manually.
    pub modules: bool,
}

// ── Review (Decision Ledger) ──────────────────────────────────────────────────

/// Knobs for the Decision Ledger's question flow. Confident auto judgments stay
/// out of the ledger entirely (anti-bloat); the caps are question-fatigue
/// controls so a whole-disk pass can never flood the inbox.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct ReviewConfig {
    /// Auto judgments with confidence below this are recorded as open questions
    /// instead of being silently applied (the band is bounded below by
    /// `decisions::detectors::UNCERTAINTY_FLOOR`).
    pub auto_record_below: f32,
    /// Detectors stop opening new questions once this many are already open.
    pub max_open: usize,
    /// Max questions a single scan/classify pass may open.
    pub max_new_per_scan: usize,
    /// Surface "which definition is authoritative?" questions for bare-name symbols
    /// defined in multiple files. OFF by default: on idiomatic codebases (Rust `new`,
    /// `default`, `parse`, `build`, …) these are near-unanswerable and flood the inbox.
    /// Opt in only with a real polyglot symbol-resolution need. (v0.39)
    pub symbol_ambiguity: bool,
}

impl Default for ReviewConfig {
    fn default() -> Self {
        Self {
            auto_record_below: 0.8,
            max_open: 50,
            max_new_per_scan: 20,
            symbol_ambiguity: false,
        }
    }
}

// ── Scan settings ─────────────────────────────────────────────────────────────

/// Controls what the directory walker skips, on top of the built-in skips for build
/// artifacts (`node_modules`, `target`, `.venv`, …) and caches/VCS internals.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct ScanConfig {
    /// Honor the scan root's `.gitignore` (its patterns, anchored at the root). Default on.
    pub respect_gitignore: bool,
    /// Extra gitignore-style patterns to skip (e.g. `["build/", "*.log", "vendor/"]`).
    pub ignore: Vec<String>,
    /// Re-index interval for `indexa worker --auto-reindex`: `"off"` (default), a duration
    /// like `"7d"` / `"30d"` / `"12h"` (a one-shot pre-drain staleness check), or `"git-poll"`
    /// (3.3 — continuously watch each indexed git root's HEAD/working-tree state at an
    /// adaptive interval and re-index on change; non-git roots fall back to the interval
    /// check). The `--auto-reindex` flag must still be passed to activate any of these (so an
    /// expensive rebuild never starts implicitly).
    pub auto_reindex: String,
    /// Descend into sensitive credential directories (`.ssh`, `.gnupg`, `.aws`, browser profiles,
    /// macOS Keychains, password managers). Defaults to `false` — these are never walked unless
    /// explicitly opted in via `[scan] include_sensitive = true` or `--include-sensitive`.
    pub include_sensitive: bool,
    /// Redact obvious secrets (API keys, tokens, PEM private-key blocks) from chunk text at
    /// index time. Defaults to `true`. A second protection layer on top of the sensitive-path
    /// deny list — covers secrets accidentally committed to otherwise-included source trees.
    pub redact_at_index: bool,
    /// Skip binary files (NUL-sniffed) from content parsing during `deep`. Defaults to `false`
    /// so ordinary repo scans stay metadata-only (fast); enable for whole-computer indexing so
    /// executables/images/DB blobs aren't opened and parsed. The entry is still recorded either
    /// way — this only stops the deep phase from parsing flagged binaries.
    pub skip_binary: bool,
    /// Walker worker-thread count. `None` (default) = `available_parallelism()` floored at 4 — the
    /// walk is I/O/syscall-bound, so this scales past the core count. Set a number to cap on a
    /// shared host (leave cores for other tenants) or raise it on a fast local NVMe machine.
    pub threads: Option<usize>,
    /// Honor `.indexaignore` files (highest-precedence ignore layer, above `.gitignore`/`.ignore`,
    /// supports `!` re-includes) during the walk. Default on; set `false` to disable entirely.
    pub custom_ignore: bool,
}

impl Default for ScanConfig {
    fn default() -> Self {
        Self {
            respect_gitignore: true,
            ignore: Vec::new(),
            auto_reindex: "off".to_owned(),
            include_sensitive: false,
            redact_at_index: true,
            skip_binary: false,
            threads: None,
            custom_ignore: true,
        }
    }
}

/// Parse an auto-reindex interval string (`"7d"`, `"30d"`, `"12h"`, `"90m"`, `"3600s"`) to
/// seconds. `"off"`, empty, or `"0"` → `None` (disabled). An unrecognized unit/number → `None`.
pub fn parse_reindex_interval(s: &str) -> Option<u64> {
    let s = s.trim();
    if s.is_empty() || s.eq_ignore_ascii_case("off") || s == "0" {
        return None;
    }
    // Split off the last *char*, not the last byte: `split_at(len-1)` panics when the
    // string ends in a multibyte char (e.g. "7°"), and `s` can be user-controlled
    // (config TOML, `--changed-since`, the web `?changed_since=` query param) — this
    // path must fail open / return a clean error, never panic.
    let unit = s.chars().last()?;
    let num = &s[..s.len() - unit.len_utf8()];
    let n: u64 = num.parse().ok()?;
    let mult = match unit {
        's' => 1,
        'm' => 60,
        'h' => 3600,
        'd' => 86_400,
        _ => return None,
    };
    n.checked_mul(mult).filter(|&v| v > 0)
}

// ── Model catalog ───────────────────────────────────────────────────────────

/// Settings for the local-model catalog.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct ModelsConfig {
    /// Optional URL to a JSON array of catalog entries used by
    /// `POST /api/models/catalog/refresh`. When unset, the refresh endpoint is a
    /// no-op and the bundled curated catalog is served. The fetch fails open:
    /// any error leaves the bundled/prior catalog in place.
    pub catalog_url: Option<String>,
}

// ── API keys ──────────────────────────────────────────────────────────────────

/// Optional cloud-provider API keys stored in config.toml.
/// These are used as fallback when the corresponding environment variables
/// (`OPENAI_API_KEY`, `ANTHROPIC_API_KEY`, `GOOGLE_API_KEY`, `CEREBRAS_API_KEY`) are not set.
/// Keys are stored at rest — ensure config.toml has 0600 permissions.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct ApiKeysConfig {
    pub openai: Option<String>,
    pub anthropic: Option<String>,
    pub google: Option<String>,
    /// Cerebras Inference (opt-in, throughput-bound background jobs only — see
    /// `docs/config.md`'s provider table). Fallback for `CEREBRAS_API_KEY`.
    pub cerebras: Option<String>,
}

impl ApiKeysConfig {
    /// True if any provider key is set to a non-empty value — i.e. this config actually
    /// holds something sensitive that permission hardening should protect. An absent or
    /// blank `[api_keys]` section (the common case) returns `false`, so permission checks
    /// that gate on this never warn/tighten a config with nothing worth protecting.
    pub fn has_any(&self) -> bool {
        [&self.openai, &self.anthropic, &self.google, &self.cerebras]
            .into_iter()
            .any(|k| k.as_deref().is_some_and(|s| !s.is_empty()))
    }
}

// ── Embedding ─────────────────────────────────────────────────────────────────

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct EmbeddingConfig {
    /// Provider: "ollama" | "openai" | "anthropic" | "llamacpp"
    pub provider: String,
    /// Model name (provider-specific).
    pub model: String,
    /// Embedding dimension. Must match the model's output.
    pub dim: usize,
    /// Base URL for the provider's API.
    pub base_url: String,
}

impl Default for EmbeddingConfig {
    fn default() -> Self {
        Self {
            provider: "ollama".into(),
            model: "nomic-embed-text".into(),
            dim: 768,
            base_url: "http://localhost:11434".into(),
        }
    }
}

// ── Chunking ──────────────────────────────────────────────────────────────────

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "lowercase")]
pub enum ChunkStrategy {
    /// Respect document structure (headings, AST nodes). Falls back to fixed.
    #[default]
    Structure,
    /// Fixed-size windows with overlap.
    Fixed,
    /// Split on sentence/paragraph boundaries (future).
    Recursive,
    /// Embed full doc, window embeddings (future — late chunking).
    Semantic,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct ChunkingConfig {
    pub strategy: ChunkStrategy,
    /// Target words per chunk (approximate for structure mode).
    pub size: usize,
    /// Words of overlap between consecutive fixed-size chunks.
    pub overlap: usize,
}

impl Default for ChunkingConfig {
    fn default() -> Self {
        Self {
            strategy: ChunkStrategy::Structure,
            size: 800,
            overlap: 100,
        }
    }
}

// ── Retrieval ─────────────────────────────────────────────────────────────────

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "lowercase")]
pub enum HybridMode {
    /// Reciprocal Rank Fusion (default).
    #[default]
    Rrf,
    /// Sparse results only (BM25/FTS5).
    Sparse,
    /// Dense results only (cosine similarity).
    Dense,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct RetrievalConfig {
    pub hybrid: HybridMode,
    /// RRF rank constant k (60 is the standard default).
    pub rrf_k: usize,
    /// Number of results to retrieve before reranking.
    pub top_k: usize,
    /// Rerank retrieved hits before synthesis (default on). With the default
    /// `"llm"` backend this reuses the already-loaded generation model — no
    /// extra dependency or download — and fails open. See `rerank_backend` for
    /// the higher-quality (opt-in) cross-encoder.
    pub rerank: bool,
    /// Weight of summary hits relative to chunk hits in RRF fusion (0.0 = disabled).
    pub summary_weight: f32,
    /// Depth-boost coefficient α: parent summaries score 1 + α*(max_depth - depth) higher.
    pub summary_depth_alpha: f32,
    /// Max characters of retrieved context packed into the answer-synthesis prompt.
    pub context_budget: usize,
    /// Use an in-memory HNSW (ANN) index for dense retrieval instead of a brute-force cosine
    /// scan. **On by default** — but only takes effect in a long-lived process (the web server
    /// and the MCP server, which cache the index) and above `ann_min_chunks`; below that, and for
    /// scoped queries, dense retrieval falls back to the exact brute-force scan. A one-shot CLI
    /// `ask` never builds the index (it would pay the full build cost for a single query). ANN is
    /// approximate but recall is high; set to `false` to force exact brute-force everywhere.
    pub ann: bool,
    /// Minimum chunk count before the ANN index is built/used (below this, brute-force is
    /// faster than building an index). Only consulted when `ann` is true.
    pub ann_min_chunks: usize,
    /// Apply importance weights (v0.8) as a multiplicative boost after RRF fusion.
    /// Weights are stored per-file/dir/category in the `importance_weights` table.
    pub use_weights: bool,
    /// Default the agentic multi-hop `ask` on (opt-in; `--agentic` / MCP `agentic`
    /// override per call). Off by default — agentic does a few extra LLM calls.
    pub agentic: bool,
    /// Max retrieval hops when agentic `ask` is used (clamped to 1..=5).
    pub agentic_max_steps: usize,
    /// Boost recently-modified files in retrieval (v0.31) — the positive twin of the archive
    /// penalty (fresh work outranks stale at comparable relevance). Off by default so it never
    /// silently re-ranks; uses filesystem mtime, not git.
    pub recency_boost: bool,
    /// Recency window in days for `recency_boost` (files older than this stay neutral).
    pub recency_days: i64,
    /// MMR (Maximal Marginal Relevance) lambda for retrieval diversity (v0.42).
    ///
    /// Controls the trade-off between relevance and diversity when re-ranking
    /// retrieved chunks before synthesis:
    /// - `1.0` — pure relevance (MMR disabled; identical to no-MMR behaviour).
    /// - `0.5` — balanced (default): similar to the top hit are demoted,
    ///   promoting diverse coverage of the question.
    /// - `0.0` — maximum diversity: every chunk selected maximises distance from
    ///   previously selected ones (ignores relevance entirely).
    ///
    /// MMR only runs when embeddings are available (dense or RRF mode) and
    /// `mmr_lambda < 1.0`; it fails open — any error fetching embeddings leaves
    /// the original rank order unchanged.
    ///
    /// TOML: `[retrieval] mmr_lambda = 0.3`
    pub mmr_lambda: f32,
    /// Backend used for cross-encoder reranking when `rerank = true` (v0.43).
    ///
    /// - `"llm"` (default): listwise rerank via the local generation model (no extra dep).
    /// - `"cross-encoder"`: pointwise rerank via a local DeBERTa-v2 model downloaded from
    ///   HuggingFace on first use and cached in `~/.cache/huggingface/hub/`. Model:
    ///   `mixedbread-ai/mxbai-rerank-xsmall-v1` (~85 MB, Apache-2.0, CPU-only).
    ///   Falls back to `"llm"` if the model can't be loaded.
    ///
    /// TOML: `[retrieval] rerank_backend = "cross-encoder"`
    pub rerank_backend: String,
    /// HuggingFace model for the `"cross-encoder"` rerank backend (v0.77). All three
    /// options share the same DeBERTa-v2 architecture, so they are drop-in — larger =
    /// higher quality, larger download:
    /// - `mixedbread-ai/mxbai-rerank-xsmall-v1` (default, ~85 MB) — the fast baseline.
    /// - `mixedbread-ai/mxbai-rerank-base-v1` (~370 MB) — stronger.
    /// - `mixedbread-ai/mxbai-rerank-large-v1` (~870 MB) — strongest.
    ///
    /// Ignored unless `rerank_backend = "cross-encoder"`. Loading failure falls open to
    /// `"llm"`. (The mxbai-rerank-**v2** family is Qwen-decoder-based and does NOT load
    /// through the DeBERTa path — not supported here.)
    ///
    /// TOML: `[retrieval] rerank_model = "mixedbread-ai/mxbai-rerank-base-v1"`
    pub rerank_model: String,
    /// Path segments that mark content as historical/superseded (matched case-insensitively
    /// and segment-bounded). Hits under such a path are down-weighted by `archive_penalty`
    /// (v0.29). Extend it (`legacy`/`attic`/`backup`) to suit your tree, or set it to an empty
    /// list to disable the archive penalty entirely.
    pub archive_segments: Vec<String>,
    /// Multiplicative penalty applied to hits whose path contains an `archive_segments`
    /// segment (v0.29). The default `0.15` keeps such hits retrievable (and explicitly
    /// scopeable) while letting current docs outrank them; `0.0` disables the penalty.
    pub archive_penalty: f64,
    /// GraphRAG-lite (v0.69): on a **broad, unscoped** question, the max chunks one file may
    /// contribute to the retrieved pool before other files get a turn — so one chunk-dense file
    /// can't monopolise the answer's context, giving thematic questions balanced multi-file
    /// coverage. `0` (default) disables it. Only applied when the question reads as broad/thematic
    /// AND no `scope` is set; focused and scoped `ask`s are unaffected. A small value (2–3) is
    /// typical. The reorder never drops a hit — it just defers a file's overflow chunks.
    pub broad_per_file_cap: usize,
    /// GraphRAG "Approach C" (v0.70): on a **broad, unscoped** question, group the retrieved hits
    /// into semantic clusters and hand the synthesizer topic-grouped context (with `graphrag_summarize`,
    /// a one-line theme per cluster) for a more coherent multi-faceted answer. `false` (default) ⇒
    /// today's flat packing, byte-identical. Only applied when the question reads as broad/thematic
    /// AND no `scope` is set. Restructures only the synthesis context — retrieval ranking is untouched.
    #[serde(default)]
    pub graphrag_clusters: bool,
    /// Max clusters when `graphrag_clusters` is on (also caps the per-cluster summarization calls).
    #[serde(default = "default_graphrag_max_clusters")]
    pub graphrag_max_clusters: usize,
    /// Cosine-similarity threshold for joining a hit to an existing cluster (`graphrag_clusters`).
    #[serde(default = "default_graphrag_cluster_sim")]
    pub graphrag_cluster_sim: f32,
    /// When `graphrag_clusters` is on, also summarize each multi-member cluster into a one-line theme
    /// with one extra local LLM call (≤ `graphrag_max_clusters` calls; fail-open). Separate sub-flag
    /// so clustering can be used without the added latency. `false` by default.
    #[serde(default)]
    pub graphrag_summarize: bool,
    /// Annotate cited files whose on-disk mtime is newer than what's indexed (1.2) —
    /// "(stale: modified since indexed)" per source, plus a footer summary. Annotation-only:
    /// never changes retrieval scores or which chunks are cited, so it needs no eval gate.
    /// `true` by default; set `false` to disable the extra per-citation `fs::metadata` check.
    #[serde(default = "default_true")]
    pub staleness_flags: bool,
    /// Recognize `path:`/`ext:` predicates in free-text `search`/`ask` queries (1.8) — e.g.
    /// `ext:md path:crates/core auth flow`. `path:` maps onto the existing scope filter;
    /// `ext:` is a post-hoc hit filter (search only). Off by default: it changes query
    /// interpretation, so it's eval-gated before flipping the default.
    #[serde(default)]
    pub query_predicates: bool,
}

fn default_true() -> bool {
    true
}

/// Default cluster cap for [`RetrievalConfig::graphrag_max_clusters`].
fn default_graphrag_max_clusters() -> usize {
    4
}

/// Default cosine threshold for [`RetrievalConfig::graphrag_cluster_sim`].
fn default_graphrag_cluster_sim() -> f32 {
    0.55
}

/// Default historical/superseded path segments (the v0.29 built-in set). Matched
/// case-insensitively and segment-bounded; drives [`RetrievalConfig::archive_segments`].
pub fn default_archive_segments() -> Vec<String> {
    ["archive", "archived", "historical", "deprecated", "old"]
        .iter()
        .map(|s| (*s).to_owned())
        .collect()
}

/// Default archive down-weighting factor (the v0.29 built-in). Drives
/// [`RetrievalConfig::archive_penalty`].
pub const DEFAULT_ARCHIVE_PENALTY: f64 = 0.15;

impl Default for RetrievalConfig {
    fn default() -> Self {
        Self {
            hybrid: HybridMode::Rrf,
            rrf_k: 60,
            top_k: 12,
            rerank: true,
            summary_weight: 0.0,
            summary_depth_alpha: 0.15,
            context_budget: 8000,
            ann: true,
            ann_min_chunks: 50_000,
            use_weights: true,
            agentic: false,
            agentic_max_steps: 3,
            recency_boost: false,
            recency_days: 90,
            mmr_lambda: 0.5,
            rerank_backend: "llm".to_string(),
            rerank_model: "mixedbread-ai/mxbai-rerank-xsmall-v1".to_string(),
            archive_segments: default_archive_segments(),
            archive_penalty: DEFAULT_ARCHIVE_PENALTY,
            broad_per_file_cap: 0,
            graphrag_clusters: false,
            graphrag_max_clusters: default_graphrag_max_clusters(),
            graphrag_cluster_sim: default_graphrag_cluster_sim(),
            graphrag_summarize: false,
            staleness_flags: true,
            query_predicates: false,
        }
    }
}

// ── Describer (answer synthesis LLM) ─────────────────────────────────────────

/// Whether to keep full chunks alongside summaries, replace them, or skip chunking.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "kebab-case")]
pub enum SummaryMode {
    /// Keep existing chunks + add summaries. Default: best answer quality.
    #[default]
    Augment,
    /// Summarize then drop chunk rows — ~10× smaller DB.
    Compress,
    /// Skip chunking entirely; file summaries only — ~100× smaller DB.
    SummariesOnly,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct DescriberConfig {
    pub provider: String,
    /// Model for Q&A answer synthesis.
    pub model: String,
    pub base_url: String,
    /// Enable Anthropic-style per-chunk contextual retrieval at index time — an LLM writes a
    /// situating blurb prepended to each chunk before embedding. Higher quality, but ~2–3× slower
    /// deep (one LLM call per chunk). See `contextual_prefix` for the free, local alternative.
    pub contextual_retrieval: bool,
    /// Enable the DETERMINISTIC contextual prefix at index time — prepend the file path, section
    /// heading, and a document-context snippet to each chunk's embed input (no LLM call, local and
    /// free). The local sibling of `contextual_retrieval`; if both are set, the LLM path wins.
    pub contextual_prefix: bool,
    /// Model for per-file summarization (smaller/faster is fine).
    pub file_model: String,
    /// Model for directory roll-up summaries (stronger model recommended).
    pub dir_model: String,
    /// Context window sent to Ollama as `num_ctx` for every summarization/Q&A call.
    /// Defaults to 4096 so the KV-cache matches what the resource budget assumes —
    /// omitting it lets Ollama load the model at its 32,768-token default and balloon
    /// the KV-cache ~8× past the budgeted footprint, driving swap blowout and freezes.
    pub num_ctx: u32,
    /// Storage mode for summaries.
    pub mode: SummaryMode,
    /// Concurrent summary worker tasks.
    pub queue_concurrency: usize,
    /// Max child summaries fed into a single directory roll-up prompt.
    pub max_children_per_summary: usize,
    /// Refinement passes when no prior summary exists (first-time build).
    pub passes_first: u32,
    /// Refinement passes when a summary row already exists (refresh).
    pub passes_refresh: u32,
    /// Hard ceiling on `--passes` flag; values above this are clamped.
    pub passes_cap: u32,
    /// Path to the `claude` CLI, used when `provider = "claude-code"` (runs
    /// summaries/answers on the user's Claude subscription instead of the metered
    /// API). Empty → resolved as "claude" on PATH.
    pub claude_bin: String,
    /// RUNTIME flag, not a config option (never read from / written to TOML):
    /// set by callers that auto-downgraded `file_model`/`dir_model` to fit the
    /// memory budget, so summary provenance records that a lighter model was
    /// substituted for the configured one.
    #[serde(skip)]
    pub model_fallback: bool,
}

impl Default for DescriberConfig {
    fn default() -> Self {
        Self {
            provider: "ollama".into(),
            model: "gemma3:12b".into(),
            base_url: "http://localhost:11434".into(),
            contextual_retrieval: false,
            contextual_prefix: false,
            file_model: "gemma3:4b".into(),
            dir_model: "gemma3:12b".into(),
            num_ctx: 4096,
            mode: SummaryMode::Augment,
            queue_concurrency: 2,
            max_children_per_summary: 30,
            passes_first: 2,
            passes_refresh: 1,
            passes_cap: 3,
            claude_bin: "claude".into(),
            model_fallback: false,
        }
    }
}

// ── Parser overrides ──────────────────────────────────────────────────────────

fn default_max_file_mb() -> u64 {
    100
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct ParsersConfig {
    pub pdf: PdfParserConfig,
    pub image: ImageParserConfig,
    pub audio: AudioParserConfig,
    pub video: VideoParserConfig,
    /// Maximum file size (MB) to attempt content parsing. Larger files are skipped to
    /// avoid reading huge files (logs, misclassified binaries) fully into memory.
    /// `0` disables the cap.
    #[serde(default = "default_max_file_mb")]
    pub max_file_mb: u64,
    /// Text-file encoding detection (1.3): `"auto"` (default) BOM-sniffs UTF-16 and transcodes
    /// it to UTF-8 (lossy — invalid sequences become U+FFFD), falling back to lossy UTF-8 for
    /// everything else — a valid-UTF-8 file decodes identically to the old strict read, so this
    /// only changes outcomes for files that previously errored/were skipped. `"utf-8"` restores
    /// the old strict behavior (errors on invalid UTF-8) for callers who want a bad file
    /// detected rather than silently patched.
    #[serde(default = "default_encoding")]
    pub encoding: String,
    /// Runtime preprocessor hooks (4.4, ripgrep `--pre` improved): an external command's
    /// stdout is indexed as text for any file matching `glob`, covering long-tail formats
    /// without shipping a parser. Config-file only — there is deliberately no MCP/web
    /// surface to add one, since this is arbitrary-command execution the user opts into via
    /// their own config file. Empty by default (no hooks configured).
    #[serde(default)]
    pub preprocessor: Vec<PreprocessorConfig>,
    /// Transparent gzip content indexing (4.5, ripgrep `-z`): index the decompressed
    /// content of standalone `.gz` files (`README.md.gz`, rotated `.log.gz`, man pages) —
    /// `.tar.gz`/`.tgz` are unaffected (always handled by the archive parser). Default
    /// `false`: without it, a `.gz` file is metadata-only, same as today.
    #[serde(default)]
    pub compressed: bool,
}

/// One `[[parsers.preprocessor]]` entry.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct PreprocessorConfig {
    /// Glob pattern (matched against the full path) selecting which files this hook handles,
    /// e.g. `"*.dwg"`.
    pub glob: String,
    /// The command to run, given the file's path as its argument and the file's bytes on
    /// stdin. Its stdout is indexed as the file's text content.
    pub command: String,
    /// Kill the command if it hasn't finished within this many seconds.
    #[serde(default = "default_preprocessor_timeout_s")]
    pub timeout_s: u64,
    /// Cap on how much of the command's stdout is read (MB) — a runaway or misbehaving
    /// command can't blow up memory.
    #[serde(default = "default_preprocessor_max_output_mb")]
    pub max_output_mb: u64,
}

impl Default for PreprocessorConfig {
    fn default() -> Self {
        Self {
            glob: String::new(),
            command: String::new(),
            timeout_s: default_preprocessor_timeout_s(),
            max_output_mb: default_preprocessor_max_output_mb(),
        }
    }
}

fn default_preprocessor_timeout_s() -> u64 {
    30
}

fn default_preprocessor_max_output_mb() -> u64 {
    16
}

fn default_encoding() -> String {
    "auto".to_owned()
}

impl Default for ParsersConfig {
    fn default() -> Self {
        Self {
            pdf: PdfParserConfig::default(),
            image: ImageParserConfig::default(),
            audio: AudioParserConfig::default(),
            video: VideoParserConfig::default(),
            max_file_mb: default_max_file_mb(),
            encoding: default_encoding(),
            preprocessor: Vec::new(),
            compressed: false,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct PdfParserConfig {
    /// `"text"` (default) — text-layer extraction only (pdf-extract). `"ocr"` — additionally
    /// OCR pages with no text layer (scanned PDFs): rasterise with `pdftoppm` (poppler) and
    /// recognise with `tesseract`. Both are external tools; OCR is opt-in and fails open to
    /// the text layer when they're unavailable.
    pub backend: String,
    /// OCR engine binary when `backend = "ocr"` (default `tesseract`).
    pub ocr_binary: Option<String>,
    /// Optional tesseract language hint passed as `-l`, e.g. `"eng"` or `"eng+ara"`.
    pub ocr_lang: Option<String>,
}

impl Default for PdfParserConfig {
    fn default() -> Self {
        Self {
            backend: "text".into(),
            ocr_binary: None,
            ocr_lang: None,
        }
    }
}

impl PdfParserConfig {
    /// True when OCR of scanned (text-layer-less) PDFs is enabled.
    pub fn ocr_enabled(&self) -> bool {
        self.backend.eq_ignore_ascii_case("ocr")
    }
    /// OCR engine binary (defaults to `tesseract`).
    pub fn ocr_binary(&self) -> &str {
        self.ocr_binary.as_deref().unwrap_or("tesseract")
    }
}

/// Default Ollama vision model for image captioning. Reuses **gemma3** — the same Google
/// multimodal model Indexa already pulls for file summaries (per the documented setup) — so
/// captioning works out of the box with no extra model download, and the watchdog's existing
/// summary-model budget already covers it. Google-vendor per the project's model-preference
/// guidance. The user still opts in (`caption = true`); nothing is auto-downloaded. For
/// richer captions, set `[parsers.image] model = "gemma3:12b"` (also already pulled).
pub const DEFAULT_CAPTION_MODEL: &str = "gemma3:4b";

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct ImageParserConfig {
    /// Set true to caption images with an Ollama vision model (opt-in). Defaults to the gemma3
    /// summary model, which is already loaded — so there's no separate ~7-8 GB vision model to
    /// budget — but enable only with memory headroom. Images are sent to a local Ollama;
    /// nothing leaves the machine. Captions are produced on the next `deep` for newly-scanned
    /// or modified images; images already indexed (unchanged mtime) are skipped, so to caption
    /// an existing tree, touch the files or rebuild the index.
    pub caption: bool,
    /// Vision model to caption with. Defaults to [`DEFAULT_CAPTION_MODEL`] when unset.
    pub model: Option<String>,
}

impl ImageParserConfig {
    /// The vision model to use for captioning (configured value or the default).
    pub fn caption_model(&self) -> &str {
        self.model.as_deref().unwrap_or(DEFAULT_CAPTION_MODEL)
    }
}

/// Default whisper.cpp-style CLI used for audio transcription. Users install it (and a
/// model); it is NOT bundled or auto-downloaded.
pub const DEFAULT_TRANSCRIBE_BINARY: &str = "whisper-cli";

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct AudioParserConfig {
    /// Set true to transcribe audio files by shelling out to a whisper.cpp-style CLI
    /// (opt-in). Requires the `binary` (default `whisper-cli`) on PATH and a `model`. The
    /// transcript is stored as a searchable chunk; the binary must accept the input format
    /// (whisper.cpp expects 16 kHz WAV — convert beforehand if needed). Only `audio/*` files
    /// are transcribed here; video files' audio tracks are covered by `[parsers.video]
    /// transcribe`, which reuses this `binary`/`model`. Like captioning, this applies to
    /// newly-scanned or modified files on the next `deep`.
    pub transcribe: bool,
    /// Transcription CLI to invoke. Defaults to [`DEFAULT_TRANSCRIBE_BINARY`].
    pub binary: Option<String>,
    /// Path to the whisper model file (passed as `-m`). Omitted when unset (the CLI then
    /// uses its own default model lookup).
    pub model: Option<String>,
}

impl AudioParserConfig {
    /// The transcription binary to invoke (configured value or the default).
    pub fn transcribe_binary(&self) -> &str {
        self.binary.as_deref().unwrap_or(DEFAULT_TRANSCRIBE_BINARY)
    }
}

/// Default ffmpeg binary for video frame extraction.
pub const DEFAULT_FFMPEG_BINARY: &str = "ffmpeg";

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct VideoParserConfig {
    /// Set true to caption video files by extracting frames and running them through
    /// a local vision model (opt-in). Requires `ffmpeg` on PATH for frame extraction
    /// and an Ollama vision model. Frames per second to sample is controlled by `fps_sample`.
    pub caption: bool,
    /// Ollama vision model. Defaults to [`DEFAULT_CAPTION_MODEL`].
    pub model: Option<String>,
    /// ffmpeg binary. Defaults to [`DEFAULT_FFMPEG_BINARY`].
    pub binary: Option<String>,
    /// Frames per second to sample from the video (default 0.5 = one frame every 2 s).
    pub fps_sample: Option<f32>,
    /// Maximum frames to caption per video (default 8 — caps LLM cost).
    pub max_frames: Option<usize>,
    /// Set true to transcribe a video's audio track (opt-in): ffmpeg (`binary`) extracts it
    /// to 16 kHz WAV, then the `[parsers.audio]` whisper CLI + model transcribe it with
    /// segment timestamps. Videos without an audio track are skipped quietly.
    pub transcribe: bool,
}

impl VideoParserConfig {
    /// The ffmpeg binary to use (configured value or the default).
    pub fn ffmpeg_binary(&self) -> &str {
        self.binary.as_deref().unwrap_or(DEFAULT_FFMPEG_BINARY)
    }
    /// Vision model (configured value or the image captioning default).
    pub fn caption_model(&self) -> &str {
        self.model.as_deref().unwrap_or(DEFAULT_CAPTION_MODEL)
    }
    /// Frames-per-second to sample (configured or default 0.5).
    pub fn fps(&self) -> f32 {
        self.fps_sample.unwrap_or(0.5)
    }
    /// Max frames per video (configured or default 8).
    pub fn max_frames(&self) -> usize {
        self.max_frames.unwrap_or(8)
    }
}

// ── Resource configuration ────────────────────────────────────────────────────

/// Controls how aggressively Indexa uses system resources.
///
/// Indexa reads machine RAM and available memory before each AI job and
/// enforces a budget so the machine never freezes.  The `profile` is the
/// easiest knob; the individual fields let you fine-tune.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct ResourceConfig {
    /// High-level resource profile.  Drives headroom, keep_alive, and model
    /// selection defaults unless the individual fields are explicitly set.
    pub profile: ResourceProfile,

    /// Minimum RAM to keep free (GB).  Overrides the profile default when > 0.
    /// 0.0 = use the profile's built-in headroom.
    pub headroom_gb: f32,

    /// Automatically downgrade to a smaller model if the preferred one won't
    /// fit within the memory budget.  Default: true.
    pub auto_select_model: bool,

    /// Seconds to keep a model resident in Ollama after each call.
    /// 0 = unload immediately (most conservative).
    /// Overrides the profile default when > 0.
    pub keep_alive_secs: i64,
}

impl Default for ResourceConfig {
    fn default() -> Self {
        Self {
            profile: ResourceProfile::Balanced,
            headroom_gb: 0.0, // 0 = use profile default
            auto_select_model: true,
            keep_alive_secs: 0, // 0 = use profile default
        }
    }
}

impl ResourceConfig {
    /// Effective headroom in bytes (explicit headroom_gb takes precedence over profile).
    pub fn effective_headroom_bytes(&self) -> u64 {
        if self.headroom_gb > 0.0 {
            (self.headroom_gb * 1024.0 * 1024.0 * 1024.0) as u64
        } else {
            self.profile.headroom_bytes()
        }
    }

    /// Effective keep_alive in seconds (explicit value takes precedence over profile).
    pub fn effective_keep_alive_secs(&self) -> i64 {
        if self.keep_alive_secs > 0 {
            self.keep_alive_secs
        } else {
            self.profile.keep_alive_secs()
        }
    }
}

// ── Loader ────────────────────────────────────────────────────────────────────

/// Returns the canonical path to `~/.indexa/config.toml`
/// (or the platform-equivalent via `directories`).
/// Canonical bundle-ID used for config and data directories.
const APP_QUALIFIER: &str = "dev";
const APP_ORG: &str = "indexa";
const APP_NAME: &str = "Indexa";

pub fn default_config_path() -> PathBuf {
    if let Some(dirs) = ProjectDirs::from(APP_QUALIFIER, APP_ORG, APP_NAME) {
        dirs.config_dir().join("config.toml")
    } else {
        // Fallback: XDG-style ~/.indexa/
        let home = std::env::var("HOME")
            .map(PathBuf::from)
            .unwrap_or_else(|_| PathBuf::from("."));
        home.join(".indexa").join("config.toml")
    }
}

/// Canonical data directory for the index database.
pub fn default_data_dir() -> Option<PathBuf> {
    ProjectDirs::from(APP_QUALIFIER, APP_ORG, APP_NAME).map(|d| d.data_local_dir().to_path_buf())
}

/// Load config from `path`, returning `Config::default()` if the file is absent.
/// Returns an error only for parse failures, not for missing files.
pub fn load(path: &Path) -> Result<Config> {
    if !path.exists() {
        return Ok(Config::default());
    }

    let text = std::fs::read_to_string(path)
        .with_context(|| format!("reading config: {}", path.display()))?;

    let cfg: Config =
        toml::from_str(&text).map_err(|e| toml_error_without_source(path, &text, &e))?;

    #[cfg(unix)]
    if let Err(e) = tighten_key_file_perms(path, cfg.holds_credentials()) {
        // Still fail-open — a permissions error must never block startup — but no longer
        // SILENT. Before this, a `let _ =` discarded the error, so a chmod that failed
        // (read-only filesystem, a file owned by another user, a restrictive mount) left a
        // file containing live API keys readable beyond its owner and nothing anywhere said
        // so. `indexa doctor`'s `config_permission_line` reports the residual mode, but only
        // if the user thinks to run it; this warns at the moment it happens. The key VALUES
        // are never logged — only the path and the mode — per the keys-never-logged invariant.
        tracing::warn!(
            path = %path.display(),
            error = %e,
            "config file contains credentials (API keys or a proxy URL) but could not be \
             tightened to 0600 — it stays readable beyond its owner; run `indexa doctor` for the \
             current mode"
        );
    }

    Ok(cfg)
}

/// A config parse error that never quotes the file. The TOML parser's own `Display` prints the
/// offending source line, which can hold an API key or a credentialed `proxy_url`, and the CLI
/// and `GET /api/config` both print the error chain. This keeps the parser's one-line message
/// (which names the problem, not the value) and the line and column.
fn toml_error_without_source(path: &Path, text: &str, err: &toml::de::Error) -> anyhow::Error {
    let at = err
        .span()
        .map(|span| {
            let before = &text[..span.start.min(text.len())];
            let line = before.matches('\n').count() + 1;
            let col = before.rsplit('\n').next().map_or(0, |l| l.chars().count()) + 1;
            format!(" at line {line}, column {col}")
        })
        .unwrap_or_default();
    anyhow::anyhow!(
        "parsing config: {}{at}: {}",
        path.display(),
        redact_quoted_values(err.message().trim())
    )
}

/// serde/toml messages quote the offending value (`invalid type: string "user:pass@…"`,
/// ``unknown variant `x` ``). Replace every quoted span so a config value can never reach the
/// CLI or `GET /api/config`; the line/column still locate it. An unclosed quote redacts the rest.
fn redact_quoted_values(message: &str) -> String {
    let mut out = String::with_capacity(message.len());
    let mut chars = message.chars();
    while let Some(c) = chars.next() {
        if matches!(c, '"' | '`' | '\'') {
            out.push(c);
            out.push('…');
            for inner in chars.by_ref() {
                if inner == c {
                    out.push(c);
                    break;
                }
            }
        } else {
            out.push(c);
        }
    }
    out
}

impl Config {
    /// Does this config hold anything that must stay readable only by its owner: a stored API
    /// key, or any `[sources] proxy_url` (it may carry `user:pass@`, and a malformed value is
    /// not reliably parseable, so any non-empty value counts)?
    pub fn holds_credentials(&self) -> bool {
        self.api_keys.has_any()
            || self
                .sources
                .proxy_url
                .as_deref()
                .is_some_and(|p| !p.trim().is_empty())
    }
}

/// Re-tighten a config file that holds API keys to `0600`, returning whether a change was
/// applied.
///
/// `save()` always writes 0600 (with a TOCTOU-safe create + re-tighten), but the documented
/// way to set `[api_keys]` is hand-authoring the TOML directly — a file created that way (e.g.
/// by a text editor) is left at the umask default, commonly 0644 (group/other-readable).
/// Mirrors `Store::open`'s unconditional re-tighten of `index.db` on every open.
///
/// Gated on `has_keys` so a config with nothing sensitive in it — the common case — is never
/// touched or warned about. A `metadata` failure reports `Ok(false)`: if the file cannot even
/// be stat'd there is nothing actionable to say beyond what the caller's own read already
/// reported. A `set_permissions` failure is the case worth surfacing, and is the only `Err`
/// this returns; the caller warns rather than propagating.
///
/// Split out of [`load`] so both outcomes are testable without needing `load` to parse the
/// target as TOML — the error branch in particular is only reachable on a path whose chmod
/// genuinely fails.
#[cfg(unix)]
pub(crate) fn tighten_key_file_perms(path: &Path, has_keys: bool) -> std::io::Result<bool> {
    use std::os::unix::fs::PermissionsExt;
    if !has_keys {
        return Ok(false);
    }
    let Ok(meta) = std::fs::metadata(path) else {
        return Ok(false);
    };
    if meta.permissions().mode() & 0o077 == 0 {
        return Ok(false);
    }
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600))?;
    Ok(true)
}

/// Load config from the default platform path.
pub fn load_default() -> Result<Config> {
    load(&default_config_path())
}

/// Every dotted-path key in `cfg` whose value differs from `Config::default()` — for `indexa
/// doctor`'s config-observability report (ripgrep's `--debug` config reporting: which file was
/// loaded, which non-default settings are active). Generic over the whole `Config` tree via a
/// `toml::Value` diff, so a new config field is covered automatically without a hand-maintained
/// field list.
///
/// `[api_keys]` is never surfaced at the value level — only whether the section is configured —
/// matching the "keys never logged" invariant.
pub fn non_default_keys(cfg: &Config) -> Vec<(String, String)> {
    let mut out = Vec::new();
    let default = Config::default();
    let (Ok(actual), Ok(defaults)) = (toml::Value::try_from(cfg), toml::Value::try_from(&default))
    else {
        // Fail-open: an unexpected serialization error just means an empty report, not a crash.
        return out;
    };
    diff_toml_values("", &actual, &defaults, &mut out);
    out
}

fn diff_toml_values(
    prefix: &str,
    actual: &toml::Value,
    defaults: &toml::Value,
    out: &mut Vec<(String, String)>,
) {
    if prefix == "api_keys" {
        if actual != defaults {
            out.push((prefix.to_owned(), "configured (values redacted)".to_owned()));
        }
        return;
    }
    if prefix == "sources.proxy_url" {
        // May embed `user:pass@` proxy credentials.
        if actual != defaults {
            out.push((prefix.to_owned(), "configured (value redacted)".to_owned()));
        }
        return;
    }
    match (actual, defaults) {
        (toml::Value::Table(a), toml::Value::Table(d)) => {
            for (key, actual_val) in a {
                let path = if prefix.is_empty() {
                    key.clone()
                } else {
                    format!("{prefix}.{key}")
                };
                match d.get(key) {
                    Some(default_val) => diff_toml_values(&path, actual_val, default_val, out),
                    // A key present in `cfg` but absent from `Config::default()`'s serialization
                    // can't happen for a struct-derived Config (every field always serializes),
                    // but stay fail-open rather than panic if it ever does.
                    None if path == "sources.proxy_url" => {
                        out.push((path, "configured (value redacted)".to_owned()))
                    }
                    None => out.push((path, display_toml_value(actual_val))),
                }
            }
        }
        _ => {
            if actual != defaults {
                out.push((prefix.to_owned(), display_toml_value(actual)));
            }
        }
    }
}

fn display_toml_value(v: &toml::Value) -> String {
    match v {
        toml::Value::String(s) => s.clone(),
        toml::Value::Array(items) if items.is_empty() => "[]".to_owned(),
        other => other.to_string(),
    }
}

/// Serialise `cfg` to `path`, creating parent directories as needed.
/// On Unix, the file is written with `0600` permissions (owner read/write only)
/// to protect any stored API keys.
pub fn save(cfg: &Config, path: &Path) -> Result<()> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)
            .with_context(|| format!("creating config dir: {}", parent.display()))?;
    }
    let text =
        toml::to_string_pretty(cfg).with_context(|| "serialising config to TOML".to_owned())?;

    let _lock = config_file_lock(path)?;
    atomic_write_config(path, text.as_bytes())
}

/// Serialize a read-modify-write config update across threads and processes.
/// The lock is a sibling file, so replacing the config does not invalidate it.
pub fn update(path: &Path, mutate: impl FnOnce(&mut Config) -> Result<()>) -> Result<Config> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)
            .with_context(|| format!("creating config dir: {}", parent.display()))?;
    }
    let _lock = config_file_lock(path)?;
    let mut cfg = load(path)?;
    mutate(&mut cfg)?;
    let text = toml::to_string_pretty(&cfg).context("serialising config to TOML")?;
    atomic_write_config(path, text.as_bytes())?;
    Ok(cfg)
}

fn config_file_lock(path: &Path) -> Result<std::fs::File> {
    let parent = path.parent().unwrap_or_else(|| Path::new("."));
    let name = path.file_name().unwrap_or_default().to_string_lossy();
    let lock_path = parent.join(format!(".{name}.lock"));
    let file = std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(&lock_path)
        .with_context(|| format!("opening config lock: {}", lock_path.display()))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        file.set_permissions(std::fs::Permissions::from_mode(0o600))?;
    }
    file.lock()
        .with_context(|| format!("locking config: {}", path.display()))?;
    Ok(file)
}

fn atomic_write_config(path: &Path, bytes: &[u8]) -> Result<()> {
    atomic_write_config_with(path, bytes, &mut FilesystemConfigWriter)
}

trait ConfigWriter {
    fn write(&mut self, file: &mut std::fs::File, bytes: &[u8]) -> std::io::Result<()>;
    fn sync(&mut self, file: &std::fs::File) -> std::io::Result<()>;
    fn replace(&mut self, temp: &Path, dest: &Path) -> std::io::Result<()>;
}

struct FilesystemConfigWriter;

impl ConfigWriter for FilesystemConfigWriter {
    fn write(&mut self, file: &mut std::fs::File, bytes: &[u8]) -> std::io::Result<()> {
        use std::io::Write;
        file.write_all(bytes)
    }

    fn sync(&mut self, file: &std::fs::File) -> std::io::Result<()> {
        file.sync_all()
    }

    fn replace(&mut self, temp: &Path, dest: &Path) -> std::io::Result<()> {
        #[cfg(windows)]
        {
            replace_config_windows(temp, dest).map_err(|error| {
                error
                    .downcast_ref::<std::io::Error>()
                    .map(|error| std::io::Error::new(error.kind(), error.to_string()))
                    .unwrap_or_else(|| std::io::Error::other(error.to_string()))
            })
        }
        #[cfg(not(windows))]
        {
            std::fs::rename(temp, dest)
        }
    }
}

fn atomic_write_config_with(
    path: &Path,
    bytes: &[u8],
    writer: &mut impl ConfigWriter,
) -> Result<()> {
    static NEXT_TEMP: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let parent = path.parent().unwrap_or_else(|| Path::new("."));
    let name = path.file_name().unwrap_or_default().to_string_lossy();
    let temp_path = loop {
        let id = NEXT_TEMP.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let candidate = parent.join(format!(".{name}.{}.{}.tmp", std::process::id(), id));
        let mut options = std::fs::OpenOptions::new();
        options.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(0o600);
        }
        match options.open(&candidate) {
            Ok(mut file) => {
                if let Err(e) = writer
                    .write(&mut file, bytes)
                    .and_then(|()| writer.sync(&file))
                {
                    drop(file);
                    let _ = std::fs::remove_file(&candidate);
                    return Err(e).with_context(|| {
                        format!("writing config temp file: {}", candidate.display())
                    });
                }
                break candidate;
            }
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(e) => {
                return Err(e)
                    .with_context(|| format!("creating config temp file: {}", candidate.display()))
            }
        }
    };

    if let Err(error) = writer.replace(&temp_path, path) {
        let _ = std::fs::remove_file(&temp_path);
        return Err(error).with_context(|| format!("replacing config: {}", path.display()));
    }

    #[cfg(unix)]
    std::fs::File::open(parent)
        .and_then(|dir| dir.sync_all())
        .with_context(|| format!("syncing config directory: {}", parent.display()))?;
    Ok(())
}

#[cfg(windows)]
fn replace_config_windows(temp: &Path, dest: &Path) -> Result<()> {
    use std::os::windows::ffi::OsStrExt;
    #[link(name = "kernel32")]
    extern "system" {
        fn MoveFileExW(existing: *const u16, new: *const u16, flags: u32) -> i32;
    }
    const MOVEFILE_REPLACE_EXISTING: u32 = 0x1;
    const MOVEFILE_WRITE_THROUGH: u32 = 0x8;
    let existing: Vec<u16> = temp.as_os_str().encode_wide().chain(Some(0)).collect();
    let new: Vec<u16> = dest.as_os_str().encode_wide().chain(Some(0)).collect();
    // The source and destination share a directory, so replacement is same-volume and atomic.
    let ok = unsafe {
        MoveFileExW(
            existing.as_ptr(),
            new.as_ptr(),
            MOVEFILE_REPLACE_EXISTING | MOVEFILE_WRITE_THROUGH,
        )
    };
    if ok == 0 {
        return Err(std::io::Error::last_os_error())
            .with_context(|| format!("replacing config: {}", dest.display()));
    }
    Ok(())
}

// ── Tests ─────────────────────────────────────────────────────────────────────

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn concurrent_config_updates_preserve_both_fields() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.toml");
        save(&Config::default(), &path).unwrap();
        let path_a = path.clone();
        let path_b = path.clone();
        let a = std::thread::spawn(move || {
            update(&path_a, |cfg| {
                cfg.resource.headroom_gb = 3.0;
                Ok(())
            })
            .unwrap();
        });
        let b = std::thread::spawn(move || {
            update(&path_b, |cfg| {
                cfg.describer.passes_first = 4;
                Ok(())
            })
            .unwrap();
        });
        a.join().unwrap();
        b.join().unwrap();
        let saved = load(&path).unwrap();
        assert_eq!(saved.resource.headroom_gb, 3.0);
        assert_eq!(saved.describer.passes_first, 4);
    }

    #[derive(Clone, Copy)]
    enum FailAt {
        Write,
        Sync,
        Replace,
    }

    struct FailingConfigWriter(FailAt);

    impl ConfigWriter for FailingConfigWriter {
        fn write(&mut self, file: &mut std::fs::File, bytes: &[u8]) -> std::io::Result<()> {
            use std::io::Write;
            if matches!(self.0, FailAt::Write) {
                file.write_all(&bytes[..bytes.len() / 2])?;
                return Err(std::io::Error::other("injected partial write failure"));
            }
            file.write_all(bytes)
        }

        fn sync(&mut self, file: &std::fs::File) -> std::io::Result<()> {
            if matches!(self.0, FailAt::Sync) {
                return Err(std::io::Error::other("injected fsync failure"));
            }
            file.sync_all()
        }

        fn replace(&mut self, _temp: &Path, _dest: &Path) -> std::io::Result<()> {
            if matches!(self.0, FailAt::Replace) {
                return Err(std::io::Error::other("injected rename failure"));
            }
            unreachable!("failure writer only runs in failure tests")
        }
    }

    #[test]
    fn interrupted_atomic_config_writes_preserve_original_at_each_stage() {
        for (index, stage) in [FailAt::Write, FailAt::Sync, FailAt::Replace]
            .into_iter()
            .enumerate()
        {
            let dir = tempfile::tempdir().unwrap();
            let path = dir.path().join("config.toml");
            let original_bytes = b"[describer]\npasses_first = 2\n";
            std::fs::write(&path, original_bytes).unwrap();
            let mut writer = FailingConfigWriter(stage);
            let result =
                atomic_write_config_with(&path, b"[describer]\npasses_first = 9\n", &mut writer);
            assert!(result.is_err(), "failure stage {index} should be injected");
            assert_eq!(
                std::fs::read(&path).unwrap(),
                original_bytes,
                "stage {index} replaced original config"
            );
            assert_eq!(load(&path).unwrap().describer.passes_first, 2);
            assert_eq!(
                std::fs::read_dir(dir.path()).unwrap().count(),
                1,
                "stage {index} left a partial temp file"
            );
        }
    }

    #[test]
    fn parse_reindex_interval_units_and_off() {
        assert_eq!(parse_reindex_interval("off"), None);
        assert_eq!(parse_reindex_interval(""), None);
        assert_eq!(parse_reindex_interval("0"), None);
        assert_eq!(parse_reindex_interval("OFF"), None);
        assert_eq!(parse_reindex_interval("7d"), Some(7 * 86_400));
        assert_eq!(parse_reindex_interval("30d"), Some(30 * 86_400));
        assert_eq!(parse_reindex_interval("12h"), Some(12 * 3600));
        assert_eq!(parse_reindex_interval("90m"), Some(90 * 60));
        assert_eq!(parse_reindex_interval("3600s"), Some(3600));
        // Garbage / unknown unit → None (treated as disabled, never a panic).
        assert_eq!(parse_reindex_interval("7w"), None);
        assert_eq!(parse_reindex_interval("abc"), None);
        assert_eq!(parse_reindex_interval("d"), None);
        // A multibyte trailing char must NOT panic (the old split_at(len-1) sliced a
        // non-char-boundary byte); it returns None like any other invalid unit.
        assert_eq!(parse_reindex_interval("7°"), None);
        assert_eq!(parse_reindex_interval("10日"), None);
        assert_eq!(parse_reindex_interval("°"), None);
    }

    #[test]
    fn non_default_keys_reports_only_changed_fields() {
        let mut cfg = Config::default();
        assert!(
            non_default_keys(&cfg).is_empty(),
            "a default config must report no non-default keys"
        );

        cfg.scan.skip_binary = true;
        cfg.scan.ignore = vec!["*.log".to_owned()];
        cfg.chunking.size = 500;
        let keys = non_default_keys(&cfg);
        let paths: Vec<&str> = keys.iter().map(|(k, _)| k.as_str()).collect();
        assert!(paths.contains(&"scan.skip_binary"));
        assert!(paths.contains(&"scan.ignore"));
        assert!(paths.contains(&"chunking.size"));
        // Untouched fields must not appear.
        assert!(!paths.contains(&"scan.respect_gitignore"));
    }

    #[test]
    fn non_default_keys_redacts_api_key_values() {
        let mut cfg = Config::default();
        cfg.api_keys.openai = Some("sk-super-secret-value".to_owned());
        let keys = non_default_keys(&cfg);
        let joined: String = keys.iter().map(|(k, v)| format!("{k}={v}")).collect();
        assert!(!joined.contains("sk-super-secret-value"));
        assert!(keys.iter().any(|(k, _)| k == "api_keys"));
    }

    #[test]
    fn sources_proxy_url_defaults_off_and_is_never_printed_raw() {
        assert!(Config::default().sources.proxy_url.is_none());
        let parsed: Config = toml::from_str(
            "[sources]\nproxy_url = \"http://svc_user:TopSecret123@proxy.corp.example:3128\"\n",
        )
        .unwrap();
        assert_eq!(
            parsed.sources.proxy_url.as_deref(),
            Some("http://svc_user:TopSecret123@proxy.corp.example:3128")
        );
        let keys = non_default_keys(&parsed);
        let joined: String = keys.iter().map(|(k, v)| format!("{k}={v};")).collect();
        assert!(joined.contains("sources.proxy_url="), "{joined}");
        assert!(
            !joined.contains("TopSecret123") && !joined.contains("svc_user"),
            "{joined}"
        );
        let debug = format!("{:?}", parsed.sources);
        assert!(!debug.contains("TopSecret123") && !debug.contains("svc_user"));
    }

    #[test]
    fn any_proxy_url_counts_as_a_credential_for_file_permissions() {
        assert!(!Config::default().holds_credentials());
        let mut cfg = Config::default();
        // Even a malformed value (no scheme, so no parseable userinfo) counts.
        cfg.sources.proxy_url = Some("svc_user:TopSecret123@proxy.corp.example:3128".to_owned());
        assert!(cfg.holds_credentials());
        cfg.sources.proxy_url = Some("  ".to_owned());
        assert!(!cfg.holds_credentials());
    }

    #[cfg(unix)]
    #[test]
    fn load_tightens_a_loose_config_holding_only_a_proxy_url() {
        use std::os::unix::fs::PermissionsExt;
        let dir =
            std::env::temp_dir().join(format!("indexa-cfg-proxy-perm-{}", std::process::id()));
        let path = dir.join("config.toml");
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(
            &path,
            "[sources]\nproxy_url = \"http://svc_user:TopSecret123@proxy.corp.example:3128\"\n",
        )
        .unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o644)).unwrap();
        load(&path).unwrap();
        let mode = std::fs::metadata(&path).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o600, "proxy-only config re-tightened, got {mode:o}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn config_parse_errors_never_quote_the_file() {
        let dir = std::env::temp_dir().join(format!("indexa-cfg-parse-err-{}", std::process::id()));
        let path = dir.join("config.toml");
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        for bad in [
            // An unterminated string on a credentialed proxy entry.
            "[sources]\nproxy_url = \"http://svc_user:TopSecret123@proxy.corp.example:3128\n",
            // A value of the wrong type.
            "[sources]\nproxy_url = [\"http://svc_user:TopSecret123@proxy.corp.example\"]\n",
            "[api_keys]\nopenai = sk-TopSecret123\n",
            "[sources]\ntimeout_secs = \"svc_user:TopSecret123\"\n",
        ] {
            std::fs::write(&path, bad).unwrap();
            let err = load(&path).unwrap_err();
            let text = format!("{err:#} | {err:?}");
            assert!(
                !text.contains("TopSecret123") && !text.contains("svc_user"),
                "{bad:?}: {text}"
            );
            assert!(
                text.contains("parsing config:") && text.contains("line 2"),
                "{text}"
            );
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[cfg(unix)]
    #[test]
    fn save_writes_config_at_0600_and_tightens_existing() {
        use std::os::unix::fs::PermissionsExt;
        let dir = std::env::temp_dir().join(format!("indexa-cfg-test-{}", std::process::id()));
        let path = dir.join("config.toml");
        let _ = std::fs::remove_dir_all(&dir);

        // Fresh write must be 0600 — plaintext API keys live in this file.
        save(&Config::default(), &path).unwrap();
        let mode = std::fs::metadata(&path).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o600, "fresh config must be 0600, got {mode:o}");

        // An existing world/group-readable file must be re-tightened to 0600 (the TOCTOU fix).
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o644)).unwrap();
        save(&Config::default(), &path).unwrap();
        let mode = std::fs::metadata(&path).unwrap().permissions().mode() & 0o777;
        assert_eq!(
            mode, 0o600,
            "existing config must re-tighten to 0600, got {mode:o}"
        );

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[cfg(unix)]
    #[test]
    fn load_retightens_hand_authored_config_with_api_keys() {
        use std::os::unix::fs::PermissionsExt;
        let dir = std::env::temp_dir().join(format!("indexa-cfg-load-test-{}", std::process::id()));
        let path = dir.join("config.toml");
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();

        // Simulate a config hand-authored by a text editor under a permissive umask: valid
        // TOML with a real API key, but written directly (never round-tripped through
        // `save()`) so it keeps the loose mode.
        std::fs::write(&path, "[api_keys]\nopenai = \"sk-hand-authored-secret\"\n").unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o644)).unwrap();

        let cfg = load(&path).unwrap();
        assert_eq!(
            cfg.api_keys.openai.as_deref(),
            Some("sk-hand-authored-secret")
        );

        let mode = std::fs::metadata(&path).unwrap().permissions().mode() & 0o777;
        assert_eq!(
            mode, 0o600,
            "load() must re-tighten a loose config that has API keys set, got {mode:o}"
        );

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[cfg(unix)]
    #[test]
    fn load_leaves_loose_permissions_alone_when_api_keys_empty() {
        use std::os::unix::fs::PermissionsExt;
        let dir =
            std::env::temp_dir().join(format!("indexa-cfg-load-noop-test-{}", std::process::id()));
        let path = dir.join("config.toml");
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();

        // A config with no keys (the common case) is left exactly as-is — no false-positive
        // tightening/noise for a file that has nothing sensitive in it.
        std::fs::write(
            &path,
            "[api_keys]\nopenai = \"\"\nanthropic = \"\"\ngoogle = \"\"\n",
        )
        .unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o644)).unwrap();

        let cfg = load(&path).unwrap();
        assert!(!cfg.api_keys.has_any());

        let mode = std::fs::metadata(&path).unwrap().permissions().mode() & 0o777;
        assert_eq!(
            mode, 0o644,
            "load() must not touch permissions when [api_keys] is empty, got {mode:o}"
        );

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn api_keys_has_any_detects_non_empty_values_only() {
        let mut cfg = ApiKeysConfig::default();
        assert!(!cfg.has_any(), "default (all None) must be false");

        cfg.openai = Some(String::new());
        assert!(!cfg.has_any(), "an empty string key must not count as set");

        cfg.openai = Some("sk-real-key".to_owned());
        assert!(cfg.has_any());
    }

    #[test]
    fn scan_auto_reindex_roundtrips_and_defaults_off() {
        // Default is "off".
        assert_eq!(Config::default().scan.auto_reindex, "off");
        // Explicit value round-trips through TOML; other [scan] fields keep their defaults.
        let toml = r#"
[scan]
auto_reindex = "7d"
"#;
        let cfg: Config = toml::from_str(toml).unwrap();
        assert_eq!(cfg.scan.auto_reindex, "7d");
        assert!(cfg.scan.respect_gitignore);
    }

    #[test]
    fn default_config_is_valid() {
        let cfg = Config::default();
        assert_eq!(cfg.embedding.model, "nomic-embed-text");
        assert_eq!(cfg.embedding.dim, 768);
        assert_eq!(cfg.retrieval.rrf_k, 60);
        // v0.44: wider retrieval + rerank-on by default (LLM backend, no download, fails open).
        assert_eq!(cfg.retrieval.top_k, 12);
        assert_eq!(cfg.retrieval.context_budget, 8000);
        assert!(cfg.retrieval.rerank);
        // ANN on by default: fast HNSW dense retrieval in long-lived processes above
        // ann_min_chunks; brute-force fallback below it and for scoped queries.
        assert!(cfg.retrieval.ann);
        assert_eq!(cfg.retrieval.ann_min_chunks, 50_000);
        assert_eq!(cfg.retrieval.rerank_backend, "llm");
        assert_eq!(
            cfg.retrieval.rerank_model,
            "mixedbread-ai/mxbai-rerank-xsmall-v1"
        );
        assert!(!cfg.parsers.audio.transcribe);
        assert!(!cfg.parsers.video.transcribe);
        assert!(!cfg.parsers.image.caption);
        // Caption model falls back to the default vision model when unset.
        assert_eq!(cfg.parsers.image.caption_model(), DEFAULT_CAPTION_MODEL);
        let custom = ImageParserConfig {
            caption: true,
            model: Some("moondream".to_owned()),
        };
        assert_eq!(custom.caption_model(), "moondream");
    }

    #[test]
    fn load_missing_file_returns_default() {
        let cfg = load(Path::new(
            "/tmp/definitely-does-not-exist-indexa-config.toml",
        ))
        .unwrap();
        assert_eq!(cfg.embedding.provider, "ollama");
    }

    #[test]
    fn partial_config_merges_with_defaults() {
        let toml = r#"
[embedding]
model = "nomic-embed-text:v1.5"
dim = 768

[retrieval]
top_k = 20
rerank_model = "mixedbread-ai/mxbai-rerank-base-v1"
"#;
        let cfg: Config = toml::from_str(toml).unwrap();
        assert_eq!(cfg.embedding.model, "nomic-embed-text:v1.5");
        assert_eq!(cfg.retrieval.top_k, 20);
        // A configured rerank_model round-trips (the knob is real, not just a default).
        assert_eq!(
            cfg.retrieval.rerank_model,
            "mixedbread-ai/mxbai-rerank-base-v1"
        );
        // Fields not specified fall back to struct defaults.
        assert_eq!(cfg.retrieval.rrf_k, 60);
        assert_eq!(cfg.retrieval.rerank_backend, "llm");
        assert_eq!(cfg.describer.model, "gemma3:12b");
    }

    #[test]
    fn chunk_strategy_roundtrips() {
        let toml = r#"[chunking]
strategy = "fixed"
size = 500
overlap = 50
"#;
        let cfg: Config = toml::from_str(toml).unwrap();
        assert_eq!(cfg.chunking.strategy, ChunkStrategy::Fixed);
        assert_eq!(cfg.chunking.size, 500);
    }

    // ── docs/config.md coverage ─────────────────────────────────────────────
    //
    // Rust has no runtime struct-field reflection, so there's no way to derive this list
    // automatically from `Config`'s type definition. `non_default_keys`'s `toml::Value` walk
    // (above in this file) was considered as that generic source instead of a hand list —
    // and rejected: TOML has no null, so the toml crate's serializer *omits* any `Option<T>`
    // field whose value is `None`, and every one of those fields defaults to `None`
    // (`models.catalog_url`, the PDF/image/audio/video parser-override fields, all of
    // `api_keys`). Those are exactly the fields most likely to go undocumented, so a walk
    // that can't see them isn't a safe sole source here.
    //
    // `all_config_fields_list_stays_in_sync_with_the_struct` below machine-checks this list
    // against that same walk anyway — it can't prove completeness (it can't see the
    // `None`-valued fields either), but it does catch the common drift case: a new
    // non-Option field added to `Config` and forgotten here.

    /// Every serde field across `Config` and its nested structs, as a dotted path
    /// (`section.field`, or `section.subsection.field` for one level of nesting — matches
    /// how deep `Config`'s struct tree actually goes). **Keep this in sync with `Config`**:
    /// when you add a field, add its dotted path here AND a real `docs/config.md` entry for
    /// it (or, rarely, note it's deliberately internal in a comment next to the field in
    /// `Config` itself if it's not meant for end-user docs — e.g. `describer.model_fallback`
    /// is `#[serde(skip)]`, a runtime flag never read from or written to config.toml, and is
    /// intentionally NOT listed below for that reason).
    const ALL_CONFIG_FIELDS: &[&str] = &[
        "embedding.provider",
        "embedding.model",
        "embedding.dim",
        "embedding.base_url",
        "chunking.strategy",
        "chunking.size",
        "chunking.overlap",
        "retrieval.hybrid",
        "retrieval.rrf_k",
        "retrieval.top_k",
        "retrieval.rerank",
        "retrieval.summary_weight",
        "retrieval.summary_depth_alpha",
        "retrieval.context_budget",
        "retrieval.ann",
        "retrieval.ann_min_chunks",
        "retrieval.use_weights",
        "retrieval.agentic",
        "retrieval.agentic_max_steps",
        "retrieval.recency_boost",
        "retrieval.recency_days",
        "retrieval.mmr_lambda",
        "retrieval.rerank_backend",
        "retrieval.rerank_model",
        "retrieval.archive_segments",
        "retrieval.archive_penalty",
        "retrieval.broad_per_file_cap",
        "retrieval.graphrag_clusters",
        "retrieval.graphrag_max_clusters",
        "retrieval.graphrag_cluster_sim",
        "retrieval.graphrag_summarize",
        "retrieval.staleness_flags",
        "retrieval.query_predicates",
        "describer.provider",
        "describer.model",
        "describer.base_url",
        "describer.contextual_retrieval",
        "describer.contextual_prefix",
        "describer.file_model",
        "describer.dir_model",
        "describer.num_ctx",
        "describer.mode",
        "describer.queue_concurrency",
        "describer.max_children_per_summary",
        "describer.passes_first",
        "describer.passes_refresh",
        "describer.passes_cap",
        "describer.claude_bin",
        "parsers.pdf.backend",
        "parsers.pdf.ocr_binary",
        "parsers.pdf.ocr_lang",
        "parsers.image.caption",
        "parsers.image.model",
        "parsers.audio.transcribe",
        "parsers.audio.binary",
        "parsers.audio.model",
        "parsers.video.caption",
        "parsers.video.model",
        "parsers.video.binary",
        "parsers.video.fps_sample",
        "parsers.video.max_frames",
        "parsers.video.transcribe",
        "parsers.max_file_mb",
        "parsers.encoding",
        "parsers.preprocessor",
        "parsers.preprocessor.glob",
        "parsers.preprocessor.command",
        "parsers.preprocessor.timeout_s",
        "parsers.preprocessor.max_output_mb",
        "parsers.compressed",
        "resource.profile",
        "resource.headroom_gb",
        "resource.auto_select_model",
        "resource.keep_alive_secs",
        "api_keys.openai",
        "api_keys.anthropic",
        "api_keys.google",
        "models.catalog_url",
        "scan.respect_gitignore",
        "scan.ignore",
        "scan.auto_reindex",
        "scan.include_sensitive",
        "scan.redact_at_index",
        "scan.skip_binary",
        "scan.custom_ignore",
        "scan.threads",
        "review.auto_record_below",
        "review.max_open",
        "review.max_new_per_scan",
        "review.symbol_ambiguity",
        "sources.enabled",
        "sources.timeout_secs",
        "sources.max_retries",
        "sources.proxy_url",
        "mcp.tool_profile",
        "graph.modules",
        "memory.retrieval",
        "memory.budget_pct",
        "memory.min_confidence",
        "memory.include_kinds",
        "memory.max_items",
    ];

    /// Collect every leaf (non-table) dotted path in a serialized `toml::Value` tree —
    /// mirrors `diff_toml_values` above but collects every path rather than diffing.
    fn collect_toml_leaf_paths(prefix: &str, v: &toml::Value, out: &mut Vec<String>) {
        match v {
            toml::Value::Table(t) => {
                for (k, vv) in t {
                    let p = if prefix.is_empty() {
                        k.clone()
                    } else {
                        format!("{prefix}.{k}")
                    };
                    collect_toml_leaf_paths(&p, vv, out);
                }
            }
            _ => out.push(prefix.to_owned()),
        }
    }

    /// Catches the common drift case for `ALL_CONFIG_FIELDS`: a new non-`Option` field added
    /// to `Config` (or a nested struct) and forgotten in the hand-maintained list above. Every
    /// leaf path `Config::default()` actually serializes to must already be listed — this is
    /// a subset check, not a full equivalence, because (as explained above) `Option<T>` fields
    /// defaulting to `None` never appear in this walk at all, so it can't validate those.
    #[test]
    fn all_config_fields_list_stays_in_sync_with_the_struct() {
        let cfg = Config::default();
        let val = toml::Value::try_from(&cfg).expect("Config::default() must serialize to TOML");
        let mut leaves = Vec::new();
        collect_toml_leaf_paths("", &val, &mut leaves);
        let missing: Vec<&str> = leaves
            .iter()
            .map(String::as_str)
            .filter(|p| !ALL_CONFIG_FIELDS.contains(p))
            .collect();
        assert!(
            missing.is_empty(),
            "Config field(s) serialize but aren't listed in ALL_CONFIG_FIELDS — add them \
             there and to docs/config.md: {missing:?}"
        );
    }

    /// `docs/config.md` must mention every real `Config` field somewhere, or a user has no
    /// way to discover a knob short of reading `config.rs` directly — the doc-side
    /// counterpart of `doc_tool_count_matches_code` (`crates/mcp/src/lib.rs`).
    ///
    /// Checks each dotted path segment-by-segment rather than as one joined string or just
    /// the leaf name: several sections share a leaf field name (`model` appears in five
    /// structs; `openai`/`anthropic`/`google` already appear elsewhere as *provider* names,
    /// not as `[api_keys]` fields), so a leaf-only check would call a field "documented" on a
    /// false-positive text collision. Requiring every segment present — including the section
    /// name — catches that: `api_keys.openai` only counts as covered once "api_keys" itself
    /// is mentioned somewhere, not just "openai". This is still a per-word presence check,
    /// not a structural one — it can't tell that a mention of "binary" in the `[parsers.audio]`
    /// prose doesn't also cover `[parsers.video] binary`; document real fields precisely
    /// regardless of what this test can mechanically prove.
    #[test]
    fn every_config_field_is_mentioned_in_docs() {
        let docs_path =
            std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../docs/config.md");
        let docs = std::fs::read_to_string(&docs_path)
            .unwrap_or_else(|e| panic!("reading {}: {e}", docs_path.display()));

        fn word_present(haystack: &str, needle: &str) -> bool {
            let is_word_char = |c: char| c.is_alphanumeric() || c == '_';
            let mut from = 0usize;
            while let Some(rel) = haystack[from..].find(needle) {
                let start = from + rel;
                let end = start + needle.len();
                let before_ok = haystack[..start]
                    .chars()
                    .next_back()
                    .map(|c| !is_word_char(c))
                    .unwrap_or(true);
                let after_ok = haystack[end..]
                    .chars()
                    .next()
                    .map(|c| !is_word_char(c))
                    .unwrap_or(true);
                if before_ok && after_ok {
                    return true;
                }
                from = start + 1;
            }
            false
        }

        let undocumented: Vec<&str> = ALL_CONFIG_FIELDS
            .iter()
            .filter(|path| !path.split('.').all(|seg| word_present(&docs, seg)))
            .copied()
            .collect();
        assert!(
            undocumented.is_empty(),
            "Config field(s) with no mention in docs/config.md — add a doc entry (or, if \
             genuinely not user-facing, note why in the ALL_CONFIG_FIELDS doc comment and \
             exclude it there instead): {undocumented:?}"
        );
    }

    #[cfg(unix)]
    mod key_file_perms {
        use super::*;
        use std::os::unix::fs::PermissionsExt;

        fn mode_of(p: &Path) -> u32 {
            std::fs::metadata(p).unwrap().permissions().mode() & 0o777
        }

        #[test]
        fn a_group_readable_key_file_is_tightened_to_owner_only() {
            let dir = tempfile::tempdir().unwrap();
            let f = dir.path().join("config.toml");
            std::fs::write(&f, "x").unwrap();
            std::fs::set_permissions(&f, std::fs::Permissions::from_mode(0o644)).unwrap();

            assert!(
                tighten_key_file_perms(&f, true).unwrap(),
                "a change was applied"
            );
            assert_eq!(mode_of(&f), 0o600);
            // Idempotent: a second pass has nothing to do and reports so.
            assert!(!tighten_key_file_perms(&f, true).unwrap());
        }

        #[test]
        fn a_config_with_no_keys_is_never_touched() {
            // The common case. Nothing sensitive is in the file, so tightening it would be
            // a surprising side effect of merely reading config.
            let dir = tempfile::tempdir().unwrap();
            let f = dir.path().join("config.toml");
            std::fs::write(&f, "x").unwrap();
            std::fs::set_permissions(&f, std::fs::Permissions::from_mode(0o644)).unwrap();

            assert!(!tighten_key_file_perms(&f, false).unwrap());
            assert_eq!(mode_of(&f), 0o644, "left exactly as the user wrote it");
        }

        #[test]
        fn a_missing_file_is_not_an_error() {
            let dir = tempfile::tempdir().unwrap();
            assert!(!tighten_key_file_perms(&dir.path().join("nope.toml"), true).unwrap());
        }

        /// The branch this whole change exists for. `/proc/self/stat` is world-readable
        /// (0444, so it looks like a tighten candidate) but its chmod always fails for an
        /// unprivileged process — a stand-in for the real cases: a read-only filesystem, a
        /// file owned by another user, a restrictive mount. Before this change the error was
        /// discarded by `let _ =`, leaving a key-bearing file readable beyond its owner with
        /// no signal at all.
        #[cfg(target_os = "linux")]
        #[test]
        fn a_chmod_that_fails_is_reported_rather_than_discarded() {
            let p = Path::new("/proc/self/stat");
            if !p.exists() {
                return; // no procfs (container without /proc) — nothing to assert
            }
            let err = tighten_key_file_perms(p, true)
                .expect_err("chmod on procfs must fail for an unprivileged process");
            assert!(
                matches!(
                    err.kind(),
                    std::io::ErrorKind::PermissionDenied | std::io::ErrorKind::Other
                ),
                "unexpected error kind: {err:?}"
            );
        }

        /// `load` must still succeed even when the tighten fails — fail-open is the whole
        /// point, the warning is the only new behavior.
        #[test]
        fn load_still_succeeds_when_the_file_holds_keys() {
            let dir = tempfile::tempdir().unwrap();
            let f = dir.path().join("config.toml");
            std::fs::write(&f, "[api_keys]\nopenai = \"sk-test\"\n").unwrap();
            std::fs::set_permissions(&f, std::fs::Permissions::from_mode(0o644)).unwrap();
            let cfg = load(&f).expect("load must not fail on a permissions problem");
            assert!(cfg.api_keys.has_any());
            assert_eq!(mode_of(&f), 0o600, "load tightens as a side effect");
        }
    }
}
