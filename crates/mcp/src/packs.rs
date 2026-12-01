//! Context Pack tools: `list_packs`, `get_pack`, `export_pack`, `create_pack`,
//! `add_pack_paths`, `remove_pack_paths`, `delete_pack`, and `search_pack`.

use rmcp::{
    handler::server::wrapper::Parameters, model::CallToolResult, tool, tool_router, ErrorData,
};
use serde::Deserialize;

use indexa_core::{config::HybridMode, store::Store};

use crate::{mcp_err, ok_text, record_usage, IndexaMcp};

#[derive(Debug, Deserialize, schemars::JsonSchema)]
pub struct GetPackParams {
    /// Name of the Context Pack to retrieve (case-insensitive).
    pub name: String,
}

#[derive(Debug, Deserialize, schemars::JsonSchema)]
pub struct ExportPackParams {
    /// Name of the Context Pack to export (case-insensitive).
    pub name: String,
    /// Output format: `xml` (default), `md`, `json`, or `okf` (4.2 — an OKF v0.1 knowledge
    /// bundle: one Markdown file per summarized item with YAML frontmatter, plus
    /// `index.md`/`log.md`, concatenated here with `--- file: <path> ---` separators since
    /// this tool returns one string — for a real directory bundle use the CLI
    /// `indexa pack export --format okf --out <dir>`).
    #[serde(default)]
    pub format: Option<String>,
    /// Maximum tree depth per path (0 = top summary only). Omit for full depth.
    #[serde(default)]
    pub depth: Option<usize>,
    /// Emit a code-skeleton view (symbol signatures, bodies elided) instead of prose summaries —
    /// far fewer tokens for handing code structure to a model. Reads indexed chunks.
    #[serde(default)]
    pub signatures: Option<bool>,
    /// Relational slice: keep only files modified within this window (e.g. `7d`, `12h`, `90m`,
    /// `3600s`). Combine with `category` to intersect. Omit for no recency filter.
    #[serde(default)]
    pub changed_since: Option<String>,
    /// Relational slice: keep only files in this classification category (e.g. `code`, `docs`).
    /// Combine with `changed_since` to intersect. Omit for no category filter.
    #[serde(default)]
    pub category: Option<String>,
    /// Append a call-graph section (which files relate to which) for the pack's paths, capped
    /// at 200 heaviest edges. Default false.
    #[serde(default)]
    pub include_graph: bool,
    /// With `include_graph`: `"text"` (per-format list, default) or `"mermaid"` (a fenced
    /// mermaid flowchart block — pure text, renders natively in most AI tools/viewers).
    #[serde(default)]
    pub graph_format: Option<String>,
    /// Preview only: report the estimated token/byte cost (same redaction + rendering
    /// pipeline a real export uses) instead of the full rendered body. Not supported with
    /// `format: "okf"` (a multi-file bundle, not a single sized artifact). Default false.
    #[serde(default)]
    pub dry_run: bool,
}

#[derive(Debug, Deserialize, schemars::JsonSchema)]
pub struct CreatePackMcpParams {
    /// Pack name (must be unique).
    pub name: String,
    /// Optional short description.
    #[serde(default)]
    pub description: Option<String>,
}

#[derive(Debug, Deserialize, schemars::JsonSchema)]
pub struct PackPathsParams {
    /// Pack name (case-insensitive).
    pub name: String,
    /// List of absolute file or directory paths.
    pub paths: Vec<String>,
}

#[derive(Debug, Deserialize, schemars::JsonSchema)]
pub struct DeletePackMcpParams {
    /// Pack name to delete (case-insensitive). Does not remove indexed files.
    pub name: String,
}

#[derive(Debug, Deserialize, schemars::JsonSchema)]
pub struct SearchPackParams {
    /// Pack name to search within (case-insensitive).
    pub name: String,
    /// Keyword / semantic query.
    pub query: String,
    /// Max results (default 20).
    #[serde(default)]
    pub limit: Option<usize>,
}

#[tool_router(router = router_packs, vis = "pub(crate)")]
impl IndexaMcp {
    /// List all Context Packs with their path counts.
    #[tool(
        description = "List all Context Packs — named, cross-directory context bundles. \
                       Returns each pack's name, description, and path count. \
                       Use `get_pack` to see the paths inside a specific pack, \
                       or `export_pack` to render its content for an AI tool.",
        annotations(read_only_hint = true)
    )]
    pub(crate) async fn list_packs(&self) -> Result<CallToolResult, ErrorData> {
        let store = self.store()?;
        let packs = store.list_packs().map_err(mcp_err)?;
        if packs.is_empty() {
            return Ok(ok_text(
                "No Context Packs yet. Create one with: indexa pack create \"<name>\"",
            ));
        }
        let lines: Vec<String> = packs
            .iter()
            .map(|p| {
                let desc = p
                    .description
                    .as_deref()
                    .map(|d| format!(" — {d}"))
                    .unwrap_or_default();
                format!("{}{} ({} paths)", p.name, desc, p.path_count)
            })
            .collect();
        Ok(ok_text(format!(
            "{} pack(s):\n\n{}",
            packs.len(),
            lines.join("\n")
        )))
    }

    /// Show the paths inside a named Context Pack.
    #[tool(
        description = "Show the file/directory paths contained in a named Context Pack. \
                       Use `export_pack` to render the full summarised content.",
        annotations(read_only_hint = true)
    )]
    pub(crate) async fn get_pack(
        &self,
        params: Parameters<GetPackParams>,
    ) -> Result<CallToolResult, ErrorData> {
        let GetPackParams { name } = params.0;
        let store = self.store()?;
        let pack = store
            .pack_by_name(&name)
            .map_err(mcp_err)?
            .ok_or_else(|| mcp_err(format!("no pack named \"{name}\"")))?;
        let paths = store.pack_paths(&pack.id).map_err(mcp_err)?;
        if paths.is_empty() {
            return Ok(ok_text(format!(
                "Pack \"{name}\" is empty. Add paths with: indexa pack add \"{name}\" <paths…>"
            )));
        }
        Ok(ok_text(format!(
            "Pack \"{name}\" ({} paths):\n\n{}",
            paths.len(),
            paths.join("\n")
        )))
    }

    /// Export a Context Pack as XML, Markdown, JSON, or an OKF bundle — ready to paste into
    /// any AI tool, or hand to any OKF-aware tool.
    #[tool(
        description = "Export a Context Pack as a self-contained context file (XML by default, \
                       also Markdown or JSON). Each path in the pack is rendered with its \
                       hierarchical summary tree. Optionally slice with `changed_since` \
                       (e.g. '7d') and/or `category` (e.g. 'code'). Set `include_graph: true` \
                       to append a call-graph section (`graph_format: \"mermaid\"` for a fenced \
                       diagram block instead of a per-format list). Set `format: \"okf\"` for an \
                       OKF v0.1 knowledge bundle (one Markdown file per item with YAML \
                       frontmatter, plus an index.md/log.md changelog) consumable by other \
                       OKF-aware tools — concatenated here with `--- file: <path> ---` \
                       separators (for a real directory bundle, use the CLI `indexa pack \
                       export --format okf --out <dir>`). Set `dry_run: true` to get back only \
                       an estimated token/byte cost instead of the full body — handy for sizing \
                       an export before committing to it (not supported with `format: \"okf\"`). \
                       Ideal for giving an AI tool focused context on a specific topic (e.g. \
                       'Auth', 'Tax 2025', 'Client X').",
        annotations(read_only_hint = true)
    )]
    pub(crate) async fn export_pack(
        &self,
        params: Parameters<ExportPackParams>,
    ) -> Result<CallToolResult, ErrorData> {
        let ExportPackParams {
            name,
            format,
            depth,
            signatures,
            changed_since,
            category,
            include_graph,
            graph_format,
            dry_run,
        } = params.0;
        let mut store = self.store()?;
        let fmt = format.as_deref().unwrap_or("xml");
        let buf = export_pack_body(
            &store,
            &name,
            fmt,
            depth,
            signatures.unwrap_or(false),
            changed_since.as_deref(),
            category.as_deref(),
            include_graph,
            graph_format.as_deref().unwrap_or("text"),
            dry_run,
            Some(&self.config.embedding.model),
        )?;
        // A dry run reports size only — nothing was actually exported, so it skips the
        // "exported" pack event and the usage/savings telemetry a real export records below.
        if dry_run {
            return Ok(ok_text(buf));
        }
        // Record the export (4.1) — best-effort, a history-write hiccup must never fail an
        // otherwise-successful export. Also record savings telemetry (like every other
        // retrieval/export tool) — the export (buf) vs. the counterfactual of reading every
        // pack file whole. Both best-effort — a failed lookup just records a zero counterfactual.
        let counterfactual = if let Ok(Some(pack)) = store.pack_by_name(&name) {
            let _ = store.record_pack_exported(&pack.id, fmt);
            let paths = store.pack_paths(&pack.id).unwrap_or_default();
            let refs: Vec<&str> = paths.iter().map(|s| s.as_str()).collect();
            store.counterfactual_bytes_for_paths(&refs).unwrap_or(0)
        } else {
            0
        };
        record_usage(
            &mut store,
            "export_pack",
            buf.len(),
            counterfactual,
            indexa_query::impact::BASIS_RENDERED_RESPONSE,
        );
        Ok(ok_text(buf))
    }

    // ── Context Pack mutations ─────────────────────────────────────────────────

    /// Create a new (empty) Context Pack.
    #[tool(
        description = "Create a new named Context Pack. Packs are cross-directory context \
                       bundles you can populate with `add_pack_paths` and export for any AI tool.",
        annotations(read_only_hint = false, destructive_hint = false)
    )]
    pub(crate) async fn create_pack(
        &self,
        params: Parameters<CreatePackMcpParams>,
    ) -> Result<CallToolResult, ErrorData> {
        let CreatePackMcpParams { name, description } = params.0;
        let mut store = Store::open(&self.db_path).map_err(mcp_err)?;
        let id = store
            .create_pack(&name, description.as_deref())
            .map_err(mcp_err)?;
        Ok(ok_text(format!(
            "Created pack \"{name}\" (id: {id}). \
             Add paths with `add_pack_paths`."
        )))
    }

    /// Add paths to an existing Context Pack.
    #[tool(
        description = "Add one or more file or directory paths to a named Context Pack. \
                       Duplicate paths are silently ignored (idempotent).",
        annotations(read_only_hint = false, destructive_hint = false)
    )]
    pub(crate) async fn add_pack_paths(
        &self,
        params: Parameters<PackPathsParams>,
    ) -> Result<CallToolResult, ErrorData> {
        let PackPathsParams { name, paths } = params.0;
        let mut store = Store::open(&self.db_path).map_err(mcp_err)?;
        let pack = store
            .pack_by_name(&name)
            .map_err(mcp_err)?
            .ok_or_else(|| mcp_err(format!("no pack named \"{name}\"")))?;
        let count = paths.len();
        store.add_pack_paths(&pack.id, &paths).map_err(mcp_err)?;
        Ok(ok_text(format!(
            "Added {count} path{} to pack \"{name}\".",
            if count == 1 { "" } else { "s" }
        )))
    }

    /// Remove paths from a Context Pack.
    #[tool(
        description = "Remove specific paths from a named Context Pack. \
                       Non-existent paths are silently ignored. Indexed files are not deleted.",
        annotations(read_only_hint = false, destructive_hint = true)
    )]
    pub(crate) async fn remove_pack_paths(
        &self,
        params: Parameters<PackPathsParams>,
    ) -> Result<CallToolResult, ErrorData> {
        let PackPathsParams { name, paths } = params.0;
        let mut store = Store::open(&self.db_path).map_err(mcp_err)?;
        let pack = store
            .pack_by_name(&name)
            .map_err(mcp_err)?
            .ok_or_else(|| mcp_err(format!("no pack named \"{name}\"")))?;
        let count = paths.len();
        store.remove_pack_paths(&pack.id, &paths).map_err(mcp_err)?;
        Ok(ok_text(format!(
            "Removed {count} path{} from pack \"{name}\".",
            if count == 1 { "" } else { "s" }
        )))
    }

    /// Delete a Context Pack (indexed files are untouched).
    #[tool(
        description = "Delete a Context Pack and all its path associations. \
                       Does not remove indexed files from the index.",
        annotations(read_only_hint = false, destructive_hint = true)
    )]
    pub(crate) async fn delete_pack(
        &self,
        params: Parameters<DeletePackMcpParams>,
    ) -> Result<CallToolResult, ErrorData> {
        let DeletePackMcpParams { name } = params.0;
        let mut store = Store::open(&self.db_path).map_err(mcp_err)?;
        let pack = store
            .pack_by_name(&name)
            .map_err(mcp_err)?
            .ok_or_else(|| mcp_err(format!("no pack named \"{name}\"")))?;
        store.delete_pack(&pack.id).map_err(mcp_err)?;
        Ok(ok_text(format!("Deleted pack \"{name}\".")))
    }

    /// Search indexed content scoped to the paths in a Context Pack.
    #[tool(
        description = "Search chunk content restricted to the file/directory paths inside a \
                       named Context Pack. Returns matching chunks with path, heading, and snippet; \
                       each hit shows `#N` (the chunk seq) to pass to `get_chunk_context`. \
                       Ideal for querying focused topic bundles (e.g. 'Auth', 'Tax 2025').",
        annotations(read_only_hint = true)
    )]
    pub(crate) async fn search_pack(
        &self,
        params: Parameters<SearchPackParams>,
    ) -> Result<CallToolResult, ErrorData> {
        let SearchPackParams { name, query, limit } = params.0;
        let limit = limit.unwrap_or(20).min(100);

        let embedding = self.embedder.embed(&query).await.ok();
        let mut store = self.store()?;

        let pack = store
            .pack_by_name(&name)
            .map_err(mcp_err)?
            .ok_or_else(|| mcp_err(format!("no pack named \"{name}\"")))?;
        let paths = store.pack_paths(&pack.id).map_err(mcp_err)?;
        if paths.is_empty() {
            return Ok(ok_text(format!("Pack \"{name}\" is empty.")));
        }

        // Search once per pack path prefix, then merge by RRF score.
        let per_scope = (limit * 2).max(10);
        let mut all_hits: Vec<indexa_core::store::SearchHit> = Vec::new();
        for root in &paths {
            let scope = root.as_str();
            if let Ok(mut hits) = store.hybrid_search(
                &query,
                embedding.as_deref(),
                &HybridMode::Rrf,
                Some(scope),
                per_scope,
                60.0,
            ) {
                all_hits.append(&mut hits);
            }
        }

        // Deduplicate by (entry_path, seq) keeping highest rrf_score, then take top limit.
        all_hits.sort_by(|a, b| {
            b.rrf_score
                .partial_cmp(&a.rrf_score)
                .unwrap_or(std::cmp::Ordering::Equal)
        });
        let mut seen = std::collections::HashSet::new();
        let hits: Vec<_> = all_hits
            .into_iter()
            .filter(|h| seen.insert(format!("{}:{}", h.entry_path, h.seq)))
            .take(limit)
            .collect();

        if hits.is_empty() {
            return Ok(ok_text(format!(
                "No results for '{query}' within pack \"{name}\"."
            )));
        }
        let body = hits
            .iter()
            .map(|h| {
                let heading = if h.heading.is_empty() {
                    String::new()
                } else {
                    format!(" [{}]", h.heading)
                };
                let snippet: String = h.text.chars().take(120).collect();
                format!("{}{} #{}\n  {}", h.entry_path, heading, h.seq, snippet)
            })
            .collect::<Vec<_>>()
            .join("\n\n");
        let out = format!("{} result(s) in pack \"{name}\":\n\n{body}", hits.len());
        // Savings telemetry (like every other retrieval tool): the snippets served vs. reading
        // the matched files whole. Best-effort; a lookup failure records a zero counterfactual.
        let paths: Vec<&str> = hits.iter().map(|h| h.entry_path.as_str()).collect();
        let counterfactual = store.counterfactual_bytes_for_paths(&paths).unwrap_or(0);
        record_usage(
            &mut store,
            "search_pack",
            out.len(),
            counterfactual,
            indexa_query::impact::BASIS_RENDERED_RESPONSE,
        );
        Ok(ok_text(out))
    }
}

/// Render a Context Pack to a single string in `format` (`xml` | `md` | `json`), with
/// `redact_secrets` applied — the shared body for the `export_pack` tool, the
/// `indexa://pack/{name}` resource, and the `pack-context` prompt (one redaction site).
#[allow(clippy::too_many_arguments)]
pub(crate) fn export_pack_body(
    store: &Store,
    name: &str,
    format: &str,
    depth: Option<usize>,
    signatures: bool,
    changed_since: Option<&str>,
    category: Option<&str>,
    include_graph: bool,
    graph_format: &str,
    dry_run: bool,
    embed_model: Option<&str>,
) -> Result<String, ErrorData> {
    use indexa_query::{
        build_export_filter, build_tree, dry_run_report, prune_tree, redact::redact_secrets,
        relabel_pack_redaction_markers, render_graph, render_graph_mermaid, render_json,
        render_markdown, render_pinned_item, render_signatures, render_xml,
    };
    use std::time::{SystemTime, UNIX_EPOCH};

    let now_secs: i64 = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0);
    let now = now_secs.to_string();

    let pack = store
        .pack_by_name(name)
        .map_err(mcp_err)?
        .ok_or_else(|| mcp_err(format!("no pack named \"{name}\"")))?;
    // Per-item inclusion mode (v0.78): `items` carries each member's mode/pinned snapshot;
    // `paths` is kept alongside for the call sites below that are deliberately mode-agnostic
    // (OKF bundling, `--signatures`, the `--include-graph` scope).
    let items = store.pack_item_records(&pack.id).map_err(mcp_err)?;
    let paths: Vec<String> = items.iter().map(|i| i.path.clone()).collect();
    if paths.is_empty() {
        return Err(mcp_err(format!(
            "pack \"{name}\" is empty — add paths first with: indexa pack add \"{name}\" <paths…>"
        )));
    }

    if dry_run && format == "okf" {
        return Err(mcp_err(
            "dry_run is not supported with format: \"okf\" (a multi-file bundle, not a single \
             sized artifact) — drop dry_run, or preview a different format.",
        ));
    }

    // 4.2 — OKF bundle: a directory-shaped artifact doesn't fit the single-string return of
    // every other format, so the MCP surface concatenates it with `--- file: <path> ---`
    // separators (documented in the tool description) instead of a real directory write —
    // that's the CLI's job (`indexa pack export --format okf --out <dir>`).
    if format == "okf" {
        let mut roots = Vec::new();
        for root_path in &paths {
            if let Some(tree) = build_tree(store, root_path, depth).map_err(mcp_err)? {
                roots.push(tree);
            }
        }
        if roots.is_empty() {
            return Err(mcp_err(format!(
                "no paths in pack \"{name}\" have summaries yet — run `indexa summarize <path>` first"
            )));
        }
        let events: Vec<(String, Option<String>, i64)> = store
            .pack_events(&pack.id)
            .map_err(mcp_err)?
            .into_iter()
            .map(|e| (e.event, e.detail, e.at))
            .collect();
        let bundle = indexa_query::render_okf_bundle(name, &roots, &events);
        let mut out = String::new();
        for (rel_path, content) in &bundle {
            out.push_str(&format!("--- file: {rel_path} ---\n"));
            out.push_str(content);
            out.push('\n');
        }
        let (redacted, _) = redact_secrets(&out);
        return Ok(redacted);
    }

    // Relational slice (v0.58/v0.60): same filters as CLI `pack export` and web `/api/packs/:name/export`,
    // shared via build_export_filter. `None` ⇒ export the whole pack (byte-identical to before).
    let allow = build_export_filter(store, changed_since, category, now_secs).map_err(mcp_err)?;

    let is_xml = format != "md" && format != "markdown" && format != "json";
    let mut buf = String::new();
    if is_xml {
        // Freshness (G2b): same best-effort stat check the CLI/web export surfaces use (a stat
        // error must not fail an export that worked before) — confined to the XML path so
        // md/json exports (no wrapping header to hang the attribute off) don't pay the sweep.
        let stale_count = store
            .stale_pack_paths_for_model(&pack.id, embed_model)
            .unwrap_or_default()
            .len();
        buf.push_str("<context pack=\"");
        buf.push_str(&indexa_core::text::xml_escape_attr(name));
        buf.push_str("\" generated=\"");
        buf.push_str(&now);
        buf.push_str("\" stale_files=\"");
        buf.push_str(&stale_count.to_string());
        buf.push_str("\">\n");
    }

    let mut exported = 0usize;
    for item in &items {
        let root_path = &item.path;
        // Per-item inclusion mode (v0.78): "pinned" renders the frozen L2 snapshot verbatim,
        // bypassing the live summaries tree, the relational slice, AND `signatures` entirely — a
        // pinned item deliberately no longer tracks anything live (--changed-since/category
        // filter, and code-signature extraction, all require re-deriving from the live chunk
        // store, which is exactly what pinning is meant to freeze against). This check MUST run
        // before the `signatures` branch below: a pinned item's whole point is a frozen,
        // reproducible snapshot, so it must never silently fall through to live content just
        // because `signatures: true` was requested. "reference" (and any legacy row, which
        // defaults to it) is the unchanged pre-existing behavior.
        if item.inclusion_mode == "pinned" {
            buf.push_str(&render_pinned_item(
                root_path,
                item.pinned_snapshot.as_deref(),
                format,
            ));
            buf.push('\n');
            exported += 1;
            continue;
        }
        if signatures {
            let mut chunks = store.code_chunks_under(root_path, 0).map_err(mcp_err)?;
            if let Some(a) = &allow {
                chunks.retain(|c| a.contains(&c.entry_path));
            }
            if chunks.is_empty() {
                continue;
            }
            buf.push_str(&render_signatures(&chunks, format, true));
            buf.push('\n');
            exported += 1;
            continue;
        }
        let tree = build_tree(store, root_path, depth).map_err(mcp_err)?;
        let Some(tree) = tree else { continue };
        // Apply the relational slice; skip a path that matched nothing.
        let tree = match &allow {
            Some(a) => match prune_tree(tree, a) {
                Some(t) => t,
                None => continue,
            },
            None => tree,
        };
        let rendered = match format {
            "md" | "markdown" => render_markdown(&tree),
            "json" => render_json(&tree),
            _ => render_xml(&tree, &now),
        };
        buf.push_str(&rendered);
        buf.push('\n');
        exported += 1;
    }

    // Optional call-graph section (1.6): a single pack path scopes the graph to it; multiple
    // paths fall back to the whole-index scope ("/"), matching `indexa export --include-graph`.
    // Capped at 200 edges (the MCP `code_graph` tool's default).
    if include_graph {
        let scope = if paths.len() == 1 {
            paths[0].clone()
        } else {
            "/".to_owned()
        };
        if let Ok(graph) = store.code_graph(&scope, 200, false) {
            let section = if graph_format == "mermaid" {
                render_graph_mermaid(&graph)
            } else {
                render_graph(&graph, format)
            };
            buf.push_str(&section);
        }
    }

    if is_xml {
        buf.push_str("</context>\n");
    }

    if exported == 0 {
        let msg = if allow.is_some() {
            format!(
                "nothing in pack \"{name}\" matched the slice (changed_since / category) \
                 — widen it or drop the filter"
            )
        } else {
            let hint = if signatures {
                "have indexed code yet — run `indexa deep <path>` first"
            } else {
                "have summaries yet — run `indexa summarize <path>` or `indexa index <path>` first"
            };
            format!("no paths in pack \"{name}\" {hint}")
        };
        return Err(mcp_err(msg));
    }

    // Never hand a model a secret that slipped into the indexed content. The pack-only typed
    // label relabel (v0.78, `[REDACTED-<kind>]` → `[redacted:<kind>]`) runs strictly AFTER
    // redact_secrets, so its output/count (AGENTS.md's pinned "redact count" invariant) is
    // unchanged — this only reformats marker text redact_secrets already produced.
    let (buf, _redacted) = redact_secrets(&buf);
    let buf = relabel_pack_redaction_markers(&buf);

    // dry_run (v0.78): report the estimated size instead of the full body — nothing was
    // "delivered", so the caller (export_pack) skips the exported-event/usage telemetry it
    // otherwise records.
    if dry_run {
        let report = dry_run_report(&buf);
        return Ok(format!(
            "Dry run: pack \"{name}\" would export ~{} tokens ({} bytes) as {format} across {exported} item(s).",
            report.approx_tokens, report.bytes
        ));
    }

    Ok(buf)
}
