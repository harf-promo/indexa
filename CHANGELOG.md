# Changelog

How Indexa got sharper, release by release — every change that affects what you can do with it.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.1.0/),
and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [Unreleased]

### Added

- **`pack add-url` can fetch web pages through an explicit proxy (opt-in).** Set
  `[sources] proxy_url = "http://host:port"` in `config.toml` to route web-page fetches through
  that proxy; it is off by default and no environment variable turns it on. Every URL in the
  redirect chain is still checked before the proxy sees it (blocked IP literals,
  `localhost`/`.local`/metadata names, the usual redirect cap), and each target hostname is
  resolved locally and refused if it points at a private, loopback, link-local or metadata
  address; a name that does not resolve locally fails the fetch. The connection is pinned to the
  checked address: the proxy gets `CONNECT <checked-ip>:<port>`, never the host name, so DNS
  rebinding at the proxy cannot reach another address; Indexa runs HTTP (and TLS, checked against
  the URL's host name) inside the tunnel. The proxy must allow `CONNECT`, including to port 80 for
  `http://` pages. A proxy URL the HTTP client would not use is refused, so a fetch never falls
  back to a direct connection. Each proxied fetch notes it on stderr, `indexa doctor` warns while it is set,
  the value is never printed with its credentials, and a config holding it is kept at `0600`.
  See docs/config.md.

### Changed

- **Config parse errors no longer quote the file.** `indexa` and the web UI's `GET /api/config`
  now report a malformed `config.toml` by path, line and column only, with a fixed message and
  none of the parser's text, so a stored key or proxy password can never appear in the error.

### Fixed

- **Web: streamed answers render once per frame and are announced when complete.** Job cards and
  warning rows are keyboard-operable with a visible focus ring; file-preview and log-tail disk
  operations run on blocking workers, and Markdown code-block placeholders remain text-source
  escapes instead of literal NUL bytes.
- **Security: web jobs and watches stay inside indexed roots; LAN auth and update/watch races are hardened.**
  Job paths and watch starts use canonical indexed-root paths, the LAN token is removed from the
  address bar and attached only to exact same-origin API requests, malformed Origin headers fail
  closed, IPv6 listener URLs are bracketed, and stale watch/update commands cannot affect a new
  session or prompt.
- **Security: git run inside an indexed directory no longer executes that repo's own config.**
  `changed_impact`, the worker's git-poll, co-change history and decision patch-ids ran plain
  `git`, so a `.git/config` with `core.fsmonitor = <command>` (an extracted archive or a shared
  project folder) made `git diff` or `git status` run that command. Every git child now goes
  through `indexa_core::gitcmd::git_command()`, which sets `core.fsmonitor=false` and
  `core.hooksPath=/dev/null` on the command line.
- **A FIFO, socket or device node in an indexed tree no longer hangs indexing.** The walker
  recorded it as a size-0 file and the deep phase or a watch event then `open()`ed it, blocking
  the job or watch loop forever. The walker, `should_index_file` and `parse_guarded` now accept
  regular files only (symlink handling is unchanged).
- **Web: `/api/*` requests the browser marks `Sec-Fetch-Site: cross-site` are refused on a
  loopback bind.** A page on another site could make the local server do work (update check,
  export, Ollama calls) with a plain GET; CORS only hid the reply. Same-origin, same-site,
  `none` and header-less (curl, scripts) requests are unchanged.
- **Security: MCP `changed_impact` and `trigger_index` no longer pass caller input to a
  command line as an option.** `changed_impact` refused nothing before: a `scope` such as
  `--output=<file>` made `git diff` rewrite that file, and `root` could be any directory. It now
  rejects a ref that starts with `-`, passes it after `--end-of-options`, and requires `root` to be
  inside an indexed root. `trigger_index` could be handed `--config=<file>` as its `path`, which
  the `indexa index` child parsed as the global config flag; it now requires an existing absolute
  path and spawns the child with `--` before it.
- **Watch: a changed file's code graph is refreshed with its chunks.** `indexa watch` and the
  web watch sessions re-chunked an edited file but left its `edges` and `symbols` rows alone, and
  `deep` then skipped the file because its chunks were current, so `blast_radius`, `who_imports`
  and `changed_impact` answered from the pre-edit graph. Both paths now call
  `replace_file_code_graph` through a shared helper.
- **CI: pin the `release.yml` actions to full commit SHAs.** The release jobs that hold the
  updater signing key no longer run third-party actions from mutable tags.
- **Security: drop vulnerable `zip` 4.6.1 and 8.6.0 from both lockfiles.** The direct
  parser dependency moves 9.0.5 → 9.1.3 (above the 9.0.5 fix for GHSA-m665-v7pm-7grj).
  `candle-core` 0.11.1 replaces the 8.6.0 copy (it requires `zip` ^9.1.3), and
  `tauri-plugin-updater` 2.14.1 replaces the Windows-only 4.6.1 copy (it requires `zip` ^9).
  That clears the open critical and high `zip` advisories in `Cargo.lock` and
  `apps/indexa-desktop/Cargo.lock`.
- **Security: update pulldown-cmark to 0.13.5.** This resolves RUSTSEC-2026-0414, an
  exponential event-growth vulnerability in wikilink parsing.
- **Deep: refresh empty code graphs.** Re-deeping a file whose new parse has no imports or
  definitions now removes its previous graph edges and symbols instead of keeping stale results.
- **Watch: a renamed directory's files are re-indexed at their new paths.** Renaming or
  moving a directory inside a watched root used to drop its files from the old paths without
  indexing them at the new ones, because a directory rename is reported for the directory alone.
  The watcher now follows a directory create/rename with an update per file beneath it (skipping
  the scanner's prune dirs, once per file per batch). On macOS the old paths could also stay
  indexed: FSEvents' sticky "created" flag made the debouncer's file-ID cache fold the rename
  into a create at the destination, so the cache is no longer used.

## [0.81.0] — 2026-10-21

### Added

- **Video audio-track transcription — `[parsers.video] transcribe` (opt-in).** A video's
  speech is now searchable, not just its sampled frames. ffmpeg extracts the first audio track
  to 16 kHz mono WAV and the same whisper CLI + model as `[parsers.audio]` transcribes it into a
  `transcript` chunk that keeps whisper's segment timestamps (`[00:00:00.000 --> 00:00:03.120]
  …`), so a hit says where in the video the words were spoken. A video with no audio track is
  skipped quietly rather than warned about. Both `indexa deep` and the web deep job run it; the
  web Settings → Features panel has a toggle, and `indexa multimodal --enable` turns it on when
  ffmpeg and the whisper binary are present. Audio-file transcripts are unchanged (still plain
  text, no timestamps).

- **MCP memory tools — `memory_record`, `memory_search`, `memory_update` (53 → 56 tools).** An
  agent can now write durable claims and read them back across sessions. Two limits are enforced
  by the server rather than trusted to the caller: `author` is **forced** to agent, which is what
  caps confidence at 0.75 (the CLI defaults to operator; that single difference is the whole
  ceiling mechanism), and the response *says* when it clamped rather than silently lowering the
  number. And there is deliberately **no** agent-facing verify tool — an agent cannot
  independently confirm its own claim, and asking it to would just produce a second assertion
  from the same source, so verification stays operator authority via `indexa memory verify`. A
  test asserts no such tool exists, matching on a function definition rather than the word, since
  the module's own docs explain why it doesn't.
  `memory_search` joins `CORE_TOOL_NAMES`: an agent on the constrained profile still needs to
  know what it already worked out, or a bounded toolset silently forgets everything between
  sessions. `memory_record` is annotated non-destructive — it is additive and dedups, and never
  loses a claim. `memory_update` is annotated **destructive**: `supersede` keeps the original row
  and links it, but `retire` has no exposed undo (no `memory_unretire` tool, and re-recording the
  same text creates a fresh agent/unverified claim rather than restoring the retired row), and one
  annotation covers both actions, so the irreversible one governs. `memory_search` also composes
  its `query`/`paths`/`kinds`/`min_confidence` filters together instead of `paths` silently
  overriding `query`.
  The tool descriptions do real work: they tell an agent to pick `kind` honestly ("mislabelling
  an inference as an observation is how a memory store starts repeating your guesses back as
  facts") and to supersede a claim the moment it learns one was wrong, since a stale claim left
  in place is worse than never having recorded it.
  Also extracts `indexa_core::memory::source_hash` — the CLI and MCP had three inlined copies of
  the same read-and-hash snippet, which is exactly how the two `watch` implementations drifted
  apart.

- **Cross-language boundary scanner (`crates/parsers/src/boundaries.rs`).** Finds the two halves
  of a language boundary so a call graph no longer stops exactly where the interesting questions
  start: HTTP routes (`@app.post`, `.route(...)`, `app.get`, `HandleFunc`, `@PostMapping`,
  `[HttpGet]`) and their `fetch`/`axios`/`requests`/`WebSocket` callers, plus `#[wasm_bindgen]`
  and `extern "C"` exports and the JS imports that consume them. Path parameters normalize
  across five syntaxes — `{id}`, `<int:id>`, `:id`, `${id}`, `*` all collapse to the same key —
  and FFI names fold case and underscores, because wasm-bindgen renames `snake_case` to
  `camelCase` and matching literally reports every export as uncalled *and* every caller as
  calling nothing.
  Works on raw text rather than the AST, deliberately: a boundary **is** a string, and only the
  literal tells you which endpoint a handler answers.
  Three rules it will not break, each pinned by a test: a captured string that is not a path (a
  CSS selector, a MIME type, an event name) is **rejected** rather than stored as a key nothing
  can ever join; an unstated method is **never** coerced to GET, because a `fetch` whose options
  object is built elsewhere genuinely does not say; and every display path uses the spelling the
  source wrote, never the folded matching key — a filter that cannot find its own output is
  worse than no filter.
  This ships the scanner only: no storage, no CLI, no MCP tool, nothing wired into indexing.
  Adds a `regex` dependency edge to `crates/parsers` (already workspace-pinned and in the tree,
  so no new crate); `apps/indexa-desktop/Cargo.lock` updated by exactly that one edge, with no
  version float.
  A fourth rule closes a gap found in review: a client call's closing quote is not proof its
  argument ended there — `fetch("/api/users/" + userId)` was matching the leading literal and
  reporting a resolved `/api/users` key even though the path is built at runtime. The extractor
  now checks what follows the literal (skipping whitespace and comments, across line breaks) and
  records an **unresolved** (empty-key) boundary whenever the argument continues past the quote,
  preserving any stated method rather than inventing one.
  Two more review findings, same head: an FFI-flavored JS import (`import { x } from "./y.js"`)
  was matched by a bare `ffi` substring check, so `office.js`/`traffic.js` — which merely
  contain the letters — were misread as FFI modules; the specifier is now checked for `ffi` as
  its own token (not flanked by a letter) rather than anywhere in the filename. And
  `#[wasm_bindgen]` immediately above an explicit `pub extern "C" fn foo() {}` was reported
  twice — once by the attribute look-ahead, once by the separate `extern "C"` matcher on the
  same line — and is now deduplicated to one export. The case/underscore folding in `ffi_key`
  and the lowercasing in `normalise_path` are unchanged: both are deliberate, documented,
  test-pinned heuristic choices (a real risk of over-joining `foo_bar`/`foobar` or
  `/Users`/`/users`), not defects, and are accepted as-is for this PR.
  A fifth finding, from re-review of the fourth: `literal_argument_ends_here` only runs once a
  leading literal has already matched, so a client call whose first argument isn't a literal at
  all — `fetch(url)`, `fetch(baseUrl + "/api/users")`, `axios.get(endpoint)`,
  `requests.post(base + path)`, `new WebSocket(wsUrl)` — matched none of the `## clients`
  patterns and produced no boundary whatsoever, not even an unresolved one, silently dropping
  the call instead of flagging it. A second, narrower set of client-call-head patterns now
  fires only when the primary literal-leading patterns didn't already match a given call, and
  reads the first argument's source text with a bounded forward scan (depth-tracked parens and
  quoted substrings, no backtracking, no regex) rather than approximating a path from it,
  recording an unresolved Http/Consumes boundary with an empty key and any stated method
  preserved. Table-tested against the five reported shapes plus a literal-leading positive
  control proving the fallback cannot shadow or double-count a call the primary patterns already
  read correctly.

- **Recorded memories can be offered to `ask` — opt-in, `[memory] retrieval = false` by default.**
  When enabled, live claims are rendered as a labelled `RECORDED MEMORY` block ahead of the
  numbered excerpts, each line carrying its kind, confidence, whether it was ever checked, and
  where it came from, under a header telling the model these are *not* retrieved file content and
  must never be cited. They are **never fused into the citation list** — that separation is the
  whole point, because a trust boundary cannot be drawn around a claim that has already been
  given a citation number next to real source. Claims that failed verification, were retired, or
  whose validity window has closed are never offered at any setting; `inferred` and `hypothesis`
  are excluded by default, since feeding a model its own unverified guesses back as context is
  how a memory system compounds its own mistakes.
  The block's byte budget comes **out of** `[retrieval] context_budget` before the project
  overview is sized, so enabling it trades source bytes for claim bytes rather than growing the
  prompt. `retrieve()` — the ranking path — is not touched at all, so the retrieval eval gate is
  unaffected by construction; confirmed empirically by running `indexa eval` over
  `fixtures/self-golden.json` with claims seeded in the store and the flag off then on, which
  produced identical hit rate, MRR, recall, nDCG and precision (1.00 / 0.838 / 0.96 / 0.835 /
  0.34), and by diffing a real `ask --no-synthesize` slice, where the block appears above the
  excerpts and `[1]`/`[2]`/`[3]` stay unshifted.
  `QaConfig::from_retrieval` became `QaConfig::from_config` and now takes the whole `Config`: the
  Q&A pipeline reads `[memory]` as well as `[retrieval]`, and a second constructor call would
  have been exactly the per-surface divergence that one-constructor rule exists to prevent.

- **`indexa memory` — record and query durable claims.** The operator surface over the memory
  store: `add` · `list` · `show` · `search` · `verify` · `supersede` · `retire` · `expire` ·
  `decay` · `reflect` · `adopt-annotations`.
  `verify` re-hashes a claim's source file and compares it against the hash taken when the claim
  was made — unchanged marks it verified, changed marks it failed and drops it from retrieval
  with a `supersede` hint, and a *missing* source is explicitly **not** a failure, because a
  claim about a deleted file ("we removed X because Y") is often the most valuable thing in the
  store. `supersede` re-hashes the source at replacement time rather than inheriting a stale
  hash, so the corrected claim is immediately verifiable. `reflect` reports two things and
  resolves neither: subjects carrying both a trusted and a speculative claim, and claims whose
  source file has moved on — which of two conflicting claims is right is a judgment call, and
  silently picking one is how a memory store starts lying. `adopt-annotations` is a one-shot,
  idempotent import of existing `record_decision` ledger annotations, recorded at 0.6 confidence
  so adopting one doesn't launder an unchecked agent note into a confident claim; the ledger
  rows are never modified.
  The CLI defaults to **operator** authorship, so a claim you type may carry full confidence;
  `--as-agent` opts into the 0.75 ceiling, and the write path *says* when it clamped rather than
  quietly lowering the number. `--verify-cmd` is stored and printed but only ever executed by
  `memory verify --run`, bounded by a timeout — a memory can arrive from an imported pack, so
  its command string is untrusted input. `decay` is operator-invoked, ages only unverified
  `inferred`/`hypothesis`, and never deletes.
  `ask` does not read memories in this release — retrieval integration is separate and ships
  default-off.

- **Typed durable memory — the storage layer.** Indexa can now hold *claims*, not just indexed
  content: a new `memories` table plus `crate::memory`'s domain types. Every memory carries a
  **kind** (`observed` · `stated` · `inferred` · `recalled` · `hypothesis`), a confidence, the
  source path and the SHA-256 of that source at the time the claim was made, an optional command
  that re-checks it, a verification status, free-form tags, a revision chain, and a **bitemporal**
  validity window — `valid_from`/`valid_to` record when the *claim* was true, separately from
  `created_at`/`updated_at`, which record when Indexa was told. The taxonomy is the point: it
  stops "the suite passes on aarch64" and "I think this is why the test is flaky" from being
  retrieved as though they were the same sort of claim.
  This PR ships storage only — no CLI, MCP or web surface yet, and nothing reads memories into
  retrieval.
  Four contracts are enforced in code and pinned by tests: **decay** touches only *unverified*
  `inferred`/`hypothesis` rows, lowers confidence to a floor and marks them `aged`, **never
  deletes**, and never runs on a schedule; an **agent-authored** memory is capped at 0.75
  confidence (only a human or a passing verification lifts a claim above that), and the write
  path reports the clamp rather than applying it silently; `verify_cmd` is **stored and printed,
  never executed** by this layer or the MCP surface — memories are meant to travel in Context
  Packs, so an index that shelled out stored strings on read would turn "import a colleague's
  pack" into remote code execution; and memories are **not orphan-pruned**, because a note
  explaining why a file was removed is at its most valuable exactly when that file is gone.
  Deliberately a separate table from the Decision Ledger rather than a new `decision_type` —
  the ledger's schema is structurally a Q&A (one open row per subject, a crash-safe projection
  contract, GC of resolved rows, a candidate list), and an agent that learned "memory lives in
  the ledger" would start *answering* memories as if they were open questions.
  `SCHEMA_VERSION` 10 → 11; existing databases migrate in place on the next open.

### Changed

- **`indexa weight apply` and `indexa pack create --auto` now require `--yes` in a
  non-interactive session** instead of silently proceeding. Both prompted on a terminal but
  treated "no terminal" as a *yes* — `pack.rs` said so outright with a `// non-interactive:
  accept` comment — so a cron job, CI step, or piped wrapper applied recency weights (which
  change search ranking) or auto-populated a pack with semantically-guessed paths, with no
  confirmation of any kind and nothing in the output to distinguish that from a human agreeing.
  `indexa update` already refused in this situation, because self-replacing the running binary
  made the stakes obvious first. All three now share one `helpers::confirm_or_bail` — `--yes`
  proceeds, a terminal prompts, no terminal without `--yes` refuses with a message naming what
  it refused and how to proceed — so a fourth command cannot diverge again.
  **This is a breaking change for existing non-interactive callers of those two commands**;
  the fix is to pass `--yes`, which now means what its help text says. The `--yes` help on all
  three commands was reworded to state the requirement rather than describe it as merely
  "skipping a prompt".

- **`pack add-url` no longer fetches web pages through `HTTP_PROXY` / `HTTPS_PROXY` /
  `ALL_PROXY`.** The SSRF-guarded client is now built with `.no_proxy()`. A proxy
  resolves the target host itself, out of the guard's sight, so honouring one would let any
  proxy user bypass the rebinding fix below entirely; disabling it is the fail-closed choice.
  **This breaks `pack add-url <pack> <web-page-url>` for anyone behind a mandatory outbound proxy**: the direct
  connection fails or times out, and that error now names the proxy variable it found and says
  web-page fetches make direct connections only. Only the
  generic web-page path uses the guarded client: GitHub issue/PR URLs still go through the
  GitHub API client, and every other outbound request keeps its proxy behaviour. An explicit
  opt-in that re-enables a proxy and accepts the weaker guard is a possible
  follow-up, not part of this change.

### Fixed

- **The web scan job's prune warning reports every swept count, and `indexa rm` finds
  canonicalized paths.** The scan job's self-heal prune printed only chunks and summaries, so a
  sweep that removed only edges, note anchors or co-change pairs read "pruned 0 orphaned
  chunk(s) and 0 summary(ies)"; it now uses the same `OrphanCounts::summary` wording as
  `indexa prune` and the MCP `prune` tool. `indexa rm` (plain and `-r`) matched paths only as
  typed, while scanned roots are stored canonicalized, so `rm ./src` or a path through a symlink
  removed nothing; a path that matches nothing as typed now resolves to its canonical form. The
  literal path still wins when it matches, and the target is decided before anything is deleted:
  the `-r` prompt and its non-interactive refusal name the path that will actually go and its
  entry count, and say "`<typed>` resolves to `<canonical>`" when they differ. Like `rm` on
  disk, a plain `rm` does not follow a symlink in the last path component: removing an unindexed
  link's indexed target prompts on a terminal and otherwise needs `--yes`. `rm -r` on `/`, a
  drive root, or an empty or blank path (a prefix of every entry) is refused without `--yes`,
  even on a terminal, and a recursive miss reports "Not found in index" instead of "(0 entries)".

- **`indexa rm -r` confirms before dropping a subtree, and prune reports everything it sweeps.**
  `rm -r` deleted every entry, chunk and summary under each path with no confirmation of any
  kind. It now follows the same rule as `update`, `weight apply` and `pack create --auto`: an
  interactive session prompts, `-y`/`--yes` skips the prompt, and a non-interactive session
  without `--yes` refuses before touching the index. A plain `rm` of named entries is unchanged.
  `indexa prune` (dry-run and real) and the MCP `prune` tool now also print the edge,
  note-anchor and co-change counts that the sweep has deleted since the full orphan prune, from
  one shared `OrphanCounts::summary`.

- **Four stale or unbacked product claims in the docs, and a guard so one of them can't recur.**
  `ROADMAP.md`'s v0.13 milestone — marked `(shipped — v0.15.0)` — listed *"First-party plugin:
  browser history indexer (opt-in)"*, which no code has ever backed (`grep -ri
  'browser.history\|BrowserHistory'` finds nothing). It's now recorded as considered-not-built,
  with the reason: the plugin SDK is a compile-time Rust extension point, so a first-party plugin
  would ship as a separate crate rather than inside the stock binary. `README.md` listed the
  remote plugin directory under *What's coming* although `plugin list --refresh` had already
  shipped in 0.80.0. `ROADMAP.md`'s "Local multimodal understanding" section carried no
  `(shipped)` marker at all despite image captioning, audio transcription and video-frame
  captioning all being implemented and config-gated — it now marks each of the three
  individually, and states plainly that a video *audio-track transcript* is the one part still
  not built. `docs/COMPETITIVE.md` was stamped v0.77.0 against a v0.80.3 tree, three minor
  releases of shipped features behind, while telling the reader that stamp is what bounds its
  accuracy; it's restamped and names what shipped in between. New test
  `competitive_snapshot_stamp_tracks_the_workspace_minor_version` asserts that stamp matches the
  workspace version at minor precision — a patch release won't force a competitive re-read, but a
  minor bump means features shipped and the page is worth re-checking.

- **Two web handlers no longer stall the entire local server while they run.** The web server
  shares one `Arc<Mutex<Store>>`, and `GET /api/packs/{name}/export` held it across a freshness
  stat sweep over every pack member *plus* a per-item `build_tree` + render loop, while
  `GET /api/map/treemap` held it across `all_coverage_entries()` — a full walk of every indexed
  entry. For as long as either ran, every other request on `:7620` (the health check, SSE
  polling, the Activity drawer, the sidebar) was blocked on that one mutex; on a large index or
  a large pack that is seconds, not milliseconds. Both now run on a fresh, short-lived
  connection inside `spawn_blocking`, which is the discipline `handlers/graph.rs` and
  `handlers/insights_handler.rs` already used — the pack-export handler's own comment had
  conceded the point ("accepted rather than restructuring this handler more broadly"). The
  rendering itself is unchanged; it moved wholesale into a synchronous `export_pack_response`.
  Separately, `all_coverage_entries` traded its per-row correlated
  `(SELECT COUNT(*) FROM chunks WHERE entry_path = e.path)` — one lookup for *every* `entries`
  row, on a query the Map tab issues on every load — for a single grouped `LEFT JOIN` covered by
  `idx_chunks_path`; output is row-for-row identical (a file with no chunks read `0` before and
  `COALESCE`s to `0` now). Regression tests: `pack_export_and_treemap_do_not_need_the_shared_store_mutex`
  holds the shared lock for the duration of both requests and asserts each still answers (pre-fix
  both block until the 5s timeout), and `all_coverage_entries_grouped_join_matches_the_correlated_form`
  compares the new query against the old one row-for-row on a seeded index.
- **`indexa watch` no longer degrades search silently.** When the embedder was unreachable
  mid-watch, `embedder.embed(...).await.ok()` threw the error away and stored the chunk with no
  vector — so that file quietly dropped out of dense retrieval, findable only by BM25, with no
  log line anywhere. The web server's identical code path
  (`crates/web/src/handlers/watch.rs`) has warned on this for a while, with the comment *"a
  silently-unembedded chunk degrades search invisibly"*; the CLI path had diverged. Failing open
  is unchanged and correct — the chunk is still stored — but each failure now warns with the path
  and chunk index, and the per-file `re-indexed:` line reports how many chunks went in without
  embeddings and what to do about it. Two `Store::open` failures in the same loop were also
  swallowed by a bare `if let Ok(...)` with no `else`: a locked, corrupted or permission-denied
  index dropped that file's update (or deletion) on the floor with no signal at all; both now
  warn and say explicitly that the change was not indexed. The embed loop moved into a
  `build_chunk_records` seam — the absence of which is why the two implementations diverged —
  covered by three new tests.
- **The "tokens saved" per-basis split finally covers the MCP surface.** `tool_usage` rows carry
  a `served_basis` tag saying what `bytes_served` actually measured, because surfaces count
  differently — but `crates/mcp`'s `record_usage` still delegated to the untagged
  `record_tool_usage`, so **every** MCP row aggregated as `unspecified`. On a real index that is
  the majority of rows, which made the per-basis split on `indexa status` and `/api/impact`
  unreconcilable and left "show the math" unable to explain itself. CHANGELOG has carried this
  as a deferred follow-up since the `served_basis` column landed. All eight MCP recording sites
  now tag their row: `search`, `get_summary`, `get_chunk_context`, `ask`, `read_file`,
  `export_pack` and `search_pack` as `rendered_response`; `ask_catalog` as `answer_text`, which
  is what `BASIS_ANSWER_TEXT`'s own doc comment already said it was for. `record_usage` takes
  the basis as a required parameter (not a defaulted one), and a structural test rejects any
  future call to the untagged store method anywhere in the crate.
- **`indexa plugin list` no longer advertises a crate that doesn't exist.** The shipped plugin
  directory (`crates/parsers/plugins.toml`) contained exactly one `[[plugin]]` entry — a
  template, `example-plugin` / `indexa-parser-example`, whose description literally read
  *"TEMPLATE — replace with a real crate's one-sentence description."* Nothing filtered it, so
  `plugin list` printed it in the same table a real plugin would appear in and reported
  "1 plugin(s)", and `indexa plugin info example-plugin` handed back a copy-pasteable
  `Cargo.toml` line for a crate that has never been published. The directory now ships empty,
  with the entry shape documented in the file's own comments, so the correct — and already
  written — empty-state message is reachable: *"No third-party parser plugins listed yet…"*.
  The CLI help's `indexa plugin info example-plugin` example became `indexa plugin info <name>`.
  A new `embedded_directory_has_no_placeholder_entries` test keeps a template from being
  re-committed, and `find` gained a `find_in` seam so its case-insensitive matching is tested
  against a synthetic list instead of whatever the shipped directory happens to hold.
- **A config file holding API keys that can't be locked down now says so.** `config::load`
  re-tightens a hand-authored `config.toml` to `0600` when `[api_keys]` is populated (a text
  editor leaves it at the umask default, commonly `0644`), and that re-tighten was written as
  `let _ = std::fs::set_permissions(...)`. Failing open is right — a permissions error must
  never block startup — but the error was *discarded*, so on a read-only filesystem, a
  differently-owned file, or a restrictive mount, a file containing live API keys stayed
  readable beyond its owner and nothing anywhere reported it. It now warns with the path and
  the underlying error (never a key value, per the keys-never-logged invariant) and points at
  `indexa doctor`, whose existing `config_permission_line` reports the residual mode. The
  policy moved into a `tighten_key_file_perms` helper so both outcomes are testable — including
  the failure branch, which is exercised against a `/proc` path whose chmod always fails for an
  unprivileged process.
- **Long audio and video transcripts are now embedded in full, not just their first ~8k
  characters.** `indexa deep` and the web deep job stored a whole whisper transcript as one
  `transcript` chunk, bypassing `MAX_CHUNK_CHARS`; the embedder truncates its input at
  `EMBED_MAX_CHARS` (8000), so everything past the first few minutes of an hour-long recording
  was invisible to dense retrieval. A new `media::transcript_chunks` packs whole transcript lines
  into chunks of at most 4000 characters, so a timestamped segment never straddles two chunks;
  a single runaway line is cut with the existing `split_char_budget`, and every piece keeps its
  `[hh:mm:ss.mmm --> …]` stamp so a hit still says where the words were spoken. Plain
  (untimestamped) audio transcripts are split the same way.
- **Opening the same pre-migration index from two processes no longer fails, and the summary
  queue stops sorting on every claim.** Each probe-then-`ALTER TABLE … ADD COLUMN` migration now
  goes through one `add_column_if_missing` helper that re-checks inside an `IMMEDIATE`
  transaction, so a second `Store::open` racing the first waits on the write lock and skips the
  column instead of failing with `duplicate column name`. A new
  `idx_summary_queue_claim ON summary_queue(state, depth DESC)` lets the claim read the deepest
  pending row straight from the index, and `subtree_has_unfinished` uses a sargable range
  (`path >= dir||'/' AND path < dir||'0'`, the same set under BINARY collation) instead of a
  `substr` comparison that scanned the table; EXPLAIN tests pin both plans. `prune_orphans` now
  also clears orphaned `note_anchors` rows and `co_change` pairs (a pair is orphaned when either
  side has no entry), and `OrphanCounts` gains `edges`, `note_anchors` and `co_change` so the
  count matches what was deleted — the CLI, MCP and web prune messages don't print those three
  yet. `SCHEMA_VERSION` 11 → 12; existing databases get the index on their next open.
- **Docs drift from the invariant audit and roadmap.** The 2026-08-30 invariant audit still
  listed two items as "needs a deliberate follow-up decision" that #502 had already fixed; both
  are now marked fixed with a dated note. `ROADMAP.md` gains a v0.26–v0.80.3 section above the
  stale v0.21–v0.25 one and marks the v0.12 mobile milestone *(not started)*. The
  `ui_js_fragment_count` counter in `.orchestration/lanes.yml` and
  `docs/agents/verification.md` moves 32 → 33 to match the 33 `crates/web/assets/ui/js/`
  fragments.

### Security

- **Self-update fails closed.** For any signed release (v0.77.0 and later) a missing, unreachable or
  empty `.sig` now aborts `indexa update` and the desktop CLI refresh instead of installing the
  binary unverified. A pinned tag must be strict semver (a path-like `--pin` can no longer point the
  download at another repository), a downgrade needs `INDEXA_UPDATE_ALLOW_DOWNGRADE=1`, downloads are
  size-capped, and an update no longer leaves a temp copy of the binary next to it. The release
  job now fails instead of publishing unsigned CLI assets when the signing key is missing, since
  every client would refuse them.

- **`pack add-url`'s SSRF guard can no longer be bypassed by DNS rebinding, and blocks more
  non-public ranges.** The guard used to resolve the host once to check it and let reqwest
  resolve it again to connect, so a rebinding DNS server could answer a public address for the
  check and a private one for the connection. The guarded client now installs its own resolver
  that looks the host up once, refuses the whole answer if it is empty or if *any* address is
  blocked, and hands reqwest exactly the vetted addresses — no second lookup. Every redirect hop
  to a hostname connects through the same resolver; IP-literal hops are still checked by the
  redirect policy. An SSRF refusal is no longer retried with backoff. Newly blocked: all of
  `0.0.0.0/8` and `240.0.0.0/4`, `192.0.0.0/24`, the three TEST-NET ranges, `192.88.99.0/24`,
  `198.18.0.0/15`, and on IPv6 `::/96`, `64:ff9b:1::/48`, `100::/64`, Teredo `2001::/32`, the
  documentation ranges `2001:db8::/32` and `3fff::/20`, and `fec0::/10`. NAT64 `64:ff9b::/96`
  and 6to4 `2002::/16` check the embedded IPv4 address, so DNS64 networks still reach public
  sites while a prefix-wrapped private address stays blocked. This is why proxies are now
  disabled for `pack add-url` (see Changed).
- **`pack add-url` follow-ups to the SSRF guard.** A host the resolver says does not exist
  (NXDOMAIN-class `getaddrinfo` result) now fails at once instead of being retried with backoff;
  before this, every lookup failure was retried. A transient lookup failure (a DNS blip or
  resolver timeout) still uses the configured retries, and an SSRF refusal is still never
  retried. The proxy hint on a failed fetch is no longer shown for a deliberate SSRF refusal. Also
  blocked: AS112 `192.31.196.0/24`, `192.175.48.0/24`, `2001:4:112::/48` and
  `2620:4f:8000::/48`, AMT relay anycast `192.52.193.0/24`, and on IPv6 the dummy prefix
  `100:0:0:1::/64`, PCP/TURN anycast `2001:1::/32`, benchmarking `2001:2::/48`, ORCHID
  `2001:10::/28` and ORCHIDv2 `2001:20::/28`, and SRv6 SIDs `5f00::/16`. New tests cover a
  redirect hop whose hostname resolves to a blocked address, a redirect to `0x7f.1`, and
  hex, octal, shortened and single-number IPv4 literals.
- **`pack add-url`'s proxy hint now appears only when no server was reached, and two more
  IPv6 special-purpose ranges are blocked.** The hint (a set `HTTP(S)_PROXY` / `ALL_PROXY`
  variable, plus "direct connections only; proxies are bypassed so the SSRF guard can resolve
  the target") used to be attached to every failure except an SSRF refusal, including a garbled
  response or too many redirects from a server the fetch did reach. It is now attached only to a
  connect error or timeout, via the new `indexa_http_util::is_direct_connect_failure`; the
  message never includes the variable's value. Newly blocked: AMT `2001:3::/32` (RFC 7450) and
  Drone Remote ID `2001:30::/28` (RFC 9374), which the previous follow-up's tests pinned as
  public. Narrowing only.
- **The web UI's `escapeHtml` / `escapeAttr` now escape single quotes** (`'` → `&#39;`). Every
  current call site uses double-quoted attributes, so nothing was exploitable today, but a
  future single-quoted attribute built from a filename could have broken out of it.
- **The desktop app drops the unused shell plugin and no longer ships `"csp": null`.** Nothing
  called `tauri-plugin-shell`: the webview loads `http://localhost:7620` as a remote origin with
  no Tauri capabilities, so the plugin's only effect was an injected click handler that swallowed
  `target="_blank"` links and sent a `plugin:shell|open` call the ACL then denied. Removing it
  drops 8 packages from the desktop lockfile. `tauri.conf.json` now carries the same policy the
  embedded server already sends as a `Content-Security-Policy` header on every response
  (`crates/web/src/lib.rs`). That header is the one in force; Tauri injects its own CSP only into
  `tauri://` assets, which this window doesn't load.

## [0.80.3] — 2026-09-01

### Fixed

- **`pack export --format okf` silently lost its opening YAML frontmatter delimiter on
  `serde_yaml` 0.9.** `render_okf_bundle` relied on `serde_yaml::to_string()` opening its
  output with a `"---\n"` document marker — true on 0.8 (the pinned version), dropped on
  0.9 (what dependabot's `serde_yaml` bump moves to), so every OKF concept file lost its
  frontmatter delimiter under 0.9. Now strips whatever leading marker (if any) the
  installed `serde_yaml` version emits and always supplies exactly one itself, so the
  format no longer depends on one emitter version's undocumented default. Also widened
  an OKF test's ISO-8601 timestamp assertion to tolerate 0.9's unquoted scalar style
  (both parse to the identical string).
- **`.github/dependabot.yml` retuned to stop a CI-noise "rebase storm"** (78 failures/week,
  97% on `dependabot/cargo/*` branches, traced to three distinct failure modes — the
  serde_yaml bug above, plus root/desktop lockfile cross-staleness on both root-scoped and
  desktop-scoped bumps, an existing gap AGENTS.md already documents). Groups same-severity
  updates into one PR instead of many separate rebase-storm contributors, caps open PR
  counts, and gates out both `semver-major` and `semver-minor` cargo bumps (deliberately
  broader than a literal `semver-major`-only convention — several of the actual problem
  bumps, e.g. `serde_yaml` 0.8→0.9, are `semver-minor` by Cargo's left-shifted pre-1.0
  semver convention, not `semver-major`).
- **`indexa plugin list --refresh` silently reintroduced a panic-on-fallback bug a prior
  release had fixed.** Round 5's http-client-consolidation swapped
  `plugin_directory::build_remote_client()`'s body to call the new
  `indexa_http_util::http_client_with_user_agent`, which panics via `.expect(...)` on a
  client-build failure instead of returning a `Result` — silently making
  `build_remote_client()`'s own `Result` return type unreachable in the `Err` case, so a
  TLS/OS-trust-store init failure in a minimal/headless environment now crashed
  `indexa plugin list --refresh` instead of falling back to the embedded plugin
  directory, exactly the behavior a prior release explicitly fixed. `http_client_with_user_agent`
  now returns a `Result` (its only caller, added this same round, needed no other
  changes) — `http_client` itself (used by every LLM/embed provider adapter, which treat
  a TLS-init failure as unrecoverable) is deliberately left panicking, unchanged.
  `.orchestration/lanes.yml`'s round-5 territory notes were also corrected to match what
  that round's diff actually touched.

## [0.80.2] — 2026-08-31

### Changed

- **Consolidated the three independent memory-pressure watchdog implementations** —
  `crates/query/src/worker.rs`'s inline block, `crates/web/src/jobs_exec/watchdog.rs::run_watchdog_check`,
  and `apps/indexa/src/commands/deep.rs::check_deep_watchdog` (whose own doc comment already said
  it "mirrors" `worker.rs`'s logic) — into one shared `indexa_core::resource::run_watchdog`.
  Pure extract-function refactor, no algorithmic change: same recover-aware entry gate, same
  Critical-only unload gate, same capped recovery-wait loop. `indexa_core` stays
  network/model-agnostic — `run_watchdog` takes an `on_report` closure (a `WatchdogEvent` the
  caller renders however it likes: `tracing::warn!`, a `JobEvent::Warning` push, `eprintln!`) and
  an `unload` closure (each call site's own `Embedder`/`Describer` handles), so no
  `indexa_embed`/`indexa_llm`/`JobHandle` type entered `indexa_core`. The web wrapper keeps
  owning its 30-second periodic-status-push cadence itself, not threaded into the shared helper.
  Test coverage for the shared sequencing itself now lives once, dependency-free, in
  `crates/core/src/resource.rs`; each of the three call sites keeps only a thin smoke test
  confirming it wires the shared helper's closures correctly.
- **`crates/parsers::plugin_directory`'s remote-fetch client now goes through
  `crates/http-util`** instead of hand-rolling its own `reqwest::Client::builder()`.
  `indexa-http-util` gained `http_client_with_user_agent(timeout_secs, user_agent)` —
  the same shared builder as `http_client`, plus a `User-Agent` header, for the
  provider-neutral adapters (GitHub releases, the remote plugin directory) that need to
  identify themselves, as opposed to `http_client`'s LLM/embed callers, which don't send
  one. `build_remote_client()` now calls it with the same 15s request / 10s connect
  timeouts and `User-Agent` string as before — behavior is unchanged, only the
  construction is deduped. `crates/update::build_client` was deliberately **left
  untouched** — self-update downloads and atomically replaces the running binary, and a
  change there deserves its own focused review pass rather than riding along in a
  consolidation diff.

### Fixed

- **A flaky `resource::run_watchdog` regression test** compared the `Entered` event's
  memory sample against a *separately*, independently-live-sampled `wdog.sample()` the
  test took just before calling `run_watchdog`, asserting the two `available_bytes`
  readings were byte-identical. Two live OS memory samples taken a moment apart can
  legitimately differ — this flaked for real on a Windows CI runner. Replaced the
  cross-sample equality assertion with what's actually deterministic: the callback
  fires with a real, populated sample on a Critical entry.

## [0.80.1] — 2026-08-31

### Fixed

Round-4 critique-driven fix pass (`/code-review high` over 1e47cf2..eeb7492's four lanes):

- **Agent-session tagging collided with `hint_cat`, the technical scan-time classification
  column.** `session_scope::tag_agent_session_entries` used to stamp
  `entries.hint_cat = "agent-session"`, but `upsert_entries_with_generation`'s
  `ON CONFLICT DO UPDATE SET hint_cat = excluded.hint_cat` unconditionally overwrites that same
  column on every rescan/watch-upsert — a plain `indexa scan` (or a filesystem-watch event)
  after `indexa deep` silently reset a transcript's tag back to `"data"` until the tagging pass
  happened to run again, making `category:agent-session` search flicker on/off. Added a genuinely
  separate, additive `entries.agent_session` column (nullable tri-state: `NULL` = not yet
  checked, `0` = checked/not a transcript, `1` = confirmed transcript) that a rescan's
  `ON CONFLICT` never touches. `Store::jsonl_like_entries_needing_agent_session_check` /
  `set_agent_session_flag` / `agent_session_tagged_paths` replace the old `hint_cat`-based
  helpers; the MCP `search` tool's `category` filter now reads the dedicated column specifically
  for `"agent-session"` (any other category value still reads `hint_cat`, unchanged). The
  tri-state design also fixes the candidate query never shrinking for a rejected (non-transcript)
  `.jsonl` file — a `0`-flagged row is never re-offered as a candidate.
- **`search`'s `ext:` filter truncated to `limit` before the `category` filter ever ran**,
  discarding candidates ranked between `limit` and the widened `fetch_limit` before `category`
  got a chance to see them — combining `ext:jsonl` with `category:agent-session` (or any
  `ext:`+`category` combination) could silently under-return or report no results even when a
  qualifying match existed further down the fetched pool. Both post-hoc filters now apply as
  `retain` before either truncates to `limit`.
- **`indexa plugin list --refresh` didn't actually fall back to the embedded directory on every
  failure it claimed to.** The documented "any network or parse error falls back to the embedded
  list" only wrapped the fetch itself — `build_remote_client()`'s own `Result` was unwrapped with
  a bare `?` first, so a client-construction failure (e.g. a TLS/OS-trust-store lookup failing in
  a minimal/headless environment) hard-failed the command instead of falling back. Both error
  sources now funnel through the same fallback path.
- **Agent-session tagging was wired into only one of `cmd_deep`'s several call sites.** The
  tagging post-pass used to run only in `main.rs`'s direct `indexa deep` CLI arm — the documented
  primary workflow, `indexa index` (scan→deep→summarize), plus `indexa notes add` and
  `indexa pack refresh`, all call `cmd_deep` directly and never got tagged. Moved the call inside
  `cmd_deep` itself (end of every real run, fail-open, unchanged from before) so every caller gets
  it for free. The web UI's independent `crates/web/src/jobs_exec/deep.rs` job now runs the same
  post-pass at the end of `run_deep_phase`, so the web-only deep-index path is covered too.
- **`indexa eval --save-run` could silently overwrite a prior run.** Filenames were
  `eval-<unix-seconds>.json`; two `--save-run` calls completing within the same wall-clock second
  produced an identical name, and `std::fs::write` truncated the earlier run with no error —
  contradicting the doc comment's "never collide" claim. Now tries `eval-<unix>-<n>.json`
  suffixes via `create_new` (atomic, no TOCTOU) until an unused name is found; the common
  non-colliding case keeps the original `eval-<unix>.json` shape.
- **`crates/parsers/Cargo.toml`'s `ruzstd` comment was stale.** It claimed promoting `ruzstd` to
  a direct dependency added "zero new tree entries" — no longer true since the direct pin moved
  to 0.9.0 while `object` still transitively pulls 0.8.3, so both versions now coexist
  (`cargo tree -i ruzstd` shows two). Comment-only fix; the version coexistence itself is left as
  a follow-up (bumping `object`, or relaxing this pin) rather than churned into this fix pass.

Reviewed and judged non-issues or explicitly deferred (see PR description for full reasoning):
`check_deep_watchdog` being a third hand-copied watchdog implementation, and
`build_remote_client`'s HTTP-client-construction duplication — both real simplification
opportunities, deferred as a follow-up rather than risking a same-day consolidation refactor.

## [0.80.0] — 2026-08-31

### Added

- **`indexa eval golden.json --save-run <dir>`** — writes the run's `{mode, questions, summary}`
  payload (the same shape `--json` prints) to `<dir>/eval-<unix>.json`, creating `<dir>` if
  needed, and prints the path written. A first-class alternative to manually redirecting `--json`
  output into a baseline file (`--baseline`'s doc comment used to be the only guidance); works
  standalone and composes with `--baseline`/`--rerank`/`--judge`.
- **`indexa plugin list --refresh`.** The curated third-party parser plugin directory
  (`crates/parsers/plugins.toml`) previously only loaded the copy embedded in the binary
  at compile time. `--refresh` fetches the same file straight off `main` on GitHub instead,
  so newly-added community plugins show up without an `indexa` upgrade; any network or
  parse error falls back to the embedded list rather than failing the command outright.
- **Content-based scoping for agent-session transcripts.** `indexa deep` now finishes with a
  fail-open post-pass (`indexa_query::session_scope::tag_agent_session_entries`) that re-checks
  every `.jsonl`/`.ndjson` entry against the content-sniffed `AgentSessionParser` and stamps a
  real transcript with `hint_cat = "agent-session"`. The MCP `search` tool gained a `category`
  param (and a matching open-ended `category:` predicate, e.g. `category:agent-session`) so a
  query can scope to transcript content precisely — sharper than `path:`/`scope` (only works if
  transcripts live in their own directory) or `ext:jsonl` (matches any JSONL file regardless of
  what parsed it). See `docs/how-to/index-agent-session-history.md`.

### Fixed

- **`indexa deep` (the CLI) never had a memory-pressure watchdog at all.** #505 fixed the
  equivalent bug on the web job side (`crates/web/src/jobs_exec/deep.rs`'s
  `run_watchdog_check`, checked once per file plus once per cross-file `MissBatcher` flush)
  but explicitly left the CLI side out of scope — a separate, pre-existing gap, confirmed via
  git history predating even the `MissBatcher` change. `apps/indexa/src/commands/deep.rs` now
  runs the same two-point cadence via a new `check_deep_watchdog` helper: mirrors
  `crates/query/src/worker.rs`'s `run_worker` (same `indexa_core::resource::{assess,
  detect_machine, pause_step, PauseAction, Pressure, WatchdogState}` primitives, unloading the
  embedder — and the contextual-retrieval LLM when present — once on a Critical entry, then a
  recovery-aware pause loop capped at `resource::MAX_PAUSE_SECS`) rather than reusing the web
  job's own `run_watchdog_check`, which is hardwired to a web-only `JobHandle`/`JobEvent` and
  would have pulled `indexa-web` into `apps/indexa` — the wrong dependency direction. Driven by
  `eprintln!`, matching this file's existing warning convention, instead of a `JobEvent` push.

## [0.79.1] — 2026-08-31

### Fixed

A critique-driven fix round over the two prior lane batches (base `88a8d7c..3b3f176`). Each
finding was independently re-verified against current code before being fixed.

- **`export_pack`: a pinned pack item ignored its pin when `signatures: true`.** In
  `export_pack_body`'s per-item loop, the `signatures` branch was checked (and rendered live
  `code_chunks_under`) BEFORE the `pinned` branch — so a pinned item exported with
  `signatures: true` silently reflected the live, post-pin source instead of its frozen
  snapshot, defeating the point of pinning. The `pinned` check now runs first and always wins:
  a pinned item's export is the frozen snapshot regardless of `signatures`, since a frozen
  snapshot has no live chunk records to extract signatures from anyway.
- **Deep-index memory watchdog only ran once per ~64-file batch, not per file** (web job only —
  the CLI's `deep` command never had a watchdog check at all, confirmed via git history predating
  the MissBatcher PR; that's a separate, pre-existing gap, not a regression from this round, so
  it was left alone here). `run_watchdog_check` now also runs before every file registers its
  misses with the cross-file batcher, restoring the original per-file pause cadence
  (`flush_deep_batcher` still checks again right before the actual `embed_all` round-trip).
- **`record_annotation` (the MCP `record_decision` tool's ledger write) wasn't atomic.** Insert,
  patch-id stamp, and answer were three separate, non-transactional `Store` calls; a crash
  between the insert and the answer left the row permanently `status='open'` with no answer,
  violating the ledger's own "an Annotation is never left open" invariant, with no repair sweep
  to catch it (`unapplied_decided` only repairs a *decided* row missing its effects stamp). New
  `Store::record_annotation_decided` runs the whole sequence in one transaction.
- **`capture_l2_snapshot`'s pinned-snapshot cap was byte-scoped, not char-scoped, and could
  overshoot by up to one row.** `PINNED_SNAPSHOT_CHAR_CAP` is documented as a character budget,
  but the check compared UTF-8 byte length, truncating non-ASCII content well before the real
  budget; the check also ran before appending each row rather than checking the row's own size
  first, letting the final snapshot overshoot the cap by up to one full row. Now tracks an
  incremental char count and checks prospectively before appending each row, so the cap is
  honored exactly (in characters, zero overshoot).
- **`indexa eval --judge`'s response parser tolerated a same-line preamble before `REASON:` but
  not before `SCORE:`.** A judge response like `"Final score: 4\nREASON: ..."` failed to parse
  at all. `SCORE:` now uses the same anywhere-in-line match as `REASON:`.
- **`record_decision`'s patch-id anchor fell back to the MCP server's cwd for free-form
  topic-key subjects.** A bare subject with no path separator (the tool's docs explicitly allow
  topic keys like `"config"`) fell back to anchoring the `git diff`/`patch-id` computation at
  `"."` — silently, incorrectly anchoring to whatever unrelated file/dir at the repo root happens
  to share the topic key's bare name. The `"."` fallback is now only taken once the subject is
  confirmed to be a real indexed entry (so a genuine root-level file subject like `"README.md"`
  still gets anchored); an unresolved bare topic key gets no patch-id at all.
- **`api_packs_export`: `dry_run=true&format=okf` on a nonexistent pack returned 400, not 404.**
  The format/param validation check ran before the pack-existence lookup. Reordered so a missing
  resource (404) takes priority over a param-combination complaint.
- **Deep-index job progress could report a file as done before it was actually persisted.**
  `done`/the `Progress` event fired as soon as a file's cache-miss chunks were registered with
  the cross-file batcher, before that file's entries/chunks/edges were actually written (deferred
  to the next flush) — a crash between the two would leave the last-observed progress overstating
  what's actually in the database. Progress now advances only once a file's data is actually
  persisted: inline for a synchronously-completed file (already-current skip, `summaries-only`, a
  zero-miss batcher result), or from inside `flush_deep_batcher`'s per-file loop for a file the
  batcher buffered.

### Judged non-issues (no change)

- **`relabel_pack_redaction_markers`'s unscoped `"[REDACTED-".replace(..)`.** A pack item whose
  own content happens to contain that literal substring (e.g. documentation describing the
  redaction format) could get relabeled even though `redact_secrets` never touched it. A fully
  precise fix needs `redact_secrets` itself to report marker spans, which would widen a function
  this codebase treats as sensitive (AGENTS.md pins its "redact count"). Instead scoped the
  relabel to a regex matching `[REDACTED-<a real redact.rs pattern kind>]` — closes the common
  case (a made-up suffix like `[REDACTED-my-note]` no longer matches) while leaving the narrow,
  effectively hypothetical case of content containing the exact literal `[REDACTED-secret]` (etc.)
  as an accepted edge case.
- **(10, optional) Extracting the ~150-200 duplicated lines between `crates/web/src/jobs_exec/deep.rs`
  and `apps/indexa/src/commands/deep.rs`** was left for a separate PR — worth doing, but risks
  ballooning this fix round's diff; noted here as a follow-up opportunity rather than attempted
  under time pressure.

## [0.79.0] — 2026-08-31

### Added

- **Parser for Claude Code's own session-transcript JSONL format** (`crates/parsers/src/agent_sessions.rs`).
  Opt-in only — never auto-discovered, never scanned by default; fires only when a `scan`/`deep`
  root you point at happens to include a transcript like `~/.claude/projects/<project>/*.jsonl`.
  `accepts_path` content-sniffs a bounded window of leading lines (never the `.jsonl` extension
  alone) for one shaped like a real `"type":"user"|"assistant"` turn, so an unrelated JSONL data
  file is left to the existing generic JSON/text parser. `parse` streams the file line by line
  (safe on multi-GB transcripts) and extracts only human-readable prose — a user turn's plain
  string, or an assistant turn's `text` content blocks — skipping `tool_use`/`tool_result`/
  `thinking` blocks and the session-metadata lines Claude Code interleaves with the conversation.
  Registered in `Registry::new()` near the other structured-text parsers (`ipynb`/`org`); existing
  secret redaction applies to extracted turns same as any other indexed file. New guide:
  [`docs/how-to/index-agent-session-history.md`](docs/how-to/index-agent-session-history.md).

- **Plugin directory: `indexa plugin list` / `indexa plugin info <name>`.** Discovery and
  distribution for third-party parser crates, on top of the compile-time Plugin SDK
  (`indexa_parsers::registry::Registry`, unchanged). A small, human-curated list of known
  third-party parser crates now ships embedded in the binary
  (`crates/parsers/plugins.toml`, parsed via a new `indexa_parsers::plugin_directory`
  module — `include_str!`, no network fetch). `indexa plugin list` prints a
  name/crate/handles table (`--json` for scripting); `indexa plugin info <name>` prints
  the full entry plus copy-pasteable instructions — the `Cargo.toml` dependency line and
  the `Registry::register` snippet adapted to that plugin's parser type, sourced from
  `registry.rs`'s own "Plugin SDK" doc comment. The registry stays compile-time-only: this
  is a discovery/documentation layer, not a runtime installer — no dynamic/WASM plugin
  loading was added. Seeded with one clearly-marked template entry
  (`example-plugin`), not a real published crate. See
  [CONTRIBUTING.md](CONTRIBUTING.md#authoring-a-third-party-parser-plugin) for the
  authoring guide.

- **`indexa eval --judge`: LLM-judge grading of the synthesized answer, not just retrieval
  ranking.** `indexa eval` has always scored *ranking* (hit@k/MRR/recall/nDCG/precision) with no
  LLM synthesis, ever — deliberately, so the hermetic CI gate stays LLM-free. `--judge` is a new,
  fully opt-in mode that additionally runs the real `ask` synthesis entry point
  (`qa::answer_with_ann_history`, respecting `--rerank`) per question and grades the answer 0-5
  with a judge LLM call against a fixed rubric (does it address the question; is every claim
  supported by the sources it cited). `--judge-model` points grading at a different model than
  synthesis (defaults to the same `[describer]` model); `--min-judge-score` can fail the run on a
  low mean score, the same way `--min-hit-rate` already does for ranking.
  - **Default behavior is unchanged.** `--judge` defaults to off; the hermetic
    `retrieval eval (self-golden, hermetic)` CI job never passes it and needs no code changes —
    zero LLM calls, same as before.
  - **Backward-compatible schema addition.** A golden question may now optionally carry
    `expect_answer_hint: Option<String>` — a short note on what a correct answer should mention,
    included in the judge prompt when present. Existing golden files (including
    `fixtures/self-golden.json`) need no changes; the field defaults to absent and the judge
    grades purely on question+sources+answer without it.
  - **Backward-compatible summary addition.** `EvalSummary` gains `mean_judge_score: Option<f64>`
    and `judged_questions: Option<usize>`, both `#[serde(default)]` — an old saved `--baseline`
    JSON (written before this field existed) still deserializes into the current `EvalSummary` and
    compares correctly; both stay `None` on any run that didn't use `--judge`.
  - A per-question synthesis or judge-parse failure is logged and skipped, not fatal to the run.
  - See `docs/how-to/evaluate-retrieval.md`'s new "`--judge` mode" section for the full rubric,
    sample output, and cost/non-hermetic caveats.

- **Cerebras as an opt-in LLM provider.** `[describer] provider = "cerebras"` (or
  `[api_keys] cerebras`/`CEREBRAS_API_KEY`) routes text generation through [Cerebras
  Inference](https://cerebras.ai/inference)'s OpenAI-compatible endpoint — very high tokens/sec,
  for throughput-bound background jobs (`indexa ask` Q&A synthesis, per-chunk
  `contextual_retrieval` enrichment at index time), not a replacement for the local-first
  `ollama` default. Reuses the existing `OpenAICompatLlm` client (same "same client, different
  endpoint" shape as the `llamacpp` provider) — no new HTTP adapter. Generator only, same as
  `openai`/`anthropic` — no `Describer` support, so `indexa summarize`/`worker` still need
  `ollama` or `claude-code`. See `docs/config.md`'s Describer provider table.

### Fixed

- **`crates/parsers/src/compressed.rs`: zstd codec only decoded the first frame of a
  multi-frame `.zst` file.** `ruzstd::decoding::StreamingDecoder` decodes a single frame per
  instance by design; a concatenated multi-frame stream (`zstd --long` multi-frame output, or
  `cat a.zst b.zst`) silently lost every frame after the first. Now recreates the decoder per
  frame, handles `SkipFrame` by seeking past it, and tracks the `MAX_ZIP_ENTRY_BYTES` bomb-guard
  cap CUMULATIVELY across frames (not reset per decoder instance) — closing the gap flagged in
  `docs/reviews/2026-08-30-invariant-audit.md`.
- **`indexa update` silently self-updated with no confirmation in a non-interactive session.**
  `cmd_update` now `bail!`s (matching `helpers.rs::check_huge_root_guard`'s
  interactive-prompt/non-interactive-bail pattern) when stdin isn't a terminal and `--yes`
  wasn't passed, instead of skipping the confirmation entirely and proceeding to download and
  replace the running binary. Self-replacing the running binary is uniquely high-consequence
  (unlike `weight.rs`'s delete or `pack.rs --auto`'s create, both easily reversible), so it gets
  a stricter rule than those two — deliberately does NOT change `weight.rs`/`pack.rs`'s existing
  non-interactive-accept convention; that remains a separate decision per the audit report.

## [0.78.0] — 2026-08-31

### Added

- **Context Packs: per-item inclusion mode, `--dry-run`, and typed redaction labels.** Three
  additive pack-export features (schema `SCHEMA_VERSION` 8 → 9):
  - **Inclusion mode.** Each pack member (`pack_paths` row) now carries an `inclusion_mode`:
    `"reference"` (a live pointer, resolved fresh at export time from the CURRENT summaries
    tree — the default, and the export behavior every pack item already had) or `"pinned"` (a
    frozen L2 snapshot of the item's indexed chunk content, captured the moment it's pinned via
    the new `Store::set_pack_item_inclusion_mode`). Every existing/legacy pack item defaults to
    `"reference"` — verified against the current `pack export` code path (`build_tree` always
    reads live from `summaries`, never a frozen snapshot), so this migration changes zero
    existing export output. Surfaced in the web UI via a new pack-editor panel
    (`32-pack-inclusion-mode.js`) backed by two new endpoints: `GET /api/packs/:name/items` and
    `POST /api/packs/:name/items/mode`.
  - **`--dry-run` / `dry_run`.** The CLI `pack export --dry-run`, the MCP `export_pack` tool's
    `dry_run` parameter, and `GET /api/packs/:name/export?dry_run=true` all report the estimated
    token/byte cost of an export (reusing `approx_tokens`) — the same render/redaction pipeline
    a real export uses, but nothing is written to disk, copied to the clipboard, or recorded as
    a pack `"exported"` event. Not supported with `--format okf` (a multi-file directory bundle,
    not a single sized artifact).
  - **Typed redaction labels in pack exports.** All three pack export surfaces (CLI, MCP, web)
    now relabel `redact_secrets`' `[REDACTED-<kind>]` markers to a lowercase, colon-style
    `[redacted:<kind>]` for pack exports specifically — a purely cosmetic, display-only
    relabeling (`relabel_pack_redaction_markers` in `crates/query/src/export.rs`) applied AFTER
    redaction runs. `redact.rs` itself, what gets redacted, and the redaction count are all
    unchanged everywhere else (`indexa export`, chunk storage, …).

- **Durable, patch-id-anchored Decision Ledger entries — new MCP tool `record_decision` (53
  tools).** The Decision Ledger's rows previously carried no reference that survives history
  rewrites; `record_decision` lets an agent push a free-form note mid-session (e.g. "chose the
  RRF fusion over a hard cutoff because eval regressed") that is recorded immediately (never
  left open) and, when `subject` is an indexed path, anchored to a `git patch-id` — a content
  hash of that path's committed state (`git diff <empty-tree> HEAD -- <path> | git patch-id`),
  not a commit SHA, so the reference still resolves after a rebase or squash. No new
  dependency: patch-id computation shells out to the user's own `git` binary via
  `std::process::Command`, the same house style as `crates/core/src/gitdiff.rs`, and fails open
  (`None`) when no repo/binary/tracked path is available. New `decisions.patch_id` column
  (nullable, additive migration) and `DecisionType::Annotation` — an entry type that is always
  recorded already-`decided`, distinct from every question type Indexa itself raises, and from
  the unrelated `notes`/`add_note` feature. Read it back via `decision_history`/`get_decision`.
  `read_only_hint = false, destructive_hint = false` (mutating-but-safe, same bucket as
  `add_note`).

- **Summarize-pass drift report — new read-only MCP tool `summarize_pass_status` (53 tools).**
  Classifies every indexed file/folder against the LAST `summarize` pass into `stale` (the
  entry changed on disk after its summary was generated), `orphaned` (a summary row points at a
  path no longer in the index), or `uncovered` (indexed but never summarized) — a coverage
  question distinct from `insights_stale` (directory mtime age, unrelated to summarization) and
  from the per-citation freshness `ask` checks internally (`indexa_query::staleness::is_stale`,
  keyed on `chunks.indexed_at`). Built in a new `crates/core/src/summary_drift.rs`, reading only
  already-recorded state (`entries.modified_s` vs. `summaries.generated_at`) — no new schema, no
  live filesystem re-scan.

- **`ToolAnnotations`, golden tool list, and doc counts updated for the two new tools (51 → 53
  tools)** across `AGENTS.md`, `README.md`, `USAGE.md`, and `docs/how-to/live-retrieval-over-mcp.md`.

- **Map "Architecture layers" overlay — cluster/colour nodes by inferred layer (client-side,
  default-off).** A new opt-in overlay on the code graph's Map view that colours each file node
  by an **inferred architectural layer** — API, Service, Data, UI, or Utility — guessed purely
  from its path (`handlers/`, `routes/`, `api/` → API; `commands/`, `services/`, `workers/` →
  Service; `store/`, `db/`, `models/` → Data; `assets/ui/`, `views/`, `components/` → UI;
  `utils/`, `helpers/`, `lib/` → Utility; anything else renders as a neutral "Other"). Entirely
  client-side heuristics (`js/31-graph-layers-cluster.js` + `css/23-graph-layers-cluster.css`) —
  no new `/api/graph` param, no server change, since `node.path` is already in the existing
  response. A toggle + counted legend are injected next to the existing graph toolbar/legend
  (same low-saturation-HSL "tint, not a rainbow" convention as the Communities overlay), and
  recolouring follows every re-render (scope change, focus/expand, reset) via a `MutationObserver`
  on the graph SVG rather than a hook added to the render path itself. Default-off; toggling it
  off restores whatever was rendered before (the plain default, or a live Communities tint).

### Changed

- **Docs staleness/redundancy pass (no code changes).** A sweep of `docs/**` (excl. `docs/archive/`)
  and root `*.md` files against `CHANGELOG.md`'s actual shipped history, since several docs had
  drifted from what's true today:
  - `docs/COMPETITIVE.md`: refreshed the snapshot banner (`2026-06-11 (v0.20.1)` → `2026-08-30
    (v0.77.0)`); moved scoped call resolution (v0.25) and GraphRAG-style synthesis (v0.70) from
    "still open" to closed, both of which shipped well before this snapshot; corrected "Indexa's Map
    is still a plain table" (false since v0.18's force-directed graph, long since joined by
    treemap/communities/modules overlays) and "an opt-in HNSW index" (default-on above
    `ann_min_chunks` since v0.77.0); marked the MCP/skill-distribution gap closed
    (`mcp install --client …`, `install-hooks`, a shipped SKILL.md). Kept the file's purpose as
    positioning/competitive analysis — pointed at `CHANGELOG.md` for detail rather than narrating it.
  - `ROADMAP.md`: fixed a self-contradiction in the version-numbers note — it called **Smart
    classification** "the next feature milestone" while the very next section marks that same
    milestone `(shipped)`; now states it started shipping in `v0.8.0` and has completed.
  - `docs/plans/2026-07-external-sources-features.md`: the "plan only — nothing implemented" banner
    was stale — every item in the backlog (Top 8 + Waves 1–4, 24 features) shipped in `[0.77.0]`'s
    "4-wave feature backlog" entry (confirmed via CHANGELOG cross-check, not assumed). Re-flagged the
    banner and each Wave heading as shipped, pointing back to `CHANGELOG.md` as canonical rather than
    re-narrating per-feature detail; fixed two inner passages that still read as present-tense "gap
    still open" for a gap this same backlog closed.
  - General link/accuracy sweep: `docs/methodology.md` and `docs/architecture.md` both still claimed
    vector search was pure brute-force with no ANN fallback (`docs/methodology.md`'s "An HNSW sidecar
    will be added when needed" contradicted its own shipped state); `README.md` called its ANN index
    "opt-in" (default-on since v0.77.0) and undercounted the code graph at 6 languages instead of the
    shipped 8 (missing C/C++, in two places); `SECURITY.md` pinned supported versions at a
    66-releases-stale `v0.11.0`; `docs/TROUBLESHOOTING.md`
    called PDF OCR "a planned opt-in, not shipped" (shipped since v0.48.0); `CONTRIBUTING.md` pointed
    new-adapter contributors at a nonexistent `crates/cli/src/config.rs` (config structs live in
    `crates/core/src/config.rs`); `docs/config.md` had a dead `(#)` placeholder link. No tool-count
    strings touched (owned by other in-flight work this round); every relative link/anchor this pass
    touched was verified to resolve locally (offline lychee-equivalent check) before opening the PR.

- **Cross-file embed batching wired into both deep-index loops — closes #367.** The
  `MissBatcher` accumulator landed in 0.77.0 as a standalone primitive; this wires it into the
  CLI `indexa deep`/`index` loop (`apps/indexa/src/commands/deep.rs`) and the web deep job
  (`crates/web/src/jobs_exec/deep.rs`), the two execution loops that previously called the
  embedder once per file's cache-miss chunks. Each loop now registers a file's cache-miss
  embed-texts with a `MissBatcher` instead of embedding them inline, flushing (one `embed_all`
  round-trip, sub-batched at `EMBED_BATCH_SIZE` = 64, then scattering results back to the
  owning file+chunk and persisting every file that completes) when the batcher reports
  `is_full()`, once more at end-of-run to drain a final partial batch, and — on the web job,
  which also runs the memory watchdog — at the watchdog's pre-embed check, which now gates the
  batched embed call directly (moved from its old per-file call site, so it still runs
  immediately before every real Ollama round-trip) and, on cancellation, flushes rather than
  discards already-parsed and already-LLM-enriched files. A deep index over N files with 1-3
  misses each now issues roughly N/64 embed round-trips instead of N. Retrieval-equivalent, not
  byte-identical: stored chunk `text`/`content_hash` are pure functions of the raw chunk text
  regardless of which HTTP call embeds it, and both retrieval consumers (brute-force cosine and
  the HNSW `AnnIndex`) are cosine/scale-invariant, so reordering which files' misses share a
  batch does not change ranking (see `crates/embed/src/batcher.rs`'s correctness note).
  `--no-embed`, `summaries-only` mode, dimension-mismatch handling
  (`enforce_embedding_dim`-equivalent per-vector dim checking, now built into
  `MissBatcher::scatter`), and the cache-hit path (a cache-hit chunk's vector rides along in the
  file's `embeddings` slot and never enters the batcher — only cache-miss embed-texts are ever
  buffered) are all unchanged. Verified with `cargo test --workspace`; a live deep index of a
  120-file synthetic corpus against local Ollama (`nomic-embed-text`) — a clean run (240/240
  chunks embedded, zero warnings) plus three follow-up reruns proving the cache-hit,
  mtime-skip, and mixed-hit/miss-with-tail-flush paths each behave exactly as before; and a
  dense-mode `indexa eval` against `fixtures/self-golden.json` (against a live but only
  partially-embedded self-hosted index — see the Fixed entry below for why — so its exact
  numbers aren't a clean regression baseline) that completed without error and returned sane,
  non-degenerate metrics, exercising the real batch-produced vectors end-to-end through
  retrieval. The stronger, deterministic proof of retrieval-equivalence is `MissBatcher`'s own
  `record_parity_with_per_text_embedding` unit test, which asserts every batched embedding is
  byte-identical to embedding that same text alone.

### Fixed

- **Invariant audit + small correctness fixes (report: `docs/reviews/2026-08-30-invariant-audit.md`).**
  Re-verified every AGENTS.md load-bearing invariant this lane owns (archive penalty/code-intent
  boost multipliers, the openssl-free tree, the web fragment self-check test, `resource::compute_budget`,
  `update_control.rs`'s copy-before-`send(None)`, the hand-rolled fingerprint glob, `directory_apps`
  orphan-guard coverage) — all seven still hold, no invariant needed correction. Alongside that, a
  general correctness sweep of `crates/parsers/**`, `crates/llm/**`, and untouched CLI commands
  turned up and fixed seven real bugs, each with its own regression test:
  - `ollama_pull` (`crates/llm/src/ollama.rs`) reported a model pull as complete even when the
    stream closed before the terminal `"success"` frame (e.g. the Ollama server restarts mid-pull)
    — it now bails, matching the sibling streaming methods' `done: true` check.
  - `claude_status`'s two CLI probes (`crates/llm/src/claude_code.rs`) leaked their subprocess on
    timeout (missing `.kill_on_drop(true)`, unlike `run()`) — one orphaned `claude` process per
    timed-out probe on every Settings-page load / `doctor` run.
  - The OpenAI-compat adapter (`crates/llm/src/openai_compat.rs`) hard-failed parsing a
    `"content": null` response shape some compatible backends send.
  - The compressed-file parser's gzip codec (`crates/parsers/src/compressed.rs`) silently dropped
    every member after the first in a concatenated multi-member `.gz` — exactly what log-rotation
    tooling produces for `.log.gz`, this module's own named use case. Now uses `MultiGzDecoder`.
  - `html.rs`/`svg.rs`/`org.rs`/`code.rs` and `office.rs`'s CSV path hard-errored on non-UTF-8
    input instead of the lossy fallback `TextParser`/`MarkdownParser` already use under the
    default `[parsers] encoding = "auto"`.
  - `indexa multimodal`'s vision-model readiness check (`multimodal.rs`) resolved against the
    embedder's Ollama host instead of the describer's (the host that actually runs captioning).
  - `indexa weight delete --kind file` (`weight.rs`) silently also deleted an unrelated
    `dir`-kind weight for the same target; an explicit `--kind` is now honored exactly.
  Two further findings (a zstd multi-frame decoding gap in `compressed.rs`, and `indexa update`'s
  non-interactive-without-`--yes` self-update path) are written up in the report rather than
  patched — both need a deliberate design decision, not a same-day fix.

- **`OllamaEmbedder::embed_batch`'s fixed 30 s timeout didn't scale with batch size.** Found
  while live-verifying the cross-file batching above: batches were previously always 1–3 texts
  (one file's misses), so `embed_batch`'s HTTP call — sharing `embed()`'s single-item
  `EMBED_TIMEOUT_SECS` (30 s) — never came close to timing out. Once `MissBatcher` started
  actually filling batches up to `EMBED_BATCH_SIZE` (64), and Ollama serializes a batch request
  internally (`num_parallel: 1`, pinned to prevent KV-cache multiplication), wall time scales
  with batch size while the timeout didn't — live-measured on this box under heavy concurrent
  load: a lone item ~7.6–27 s, a 64-item batch ~137 s, both routinely blowing past 30 s and
  falling back to (mostly also-timing-out) sequential re-embeds, silently degrading many chunks
  to text-only. `crates/embed/src/ollama.rs`'s batch request now gets its own per-request
  timeout (`reqwest`'s `RequestBuilder::timeout` override), scaled by item count
  (`EMBED_BATCH_TIMEOUT_PER_ITEM_SECS` = 3 s/item, `EMBED_TIMEOUT_SECS` as the floor); a
  64-item batch now gets up to 192 s. Single-item `embed()` is unaffected. Confirmed fixed
  live: the same 120-file corpus that previously would have hung went from indefinite
  hangs/mass failures to a clean 240/240-chunk run with zero warnings.

## [0.77.0] — 2026-08-20

### Added

- **MCP tools now carry `ToolAnnotations` read-only/destructive hints (all 51 tools).** Every
  tool exposed by `indexa mcp` now declares `read_only_hint`/`destructive_hint` via rmcp's
  `#[tool(annotations(...))]`, so MCP clients can auto-approve safe reads and gate mutations —
  a three-way split, not the binary read/mutate rmcp's own example shows: 38 read-only tools
  (`read_only_hint = true` — search/retrieval, code graph including the new `dependency_closure`/
  `changed_impact`/`symbol_context`/`trace_path`, packs listing/export/search, insights,
  classification/weight/decision listing), 7 mutating-but-safe tools (`read_only_hint = false,
  destructive_hint = false` — `create_pack`, `add_pack_paths`, `add_note`, `trigger_index`,
  `confirm_classification`, `set_weight`, `delete_weight`: additive or trivially reversible via
  another exposed tool), and 6 mutating-destructive tools (`destructive_hint = true` —
  `remove_pack_paths`, `delete_pack`, `prune`, `ignore_classification`, `answer_decision`,
  `dismiss_decision`: deletions or sticky state changes with no undo tool exposed over MCP).
  Bumped `rmcp` 1.7 → 1.8 for the macro's `annotations(...)` argument (the desktop app doesn't
  depend on `indexa-mcp`/`rmcp`, so its separately-committed lockfile is unaffected). Also
  stripped internal milestone-number jargon (`v0.8`, `v0.10 Insights`, `D2 code-graph:`, `(2.2)`,
  `(2.6)`, `(2.7)`, `(4.6, `) from tool-level description strings — the `Params` struct field
  docs (also client-visible, via the generated inputSchema) are left as-is, out of scope for this
  pass — and fixed a stale "46-tool golden list" code comment. New
  `tools_carry_read_only_or_destructive_annotations` test pins the three-way split against the
  golden tool list so a future tool can't ship unannotated or misclassified. Live-verified over a
  real `indexa mcp` stdio handshake (`initialize` → `notifications/initialized` → `tools/list`)
  that the JSON actually carries `readOnlyHint`/`destructiveHint` (the annotation fields are
  `skip_serializing_if = "Option::is_none"`, so a destructive-only tool emits
  `{"destructiveHint":true}` with no `readOnlyHint` key at all).

- **Open-ended transitive dependency closure — new MCP tool `dependency_closure` (51 tools).**
  `trace_path` answers "how does A reach B specifically" (shortest path between two known
  nodes); this answers the complementary question — "what's everything reachable from A" —
  with no destination required. New `Store::dependency_closure`
  (`crates/core/src/store/edges.rs`) BFS-walks the call graph from a starting file-or-symbol
  (resolved via the same seed logic `trace_path` uses — `edges_from`/`edges_to("defines", …)`
  — so the two tools agree on where a given input starts) in a configurable
  `ClosureDirection`: `Callee` follows what the seed transitively calls (forward — "what does
  this depend on"), `Caller` follows what transitively calls into it (backward — "what depends
  on this", generalizing `blast_radius`'s caller-direction walk to an arbitrary file-or-symbol
  seed and open-ended hop count via a new `calls_of` helper mirroring the existing
  `callers_of_exports`). `depth` bounds the hop count (1-5), `strict` drops bare-name
  (no import/same-dir evidence) resolutions instead of keeping them as a labeled fallback, and
  vendored/generated noise (`vendor/`, `node_modules/`, `.min.js`, build output, …) is filtered
  via the existing `is_project_noise_path` before a candidate is counted or traversed further —
  reusing `code_graph_scoped`'s noise filter rather than duplicating it. Results are capped at
  200 files with a truthful pre-cap `total`, matching the "N, showing first M" convention other
  graph tools use. `scoped`/`bare` counters only credit a resolution that leaves at least one
  surviving (non-self/seed/visited/noise) file behind, so the header never claims a resolution
  that produced zero visible files. Exposed in `crates/mcp/src/graph.rs` as `dependency_closure`
  (`target`, `direction: "callee"|"caller"`, `depth`, `strict`) following the same parameter,
  error-handling (unrecognized `direction` is `invalid_params`, matching `parse_hybrid_mode`'s
  convention — not silently coerced), and response-formatting conventions as `dependencies` /
  `blast_radius` / `trace_path`. Golden tool list and every doc's stated tool count (README,
  AGENTS.md, USAGE.md, `docs/how-to/live-retrieval-over-mcp.md`) updated 50 → 51. Covered by 8
  core-level tests (both directions on the same fixture, depth limiting, bare-symbol seed
  resolution in either direction, cycle termination without including the seed, the noise
  filter *and* its interaction with the tier counters, `strict`, and the cap-vs-truthful-total
  contract) plus 4 MCP-handler-level tests (default/explicit direction, invalid-direction
  rejection, unknown-target phrasing) calling the real tool function against a seeded store.

- **Cross-file embed-batching primitive (`crates/embed/src/batcher.rs`, `MissBatcher`) — scoped
  salvage of #367, primitive only.** Today's deep-index loop calls the embedder once per FILE's
  cache-miss chunks, so a repo with thousands of files issues roughly one Ollama round-trip per
  file even though `embed_all`'s real batch boundary (`EMBED_BATCH_SIZE` = 64) could span many
  files' worth of chunks in a single call. `MissBatcher<M>` is a dependency-free accumulator that
  buffers cache-miss embed-texts *across* files (`add_file`), reports when a real batch is ready
  (`is_full`/`buffered`/`is_empty`), hands the caller the buffered texts to embed
  (`batch_refs`), and scatters the results back to the exact originating file+chunk slot
  (`scatter`), completing a file only once every one of its misses resolves so it can be upserted
  exactly once, in FIFO order. It is deliberately passive — generic over an opaque per-file
  payload `M`, never touches an `Embedder` or a store, and has no coupling to
  `apps/indexa/src/commands/deep.rs`'s or `crates/web/src/jobs_exec/deep.rs`'s job/file-walking
  logic — so a future integration PR can adopt it incrementally on both the CLI and web deep
  paths. **This PR lands the primitive only; it is not wired into any indexing path yet, so it
  does not speed anything up on its own.** Wiring it into the CLI `deep` command and the web deep
  job is deliberate, separate follow-up work (tracked on #367, which now covers just that
  integration). Covered by 8 hermetic unit tests (no Ollama/network needed): accumulating below
  the batch size doesn't flush prematurely, hitting the batch size triggers a flush boundary at
  the configured size, a file with more misses than one batch still completes exactly once, a
  final partial batch only flushes when the caller explicitly drains it (tail flush), scattered
  results route back to the correct originating file+slot without cross-file leakage even when a
  flush mixes many files' misses, and dim-mismatch/embed-failure counts re-attribute to the
  owning file despite a mixed flush.

- **Notes write-back loop — save an answer straight back into its pack.** New `indexa note add
  <pack> <title> <body>` (CLI) and `POST /api/packs/{name}/note` (web) attach a Markdown note to
  a Context Pack and best-effort reindex it, mirroring the MCP `add_note` tool that has had this
  since v0.76 — the CLI and web were the two remaining surfaces without it. Both write via the
  same shared `indexa_core::notes::write_note_file` + `Store::add_pack_paths` that `add_note`
  uses, so the durable half of the flow (file written + pack membership recorded) is identical
  across all three surfaces regardless of which one wrote it. The CLI reindexes in-process via
  `cmd_deep` (mirroring `pack refresh`'s reindex call — `mode: None` defers to the configured
  `[describer] mode` rather than overriding it); the web endpoint's durable write happens under a
  scoped store lock (never held across an `.await`/spawn) and the reindex runs as a background
  job using the exact same `job_slot_available` → `register_job` → `walk_for_job` →
  `run_deep_phase` shape `pack refresh` uses, except a full job queue skips the reindex instead of
  rejecting the request — the note is still saved either way. The chat UI gains a "Save to pack"
  control under every substantive answer, letting a user save the question+answer straight into a
  pack without leaving the conversation (built once and appended to the persistent message
  container, like the existing "broaden scope" offer, so it survives repaint; pack names are
  rendered via `textContent`, never `innerHTML` interpolation). No MCP change — tool count stays
  51.

### Changed

- **`sha2` 0.10 → 0.11 (dependency bump, #324 superseded).** `sha2` is declared once as a
  workspace dep (root `Cargo.toml`) and inherited by `crates/core` and `apps/indexa`. **This one
  matters because `sha2`'s output directly feeds `source_hash`** — `file_source_hash` and
  `dir_source_hash` (`crates/core/src/store/summaries.rs`) hash file content and roll it up into
  the Merkle-style directory hash that `deep`/`summarize` compare against on every run to decide
  whether a file needs re-embedding/re-summarizing. A digest-encoding change here would have
  silently re-flagged every stored summary as stale on upgrade — a real, expensive behavior
  change, not "just a dependency bump."
  **Not a pure version-string bump.** digest 0.11's `Output<D>` type changed from
  `generic_array::GenericArray` to `hybrid_array::Array`, which **dropped the `fmt::LowerHex`
  impl** the old type had — every `format!("{:x}", …)` call site over a sha2 digest failed to
  compile. Fixed by adding one shared `indexa_core::store::hex_digest` (byte-fold hex-encoder,
  `crates/core/src/store/types.rs`) that all 11 call sites now route through
  (`notes.rs`, `decisions/detectors/mod.rs` ×6, `store/types.rs::chunk_content_hash`,
  `store/summaries.rs` ×2, `apps/indexa/src/commands/sources.rs`) instead of hand-rolling the
  hex fold at each site.
  **Digest bytes proven identical, not assumed:** hex-encoding `Sha256::digest(b"test-input")`
  under sha2 0.10.9 (via the pre-bump `format!("{:x}", …)`) and again under 0.11.0 (via the new
  `hex_digest` helper) both produce
  `ae1608896372720b6ebb58261e0c0092c608324b0804bc99267c1753990faaa8`, matching an
  independently-computed reference (`printf '%s' "test-input" | shasum -a 256`, outside the Rust
  build entirely) — now a permanent regression test
  (`store::types::hex_digest_tests::matches_independently_computed_reference`).
  **Live cross-version proof, the direction that actually matters for users:** indexed a scratch
  fixture (2 files + their parent dir) with an 0.11-built binary, captured the stored
  `source_hash`/`generated_at` values, then ran `deep`/`summarize` again against that **same**
  database using a separately-built **0.10** binary (`git stash` back to the pre-bump tree) —
  it reported `skipped 2/2 files (unchanged)` and `0 summaries generated`, i.e. the pre-bump
  binary agrees with hashes an 0.11 binary wrote, exercising both `file_source_hash` (direct
  digest) and the `dir_source_hash` Merkle roll-up (multi-`update` + NUL-separator path) that the
  unit test alone doesn't cover. `source_hash`/`generated_at` were byte-identical across all three
  runs.
  **Two majors now coexist in the graph** — `sha2`/`digest` 0.11 (our own usage) alongside
  0.10 (pulled in transitively by `lopdf`, the PDF-parsing dependency, which doesn't yet allow
  0.11): confirmed via the lockfile diff (only `indexa`/`indexa-core`'s entries move), and
  `cargo deny check` (the required CI license/advisory gate) stays clean —
  `multiple-versions = "warn"`, not `deny`, and the three new transitive crates (`hybrid-array`,
  `const-oid`, the newer `crypto-common`) all clear the license allowlist.
  `apps/indexa-desktop/Cargo.lock` (workspace-excluded, separately committed) was regenerated
  with a targeted `cargo update --manifest-path apps/indexa-desktop/Cargo.toml -p sha2`; the diff
  is scoped to the same 6 sha2-chain packages, and `brotli`/`pcre2` pins are byte-identical
  before and after. **The nested-worktree Cargo workspace-discovery quirk** (this worktree lives
  under `.claude/worktrees/…`, itself nested inside the main checkout — `cargo`, when resolving
  the workspace-excluded desktop manifest, walks past its own exclude and picks up the outer
  checkout's workspace instead) hit `cargo update -p` directly this time, not just
  `generate-lockfile` as the tower-http entry below found — worked around the same way, by
  temporarily giving `apps/indexa-desktop/Cargo.toml` its own empty `[workspace]` table for the
  duration of the `cargo update` call, then reverting it (verified byte-identical, zero diff,
  before committing). The desktop app's own `cargo check --locked` was verified clean against the
  new lock via a scratch copy of the tree (same reason as above — running it in place hits the
  same quirk).
- **Web server latency + memory hygiene (scoped revival of #371, three of its four sub-fixes;
  re-derived against current `main` rather than reapplied verbatim — `packs.rs` had moved
  substantially under the pack-refresh feature, #464).** `GET /api/packs/:name/search` now embeds
  the query *before* taking the store lock (it used to hold the mutex across the whole embed
  round-trip, blocking every other request — list/create/other packs' search — for the embed
  call's full duration); `api_packs_suggest` and the newer `api_packs_refresh` already followed
  this release-before-slow-op shape, so this brings `api_packs_search` in line with them.
  `GET /api/logs/tail` now reads a bounded window (`read_tail_window`, ~512 bytes/line, clamped to
  [4 KiB, 256 KiB]) from the *end* of the day's log via a seek instead of loading the whole file —
  it also skips leading UTF-8 continuation bytes before the lossy decode, so a seek that lands
  mid-character never turns into a stray replacement glyph in the response. The UI CSS/JS/HTML
  bundle is now served with a content-hash `ETag`; a repeat load whose `If-None-Match` matches gets
  a bodyless `304 Not Modified` instead of re-downloading the bundle every time. **Deliberately
  excluded:** the reference PR's `jobs.rs` Progress-event-coalescing fix — superseded by a more
  thorough fix already on `main` (a dedicated `last_progress` field), so reapplying it would
  regress that.
- **Cheaper index hot loops (no change in results).** Two per-call patterns collapsed to batched
  or streamed forms, reviving and re-verifying the stalled `perf-hot-loops-d9` work against
  current `main`: `embeddings_for_chunks` (the MMR re-ranking pass's candidate-vector fetch) now
  runs one `IN (…)` query instead of one `query_row` per chunk id, mirroring the existing
  `paths_for_ids` pattern — a rough in-process before/after (interleaved, averaged over 100
  iterations per batch size) showed a consistent ~1.1×–1.9× speedup from 12 to 500 ids, never a
  regression. The MCP server's `ensure_ann` (builds/caches the in-memory ANN index for
  `ask`/`search`/`explain_retrieval`) now streams embeddings straight into the HNSW via a new
  `AnnIndex::build_from` + `Store::stream_chunk_embeddings`/`count_embedded_chunks`/
  `first_embedding_dim`, instead of collecting every vector into a `Vec` first — halving transient
  build memory on a large index; the built index indexes the identical set of vectors either way.
  Opening the DB now also sets `PRAGMA mmap_size` (256 MB) and `cache_size` (64 MB) so the
  blob-heavy dense scans fault pages in instead of paying a `read()` per row. Deliberately deferred
  (would touch files outside this change's scope): batching `directory_apps` writes into one
  transaction (the caller loop lives in `app_detect.rs`, not a store file) and mirroring the same
  `ensure_ann` streaming fix into the web server's `crates/web/src/handlers/ask.rs` (its own,
  separately-cached `ensure_ann`) — both still do their pre-existing, correct thing; only their
  hot-loop shape is unchanged.
- **`candle-core`/`candle-nn`/`candle-transformers` 0.9 → 0.11 (dependency bump, #428/#429/#430
  superseded).** A two-major-version jump for the pure-Rust inference stack behind the
  cross-encoder reranker (`crates/query/src/rerank.rs`, `[retrieval] rerank_backend =
  "cross-encoder"`). **No source changes were needed** — `rerank.rs`'s exact API surface
  (`Tensor::new`/`.unsqueeze`/`.get`/`.to_scalar`, `VarBuilder::from_mmaped_safetensors`,
  `debertav2::{Config, DebertaV2SeqClassificationModel::load, .forward}`) is unchanged across
  0.9→0.11; `cargo check -p indexa-query` was clean on the first try. Transitively, candle 0.11
  pulls in a new `gemm` matmul backend and bumps `tokenizers` 0.20.4→0.22.2 for its own internal
  use — `crates/query` keeps its own direct `tokenizers = "0.20"` dependency (rerank.rs constructs
  its own `Tokenizer` and never crosses candle's API boundary with one), so the tree now carries
  two `tokenizers` versions side by side; harmless (confirmed via `cargo tree -i candle-core`, which
  resolves to exactly one version) but worth knowing if a future bump wants to collapse it.
  `apps/indexa-desktop/Cargo.lock` (workspace-excluded, separately committed) was regenerated with a
  targeted `cargo update -p candle-core -p candle-nn -p candle-transformers`; the diff is scoped to
  candle + its new transitive deps (`ahash`, `castaway`, `compact_str`, `dary_heap`,
  `static_assertions`, the second `tokenizers`) plus a `windows-sys` version convergence (several
  loosely-pinned consumers — `mio`, `tokio`, `socket2`, etc. — unify onto the newer version candle's
  `gemm` dependency introduced; none of those consumers themselves changed version). The
  deliberately-pinned `brotli` (8.0.2) / `brotli-decompressor` (5.0.3) / `pcre2` (0.2.11) /
  `pcre2-sys` (0.2.10) versions are byte-identical before and after. **Reranker correctness,
  verified, not just compiled:** the `#[ignore]`-gated `candle_reranker_loads_configured_model` test
  (downloads `mixedbread-ai/mxbai-rerank-xsmall-v1` from HuggingFace, ~85 MB, already cached
  locally) was run on candle 0.9.2 *before* the bump and again on 0.11.0 *after* — both pass with
  the identical assertion: a full 3-document permutation is returned, and the obviously-relevant
  "Tokio async scheduler" passage ranks first (`order[0] == 1`) against two decoy passages
  (mitochondria, sourdough). Also re-run against the larger `mxbai-rerank-base-v1` variant on 0.11,
  same result. This is a genuine before/after ranking comparison, not just a load-without-erroring
  check — a load failure fails open (empty order, caught by the length assert); a subtly-wrong
  ranking would still return a full permutation but fail the `order[0] == 1` assertion, which it did
  not. **What this does *not* prove:** the non-ignored `cargo test --workspace` suite exercises only
  stub rerankers (`Reverser`/`Exploder`/`Garbage`) — zero candle code paths — so a green full suite
  on its own is not reranker evidence; the ignored-test runs above are the actual evidence.
  `apps/indexa-desktop`'s own `cargo check`/`cargo build --locked` were verified against the new
  lock (via a scratch copy — this worktree is nested under the main checkout, which trips an
  unrelated Cargo workspace-discovery quirk when building the desktop app in place; not a change
  introduced by this bump). `cargo tree -i openssl-sys` stays empty (unaffected — candle carries no
  TLS dependency).
- **`reqwest` 0.12 → 0.13 (dependency bump, #325 superseded).** reqwest 0.13 consolidated its TLS
  features — the `rustls-tls` feature name is gone, replaced by `rustls` — so every declaration site
  (`Cargo.toml`, `crates/{llm,embed,http-util}`; `crates/{update,web}` inherit via
  `workspace = true`) moved to `default-features = false, features = ["json", "rustls", …]`. The
  rustls backend itself changed too: 0.12's `rustls-tls` used bundled `webpki-roots` + the `ring`
  crypto provider; 0.13's `rustls` uses the OS trust store via `rustls-platform-verifier` and the
  `aws-lc-rs` crypto provider (built from source via `aws-lc-sys`, a new from-source C/asm dependency
  — still openssl-free, verified below; the only other newcomer worth naming is `openssl-probe`, a
  path-lookup helper for the OS cert store pulled in by `rustls-native-certs` — it has no OpenSSL
  linkage). `AGENTS.md`'s openssl-free invariant text and the `hf-hub` comment in the root manifest
  are updated to describe the new provider. **openssl-free tree reverified**: `openssl-sys` is
  absent from the dependency graph entirely on `aarch64-unknown-linux-gnu`, `x86_64-unknown-linux-gnu`,
  and `x86_64-pc-windows-msvc` (`cargo tree -i openssl-sys` errors "did not match any packages" on
  each, rather than printing an empty tree). Because `release.yml`'s aarch64-linux cross-compile job
  only runs on `v*.*.*` tags — never on this PR's own CI — the new `aws-lc-sys` build dependency was
  separately cross-compiled end-to-end for `aarch64-unknown-linux-gnu` in Docker, using the release
  workflow's exact toolchain (`gcc-aarch64-linux-gnu` + its `CARGO_TARGET_..._LINKER` on an x86_64
  host), to confirm it doesn't regress the Linux ARM64 release build the way the v0.43.0 native-tls
  incident did. `apps/indexa-desktop/Cargo.lock` (workspace-excluded, separately committed) was
  regenerated with a targeted `cargo update -p reqwest` — reqwest's two prior versions (0.12.28
  ours, 0.13.4 already pulled in by Tauri's updater) collapse into one; `brotli`/`pcre2` stay pinned
  at their existing versions; the desktop app was re-verified `cargo check`/`clippy --locked` clean
  against the new lock. The topbar now shows folder-summary coverage (`N of M folders summarized (P%)`) next to files/chunks, and the "context not built" banner is **path-aware** — a handful of summaries in one repo no longer hide that the selected folder has none. Hover actions collapse to one **Build context** verb (deep+summarize if the folder isn't searchable yet, summarize if it is); Re-scan / Refresh / Remove move into a ⋯ menu. Starting a job stays on the current view and offers "Watch progress" on the toast instead of yanking you into Activity. **Build context** on a folder that contains several detected projects refuses the whole-tree job and points at the per-project list. `GET /api/health` adds `summaries` + `thin_context`; a third banner names a thin hierarchical layer without calling it "stale". New `GET /api/projects` lists top-level detected apps with coverage so the welcome view can offer per-project Build context. Ask's **Agentic** toggle is labeled **Think harder**; a scoped answer on an unsummarized folder says so and offers the same button.
- **`tower-http` 0.5 → 0.7 (dependency bump, #328 superseded).** `crates/web/Cargo.toml`'s only
  direct tower-http dependency (`cors` + `trace` features, backing the web UI's `CorsLayer`) moves
  0.5.2 → 0.7.0; `reqwest` 0.13's own separate transitive `tower-http 0.6.11` is untouched
  (confirmed via `cargo tree -i tower-http@0.6.11`/`@0.7.0`, two independent entries). No source
  changes were needed — the `tower_http::cors::CorsLayer::new().allow_origin(...).allow_methods(...)
  .allow_headers(...)` builder chain at `crates/web/src/lib.rs:562` compiles unchanged across the
  0.5→0.7 jump. **This is the security-relevant bump this sweep flagged for live re-verification,
  not just a green compile** — the actual cross-origin-POST-returns-403 and bad-Host-returns-403
  behavior turned out to live entirely in the hand-written `guard::request_guard` middleware
  (`crates/web/src/guard.rs`), not in tower-http's `CorsLayer` (which only shapes the
  `Access-Control-Allow-*` headers browsers use to gate reading a cross-origin response; it never
  itself emits the 403 status). Verified live against a scratch `indexa serve --port 7699` booted
  over a `cp -c` clone of the real index DB (nothing real touched): cross-origin `POST
  /api/classifications/confirm` with `Origin: http://evil.example.com` → `403`; the same POST with
  a spoofed `Host: evil.example.com` header → `403`; the same POST with a matching
  `Origin: http://localhost:7699` or no `Origin` header at all → `422` (passes the security layer,
  rejected downstream by ordinary body validation — not a security block); a plain same-origin
  `GET /api/stats` → `200`. An `OPTIONS` CORS preflight against `/api/stats` returns
  `access-control-allow-origin: http://localhost:7699` regardless of the request's own `Origin`
  header, in both the evil-origin and matching-origin cases — the fixed single-origin allow-list
  behavior is unchanged, so a browser (unlike curl) still can't read a cross-origin response.
  `apps/indexa-desktop/Cargo.lock` (workspace-excluded, separately committed) was regenerated with
  a targeted `cargo update --manifest-path apps/indexa-desktop/Cargo.toml -p tower-http@0.5.2
  --precise 0.7.0`; the diff is scoped to the two `tower-http` package entries only, and the
  deliberately-pinned `brotli` (8.0.2) / `brotli-decompressor` (5.0.3) / `pcre2` (0.2.11) versions
  are byte-identical before and after. (Same nested-worktree Cargo workspace-discovery quirk noted
  in the candle-bump entry above hit `cargo generate-lockfile` here too — worked around this time
  by temporarily giving `apps/indexa-desktop/Cargo.toml` its own empty `[workspace]` table for the
  duration of the `cargo update` call, then reverting it before committing, since
  `generate-lockfile` itself turned out to force a full 786-package re-resolution in this
  environment where the targeted `cargo update -p` did not.)
- **Review inbox noise (detectors + web).** Archive questions no longer fire on generated/toolchain caches (`/build/`, `SourcePackages`, `.xcframework`, `DerivedData`, `Pods`, gradle wrappers, `/gen/`). Duplicate questions skip ubiquitous sibling manifests (`Cargo.toml`, `package.json`, `go.mod`, …) unless they are exact copies in the same folder. `sweep_filtered_noise` retro-dismisses the existing inbox on the next `index`/`prune`. The Review drawer groups cards by type and pre-fills the batch "under" folder when every open question of that type shares a path prefix.
- **Surface the product (web).** The toolbar **Export** menu lists named Context Packs and can create a pack from the selected folder — no need to open Settings. Map now opens on the coverage **Treemap** at whole-disk scope (the graph is a hairball there) and switches to **Graph** once you select a project-depth folder; an explicit tab click still sticks. Settings tucks passes / resources / insights / packs / weights under **More settings**. `docs/COMPETITIVE.md` "still open" list no longer claims Decision Ledger or token-savings are unshipped.
- **`deep --dry-run` estimates instead of fully parsing a large tree.** The preview used to parse
  *every* file just to count chunks — nearly a whole real `deep` minus the embedding calls, so
  previewing a large directory was slow. A tree of 64 files or fewer is still parsed in full (an
  exact count, no downside); a larger tree now parses an evenly-spaced ~64-file sample and
  extrapolates chunks-per-byte to the whole set, landing within a few percent of exact on real
  corpora while staying fast. The report says so explicitly (`chunks estimated from an N-file
  sample`). Deliberate accuracy-for-speed tradeoff #2 in the same command: the per-family
  breakdown now classifies every file by **extension** (`classify_file_by_extension`'s category —
  code/config/documents/media/data/archive/font/…) instead of by the MIME type from an actual
  parse. This is cheap and covers every file (the old MIME-based breakdown silently dropped any
  file that failed to parse), but extension-based classification can misjudge a file with a wrong
  or missing extension where MIME-sniffing would have caught it.

### Added

- **Context Pack staleness detection + `pack refresh` (CLI, web, and `stale_files` on all three
  export surfaces).** A pack's members can drift from what was indexed — edited without a
  rescan, or deleted — and nothing said so. New `Store::stale_pack_paths(pack_id)`
  (`crates/core/src/store/packs.rs`) expands each member (file or directory) to its *indexed*
  files, stats the **live** disk mtime, and flags anything no longer current per
  `chunks_current_for_mtime` (the same caller-supplied-live-mtime check `deep` already uses) —
  a member that can no longer be stat'd (deleted) counts as stale too. `indexa pack show` now
  prints a stale-file count when it's non-zero.
  New `indexa pack refresh "<name>"` (CLI) and `POST /api/packs/{name}/refresh` (web,
  background job with a **Refresh** button per pack row) reindex just the stale members —
  chunk content only, no rescan of the rest of the pack. All three export surfaces — CLI
  `pack export`, web `GET /api/packs/{name}/export`, MCP `export_pack` — now report the live
  count in the XML header as `stale_files="N"` (confined to the XML path; `md`/`json` have no
  wrapping header to hang the attribute off).
  **Design decision — flag, don't auto-remove.** A member whose file has vanished from disk
  entirely is left in the pack (not silently dropped) so it keeps showing as stale until the
  user explicitly `pack remove`s it — mirroring the Decision Ledger's
  `decisions::expire_vanished_decisions`, which *expires* a question whose evidence left the
  index rather than deleting the record. This is safe to do unconditionally because `walk()`
  is fail-open on an unreadable/missing root (`Err(_) => WalkState::Continue`), so handing
  `cmd_deep`/the web job a vanished path just yields zero entries for that root instead of
  aborting the reindex of the pack's other stale members. Each refresh attempt is recorded as
  a `pack_events` `"refreshed"` row (new CHECK-widening migration, schema v7) noting the
  reindexed/vanished split, visible in `pack show` history and the OKF bundle's `log.md`.
  **Caveat, stated plainly rather than papered over:** this is chunk-level only — a refresh
  brings embeddings/chunk content current but does not touch prose summaries, so
  `stale_files="0"` right after a refresh doesn't guarantee a folder's summary text reflects
  the new content too; a separate `indexa summarize <path>` is still needed for that, same as
  it always has been.
  **Scope note:** MCP's `export_pack` gained only the `stale_files` header field — no `refresh`
  param and no staleness line on `get_pack`, keeping `crates/mcp/` changes minimal for this PR.
- **Two more pinned invariant tests, plus the doc/dead-reference gaps they caught.**
  `every_get_element_by_id_call_resolves_to_a_real_html_id` (`crates/web/src/lib.rs`) is a
  third guard on the `include_str!`-concatenated web bundle: every literal
  `getElementById('…')`/`getElementById("…")` call in `UI_JS` must resolve to a static
  `id="…"` in `UI_HTML`, with an explicit, commented allowlist for the handful of ids
  created at runtime (`document.createElement` + `.id =`, or built into an `innerHTML`
  template string). Ran against the pre-existing bundle it flagged 6 ids with no static
  match; all 6 triaged as genuinely dynamic (2 banners in `27-health.js`, three
  export-slice/classify fields in `05-summary.js`) — zero dead references found, so the
  guard is preventive going forward, not a fix for a live bug. `every_config_field_is_mentioned_in_docs`
  + `all_config_fields_list_stays_in_sync_with_the_struct` (`crates/core/src/config.rs`) do
  the same for `docs/config.md`: every `Config` field (hand-enumerated as
  `ALL_CONFIG_FIELDS`, since Rust has no runtime struct-field reflection) must be mentioned
  in the docs, and the list itself is cross-checked against a `toml::Value` walk of
  `Config::default()` so a newly-added field can't silently go missing from both places at
  once. That walk was considered as the *sole* source (mirroring `non_default_keys` in the
  same file) and rejected: it silently omits every `Option<T>` field defaulting to `None`,
  which is exactly the category most likely to go undocumented. This run caught 9 real
  gaps — `retrieval.rerank_model`, `describer.contextual_prefix`, `describer.num_ctx`,
  `parsers.max_file_mb`, `parsers.video.fps_sample`, `parsers.video.max_frames`, and the
  entire `[api_keys]` section (`openai`/`anthropic`/`google` — persisted cloud-provider
  keys were never documented at all) — now fixed in `docs/config.md`, including a new
  **API keys** section. (Note: the review plan that flagged this test as missing had also
  named `claude_bin`, `tool_profile`, `catalog_url`, `include_sensitive`,
  `redact_at_index`, `[review]`, `[sources]`, `auto_select_model`, and `"git-poll"` as
  gaps — all nine were already documented on `main` by the time this landed, i.e. that
  list was stale, not a live backlog.)
- **Ask: stop a streaming answer, and click a cited source to open it.** The Ask button now morphs
  into **Stop** while an answer is streaming — it aborts the request via `AbortController`, keeping
  whatever streamed so far (a muted "Stopped.", not a red error) — and Enter no longer fires a
  second ask over an in-flight one. Each cited **Source** is now clickable (and
  keyboard-activatable) to open that file's summary, the same `showSummary()` navigation the
  tree/search results already use.
- **Local contextualized-chunk embeddings — deterministic contextual prefix (`[describer]
  contextual_prefix`, default off).** The free, local sibling of Anthropic-style Contextual
  Retrieval: at index time each cache-miss chunk's *embed input* is prefixed with its file path,
  section heading, and a capped document-context snippet, so the stored embedding reflects where
  the chunk sits in the whole document — the idea behind Voyage AI's voyage-context-4, realized
  locally with the existing embedder at **zero token cost** (no LLM call, unlike
  `contextual_retrieval`). If both are enabled the LLM path wins. The prefix is applied to the
  embed text **only** — the stored/hashed chunk text is untouched, so the embedding cache and FTS
  index are unaffected. Wired identically in the CLI and web deep paths; new pure helpers
  `build_context_prefix` / `contextual_prefix_texts` in `indexa_query::contextual` (unit-tested).
- **`[chunking] size` / `overlap` are now honored by every word-window parser.** The config existed
  but was dead — every word-window parser (PDF, Office, EPUB, email, HTML, Markdown, plain text, …)
  hardcoded 800-word chunks / 100-word overlap. Chunk sizing now threads through a defaulted
  `Parser::parse_chunked` trait method (the public `Parser` API and every external/plugin parser are
  unaffected — the default delegates to `parse`), built once per run via `Registry::with_chunk`.
  Code/image/media parsers don't word-window (`CodeParser` chunks by tree-sitter AST node instead),
  so `size`/`overlap` don't apply to them — by design, not an oversight. Defaults stay **800 / 100**,
  so an index built without a `[chunking]` block is byte-identical to before. `strategy` remains a
  forward-looking selector (nothing branches on it yet); it stays orthogonal to `[describer]
  contextual_prefix` (boundaries vs. embed input).
- **Dense-mode retrieval eval recipe + manual workflow.** The hermetic CI gate scores sparse-only
  (no Ollama), so it can't measure an embedding change. A new `#[ignore]`-gated
  `dense_rrf_eval_over_golden` test and a `workflow_dispatch`-only `dense-eval` GitHub workflow run
  `indexa eval … --mode rrf` against a populated index (Ollama + `nomic-embed-text`), gating on
  hit_rate/MRR/recall/nDCG so a dense change (contextual-prefix, reranker) is promoted only when
  proven non-regressing. `docs/methodology.md` documents the baseline-vs-branch A/B recipe.
- **`indexa eval --rerank`.** The eval gate scored `retrieve()` alone — it structurally could not
  exercise the cross-encoder/LLM rerank pass, since that only runs afterward in the real `ask`
  pipeline. The new flag threads eval's retrieval call through the exact same rerank dispatch `ask`
  uses (`qa::synthesize::retrieve_and_rerank` and `qa::explain::explain_retrieval` now share it too,
  via a new `rerank::apply_configured_rerank`, instead of three near-identical copies), so a
  reranker regression is finally measurable via `indexa eval golden.json --rerank`. Off by default
  (additive — no behavior change for existing callers/CI); preflights Ollama when configured, so an
  unreachable LLM fails the run loudly rather than silently scoring an un-reranked pass as reranked.
  Comments in `crates/query/src/eval.rs`, `crates/cli`, `ci.yml`, and `dense-eval.yml` that
  (accurately, at the time) described the gap are updated to describe the fix.
- **Configurable cross-encoder reranker model (`[retrieval] rerank_model`).** The candle DeBERTa-v2
  reranker's model was hardcoded to `mixedbread-ai/mxbai-rerank-xsmall-v1`; it's now a config knob.
  All three mxbai-rerank-**v1** variants share the same architecture, so `base-v1` (~370 MB) and
  `large-v1` (~870 MB) are drop-in higher-quality options. Default stays xsmall (behavior-neutral);
  only applies when `rerank_backend = "cross-encoder"`. (v2/Qwen is a different arch — not supported.)
- **Binary-detection scan filter (`[scan] skip_binary`, whole-computer groundwork).** Off by default
  (ordinary repo scans stay metadata-only/fast). When enabled, the walk NUL-sniffs each file's first
  8 KB (ripgrep's `is_binary` heuristic) and the `deep` phase skips flagged binaries — so a
  machine-wide scan doesn't open and try to parse executables/images/DB blobs. The entry is still
  recorded (metadata preserved); only content parsing is skipped. Fail-open (an unreadable file is
  never flagged). The NUL heuristic is now a single shared `indexa_core::text::is_binary`, reused by
  the file-preview `binary` flag.
- **Itemized per-answer savings — "show the math" (Savings Step 2).** The impact readout after an
  `ask` (`served X vs Y of source — N% less`) can now be expanded into the **per-file** breakdown
  behind it: each cited file's full source size, sorted largest-first, summing to the aggregate. New
  `Store::counterfactual_sizes_for_paths` (the aggregate now sums it — one source of truth) +
  `ImpactBreakdown`/`ImpactItem` in `indexa_query`. Surfaced everywhere: web **"Show the math"** table
  under the answer, CLI `indexa ask --explain-savings` (and `--json` `savings`), and an opt-in MCP
  `ask` `explain_savings` param. MCP tool count unchanged (47).
- **A 4-wave feature backlog from external sources (Open Knowledge Format, ripgrep, GitNexus,
  DeusData/codebase-memory-mcp) — 24 features deepening pack interop, code-graph intelligence, index
  freshness, and agent distribution.** `SCHEMA_VERSION` moved 1→5 across the two waves that touched
  storage; the MCP tool surface grew **47→50**.
  - **Wave 1 — quick wins, no schema changes:** risk-grouped, depth-labeled `blast_radius` output
    (`grouped: true` / `--grouped`, GitNexus's WILL BREAK / LIKELY AFFECTED / MAY NEED TESTING
    contract); staleness attestation on `ask`/`search` citations (`[retrieval] staleness_flags`,
    default on — a cited file changed since indexing is flagged inline); UTF-16/BOM transcoding for
    the text-family parsers (`[parsers] encoding`, default `"auto"` — fixes silent data loss on
    PowerShell redirects and Notepad "Save as UTF-16" files); export renderers now carry summary
    provenance (`model`/`generated_at`/`source_hash`) that `SummaryRecord` already stored but every
    renderer dropped; `.indexaignore`, a highest-precedence git-independent ignore layer with `!`
    re-includes; Mermaid call-graph diagrams in pack exports (`--include-graph=mermaid`); `indexa
    doctor` now reports the loaded config file and every non-default key in effect; `path:`/`ext:`
    predicate grammar for free-text `search`/`ask` queries (`[retrieval] query_predicates`, default
    off).
  - **Wave 2 — code-graph & memory deepening:** a `symbols` table (kind + line range per top-level
    symbol) and heritage edges (`extends`/`implements` across Rust/Python/JS/TS/Java/C++, surfaced via
    `include_heritage` on `blast_radius`/`dependencies`); **three new MCP tools** — `changed_impact`
    (git diff → changed symbols → blast radius, one call), `trace_path` (BFS shortest call-graph path
    between two symbols/files), `symbol_context` (360° symbol view: definitions, callers, heritage,
    outgoing references); note/decision anchoring to code (`add_note(anchor: ...)`, joined into
    graph-tool output); co-change edges from git history (`indexa graph --compute-co-change`,
    `related_files(include_co_change)`).
  - **Wave 3 — distribution & freshness:** `indexa install-hooks [--write]` generates Claude Code
    hook config (project-scoped only) — a SessionStart hook injects a freshness summary, an optional
    PreToolUse-on-Grep hook injects related indexed context — plus a shipped SKILL.md teaching an
    agent which Indexa tool fits which question; MCP tool-surface profiles
    (`indexa mcp --tool-profile core` serves a ~10-tool subset, un-advertised *and* un-callable for
    the rest; default `full` is byte-identical to before); `[scan] auto_reindex = "git-poll"`, a
    persistent background task watching each indexed git root's HEAD/working-tree state at an
    adaptive interval and re-indexing on change (baseline advances only on a successful reindex).
  - **Wave 4 — packs interop & pipeline breadth:** an append-only `pack_events` history table
    (giving packs an `updated_at` and a changelog source); OKF-conformant pack bundle export
    (`--format okf` — one Markdown file per item with YAML frontmatter, a progressive-disclosure
    `index.md`, and a generated `log.md`; pure Markdown, no `viz.html`); `indexa pack import <bundle>`
    reconstructing a pack from an OKF export with checksum conflict detection; runtime preprocessor
    hooks (`[[parsers.preprocessor]]`, config-file-only — an external command's stdout is indexed as
    text for long-tail formats, with a timeout + output-size cap and graceful fallback to native
    parsers on any failure); transparent gzip content indexing (`[parsers] compressed`, default
    off — a standalone `.gz` file's decompressed content is indexed via its inner extension;
    `.tar.gz`/`.tgz` are unaffected); persisted architecture-map modules (`indexa graph
    --compute-modules` / `--modules`, MCP `code_graph`'s `modules: true`, `[graph] modules` config —
    clusters the code graph via Louvain, directory-prior-boosted, into named functional areas each
    labeled by a short local-LLM call; a web "Modules" toggle reads the persisted table, kept separate
    from the existing live "Communities" overlay).
- **Compressed content indexing now covers zstd, xz/lzma, and brotli — not just gzip.** The
  transparent-decompression parser (`[parsers] compressed`) gains three more codecs alongside the
  existing gzip support: `.zst` (`ruzstd`), `.xz`/`.lzma` (`lzma-rs`), and `.br` (`brotli`). All
  three are pure-Rust implementations — no C toolchain or system library required, keeping the
  build matrix as simple as before. Same single config flag gates all four codecs; `.tar.<codec>`
  and its short aliases (`.tgz`/`.tzst`/`.txz`) are unaffected either way — those stay the archive
  parser's job regardless of codec.
- **Named file-type sets in search predicates (`type:python`, etc.).** A ripgrep-style curated
  multi-extension shorthand joins the existing `path:`/`ext:` query predicates
  (`[retrieval] query_predicates`) in MCP `search`/`ask` — `type:python` matches `.py` or `.pyi`
  in one token instead of two separate `ext:` predicates. Deliberately a query-time filter (a
  post-hoc hit filter over an already-indexed corpus), not a scan-time indexing filter — an
  indexing-time positive allowlist would have interacted badly with the existing reconcile/prune
  logic (files excluded by a type filter would look identical to files genuinely deleted from
  disk). An unrecognized type name is never silently swallowed; it passes through as ordinary
  query text, same safety property `ext:`/`path:` already have.

### Performance

- **`indexa scan` streams the walk instead of buffering the whole tree, and reconciles ghosts by
  generation instead of an in-memory `HashSet` (D5).** The walker's `walk()` collected every
  discovered entry into one `Vec` before any reconciliation began, and ghost-pruning built a full
  live-path `HashSet` to diff against stored rows — both scale peak memory with total file count. A
  new `walk_streaming` yields entries incrementally (`walk()` is now a thin collector over it, so
  every existing caller is unaffected); `entries.scan_generation` (new nullable column, `SCHEMA_VERSION`
  8, no backfill — existing rows stay `NULL` until the next scan re-stamps whatever's still live)
  tags every row a scan upserts, and a new `reconcile_by_generation` deletes anything under the
  scanned root whose generation isn't the current one via a subquery-based delete cascade (shares the
  same artifact-table list as the exact-path delete path, `ENTRY_CHILD_TABLES`, so the two deletion
  routes can't drift out of sync) — no ghost-path list ever held in memory, so a mostly-deleted root
  stays bounded regardless of ghost count. `[scan] ignore` / gitignore-aware walking is unaffected.
  Live-verified: scanning a fixture, deleting a file, and rescanning correctly reports "removed 1
  ghost rows" and leaves every surviving entry untouched.
- **Allocation-light brute-force dense search.** The cosine scan behind `ask`/`search` (the exact path
  used below `ann_min_chunks` and for scoped queries) previously decoded each chunk's embedding into a fresh `Vec<f32>`,
  materialized its path string, recomputed the query norm for every row, and full-sorted *all* rows to
  take the top-k (~1 GB decoded per query at 300k chunks). It now hoists the query norm once, computes
  the dot product and row norm in a single pass directly over the stored bytes (no per-row vector),
  keeps only the top-k in a bounded heap, and resolves paths once at the end. Results are **byte-for-byte
  identical** (a new oracle test asserts the exact top-k) — same answers, far less work per query.
- **Opening the index skips redundant schema work.** Every `Store::open` re-ran the full DDL
  (~20 `CREATE … IF NOT EXISTS`) plus ~10 `pragma_table_info`/`sqlite_master` migration probes and a
  `wal_checkpoint(TRUNCATE)` — on every open, and the MCP server opens a fresh connection per tool call
  and the Q&A path per question. The schema is now stamped with `PRAGMA user_version`; an already-current
  DB skips straight past the DDL + migration probes (old DBs still migrate and re-stamp), and the
  open-time WAL truncate now only runs when the WAL has actually grown large. Faster, quieter opens with
  no behaviour change.
- **Faster directory scanning.** The walker was hard-capped at 4 threads, funneled every entry through a
  single shared-mutex `Vec`, and classified each directory three separate times (each doing filesystem
  `stat`/`exists` syscalls). It now defaults to all cores (floored at 4, tunable via `[scan] threads`),
  gives each worker its own buffer merged once at the end, and classifies each directory a single time —
  a 2–3× scan speedup on many-core machines with identical output at any thread count (a new test asserts
  the entry set is thread-count-invariant).
- **Fast dense retrieval on by default, now including MCP.** `[retrieval] ann` (the in-memory HNSW index)
  now defaults to **on**, so large indexes get fast approximate dense retrieval automatically in the
  long-lived `serve` and `mcp` servers — it only engages above `ann_min_chunks` (50 000) and falls back to
  the exact brute-force scan below that and for scoped queries, so small indexes and one-shot CLI `ask` are
  unchanged. The **MCP server** (the primary AI surface) previously *never* used the ANN index and
  brute-force-scanned every `ask`/`search`/`explain_retrieval`; it now builds and caches the same
  watermark-keyed index the web server does. Set `ann = false` to force exact brute-force everywhere.

### Fixed

- **Streamed answers now trim a hallucinated next-turn like the non-streaming path does (revives
  #380 against current main).** `ask` synthesis occasionally has the local model "keep going" past
  the real answer with an invented next `QUESTION:`/`ANSWER:` turn (observed live — the
  `QUESTION:/ANSWER:` prompt frame invites an instruct/base model to role-play a continuation).
  `crates/query/src/qa/synthesize.rs`'s non-streaming path already caught this
  (`trim_continuation`, cutting at the first `\nQUESTION:`/`\nQuestion:`/`\nQ:`/`\nANSWER:`/
  `\n\nQUESTION` marker), but the **streaming** paths — `answer_stream_with_ann_history` here and
  `agentic::answer_agentic_stream_history` — pushed every generated fragment straight through to
  the caller and returned the untrimmed `full.trim()`, so a streamed answer could both *display*
  and *persist* (session/conversation history) the fabricated turn. A new `StreamTrimmer` applies
  the same marker cut incrementally: it withholds the last 9 bytes of the accumulated text (one
  short of the longest marker, `\n\nQUESTION`) at every fragment, using the existing
  `floor_char_boundary` helper (`crates/core/src/text.rs`, the same boundary-safe pattern
  `qa/retrieve.rs`'s truncation already uses) so a multi-byte character is never split; once a
  complete marker appears it stops emitting for good, and the final persisted answer
  (`StreamTrimmer::finish`) is byte-identical to what `trim_continuation` would produce from the
  same generated text. This is a distinct bug from the AGENTS.md "verified non-bug" note about
  `trim_continuation`'s own byte-slicing (that note is about the function's internals never
  splitting a UTF-8 boundary because every marker it looks for starts with an ASCII `\n`) — this
  fix is about the streaming paths never calling any trim logic at all, and does not touch or
  relitigate that internals question.
- **Agentic ask never reranked its merged pool; two intent gates ignored the rewritten query.**
  Small revival of #383 — most of that PR's scope (conversation-rewrite driving retrieval, the
  shared `apply_configured_rerank` helper) had already landed via other work in this sweep;
  these were the two gaps left. `crates/query/src/qa/agentic.rs`'s hop loop only sorted its
  merged candidate pool by fused RRF score across hops — it never called
  `apply_configured_rerank` at all, so a multi-hop agentic answer's citations skipped the
  cross-encoder/LLM rerank pass the one-shot `ask` path already ran. It now reranks the merged
  pool (same call shape as `synthesize.rs`'s `retrieve_and_rerank`, fail-open) right before
  returning it for synthesis — one extra LLM/cross-encoder call at the end of the loop when
  `cfg.rerank` is on (skipped, same as the one-shot path, when the pool has fewer than two
  hits). Separately, in `crates/query/src/qa/synthesize.rs`, the
  `want_clusters` (GraphRAG) and project-overview-budget gates called `is_broad_intent` on the
  raw follow-up `question` instead of the conversation-rewritten `search_query` retrieval
  actually searched with — so a follow-up like "what about it" that only reads as broad *after*
  being resolved to something like "what is this project about" got the narrow, non-broad
  treatment. Both gates now key on `search_query`.
- **MCP response caps + four agent-surface behavior fixes (FM-3, revives #374 against current
  main).** Response caps, each with a truthful "N, showing first M" / "N of M" header:
  `dependencies` caps imports/defines/calls (and, with `include_heritage`, extends/implements)
  at 100 per group; `insights_duplicates` caps at 50 clusters; `list_classifications` /
  `list_files_by_category` clamp `limit` to `[1, 500]`; `get_chunk_context` clamps `radius` to
  25 (a 51-chunk window), so none of these can dump an unbounded response into an agent's
  context. Behavior fixes on `ask`: `catalog: true` now defers to `synthesize: false` (the
  richer retrieval-only slice) instead of silently winning, matching the documented precedence
  on `AskParams::catalog`; the "pass the same session_id to follow up" footer now prints only
  when the turn is actually recorded (`answer.synthesized`) — a retrieval-only turn stores
  nothing, so promising a follow-up under that id was misleading. Separately, `search` with
  `mode: "dense"` now returns an explicit "embedder unavailable" error instead of silently
  falling back to an empty candidate pool and reporting a genuine-looking "No results" — `rrf`
  mode is unaffected (still falls back to the sparse arm on an embedder failure). `search_pack`
  and `export_pack` now record savings/impact telemetry like every other retrieval tool (they
  were the only two pack tools that didn't); both use the existing untagged `record_tool_usage`
  path, matching every other MCP recording site today — basis-tagging the MCP surface with
  `BASIS_RENDERED_RESPONSE` (#457's `served_basis` constants) is still the separate, deferred
  follow-up that PR called out, not done here. All 8 sub-fixes from the reference PR (#374,
  originally scoped against a July `main`) were re-verified against current `main` and found
  still present — none had been fixed by intervening work (`who_imports`'s existing "showing
  first N" cap, added separately since #374 was opened, is reused here as the house style for
  `dependencies`'s new cap, not a fix that made `dependencies` itself redundant). Live-verified
  the `catalog`/`synthesize` precedence and session-footer fixes over a real MCP stdio JSON-RPC
  handshake against a live index; the other six sub-fixes are covered by unit tests. Tool count
  unchanged (50).
- **Savings ledger now records what each row *measured* (`served_basis`) — core/CLI/web half.**
  The `tool_usage` ledger behind the "tokens saved" figures on `status` / `/api/impact` blended
  different accountings into one untagged column: web/CLI `ask` records answer text + delivered
  citations, `cli search` records the full rendered response — so the aggregate mixed bases and
  "show the math" couldn't reconcile per-surface. Each of these recording sites now tags its row
  with a `served_basis` (canonical `BASIS_*` constants in `indexa_query::impact`), added as a
  migration-guarded `tool_usage` column (`SCHEMA_VERSION` 5 → 6; existing indexes migrate in
  place, legacy rows read as *unspecified*). `indexa status` (text and `--json`) and `/api/impact`
  show a per-basis split (the text form only when more than one basis contributed). **The MCP
  server's recording sites are a separate, deferred follow-up** — until that lands, every MCP-tool
  row (still the majority of usage on a real index) reads as `unspecified`, same as before this
  change; no MCP tool count or wire shape changed here.
- **Retrieval polish: byte-consistent project-overview budget + tighter code-intent trigger.** The
  project-overview block was assembled against a byte-based budget guard (the child-line loop and
  the caller's chunk-budget subtraction) but hard-capped by *character* count at the end, so for
  multibyte content (Arabic, CJK, emoji) it could silently overrun its byte budget; it's now capped
  at the actual byte budget, still landing on a UTF-8 char boundary. Separately, the bare locators
  "where is" / "which file" no longer trigger the ×1.6 code-intent boost on their own — they're just
  as common in plain prose ("where is the budget spreadsheet") as in code questions — they now
  require either a co-occurring named code file (e.g. "where is parse defined in `retrieve.rs`") or
  an implementation-action verb ("where is X **computed**/**handled**/**parsed**/…", which is asking
  about behavior, not a document's location — "where is auth handled?" and the self-golden "where is
  the memory budget computed" still trigger it). Strong terms (`function`, `method`, `struct`, a
  snake_case symbol, …) are unchanged, matched via exact `Path::extension()` rather than a `.ext`
  substring scan so `.h`/`.c` can't false-positive on `.html`/`.csv`/`.conf`/`.cfg`.
- **Map tab was unusable at whole-disk scope — Treemap showed one cell, Graph was a
  vendor-choked hairball.** Three fixes, one PR:
  - **Treemap single-child descent (server-side).** `build_coverage_treemap`
    (`handlers/stats.rs`) computed each root, then walked a fixed `max_depth` of 4 down
    from it — but a whole-disk index's real structure is a synthesized root chained
    through several single-child directories (`/` → `Users` → `name` → `development` →
    `projects` → *first actual branch point*) before anything interesting happens, so the
    depth budget was spent entirely on the boring chain and the treemap rendered exactly
    one undifferentiated cell. Each root now walks down while it has exactly one
    directory child **whose own child set isn't empty** (never landing on a node that
    would render zero cells) and emits from the landing node instead — spending the full
    depth budget below the interesting node. Fixed **server-side, not client-side**: a
    client-only descent would burn depth walking the chain and could land on a node whose
    `children` were never serialized at all (outside the depth-4 window), rendering "No
    sub-directories" — strictly worse than today's one cell. The skipped chain is folded
    into the emitted root's `name` (e.g. `development/projects`) so the breadcrumb keeps
    its "up" trail; `12-treemap.js` carries a matching (normally-inert) client-side
    descent as defense in depth, guarded the same way. Also fixed while in the area: (1)
    zero-chunk sibling directories (the common case before `deep`/`summarize` has run)
    all computed the *same* cell area under the old `size / totalSize` normalization —
    `Math.max(size,1)` clamped the numerator but not the denominator, so every zero-chunk
    child claimed 100% of the area and squarify's greedy row-fill only ever placed the
    first one, silently dropping the rest; normalizing against the sum of the *clamped*
    sizes fixes it without changing real (non-zero) layouts. (2) `renderRootPicker`
    `insertBefore`d a new `.treemap-root-picker` on every `loadTreemap()` without removing
    the last one, so pickers stacked up across the auto-refresh that follows a finished
    job — now removes any existing picker first.
  - **Graph default scope re-scoped to a real project, not the whole disk.**
    `19-graph.js`'s `loadGraph()` populated the scope `<select>` from `/api/roots` and
    defaulted to `roots[0]` — the alphabetically-first indexed root (`root_paths()` orders
    `ORDER BY path`; a stale code comment at `handlers/graph.rs` claimed it picked "the
    largest," which was never true and is now corrected). At whole-disk scope the call
    graph is ~250 nodes / ~300 edges of unreadable hairball. It now populates the
    selector from `GET /api/projects` (backed by `top_projects_under()` — already
    filtered to real, non-nested, non-vendored project roots) and defaults to the first
    detected project instead, falling back to `/api/roots` only when no projects have
    been detected yet so the selector is never left empty. Seeds from the sidebar's
    current selection when it's already at project depth. The Graph tab itself is
    **not** gated/disabled — a disabled `<button>` would swallow the synthetic
    `.click()` the ARIA tablist handler uses and drop out of keyboard tab order, and
    `pickMapView()` can still programmatically select `'graph'` regardless.
  - **Vendored/generated noise filtered out of the code graph, in core, before
    truncation.** `code_graph_scoped` (`crates/core/src/store/edges.rs`) sorts its edge
    list by weight and truncates to `max_edges` — filtering noise out *after* that point
    (as the web handler alone could have done) recovers nothing, since a noisy edge has
    already consumed a slot a real edge should have had. The existing
    `is_project_noise_path` (already shared between `top_projects_under` and the
    `/api/projects` welcome list) now also runs against the graph's edge list via
    `raw.retain(...)` **before** sort+truncate, and gained two new fragments: `.min.js`
    and `.bundle.js` (matched against file paths — the directory-fragment list like
    `/vendor/`/`/node_modules/` already existed, these two are the file-suffix
    counterpart). **Blast radius:** `is_project_noise_path` is shared, so this change
    affects three consumers, not just the web Graph tab — the MCP `graph` tool
    (`crates/mcp/src/graph.rs`, same `code_graph_scoped` call) and
    `recompute_graph_modules` (`crates/query/src/modules.rs`), which **persists** the
    architecture-map table to the database, so the module boundaries `indexa graph
    --compute-modules` writes can shift on the next run now that vendored files can no
    longer anchor a module. Existing `code_graph_scoped` test fixtures use no
    vendor-shaped paths, so none of them changed behavior.
  - `scripts/web-smoke.mjs`'s fixture gained a `wrap/{a,b}/` single-child-then-branch
    shape (previously every fixture directory was either the root or a childless leaf,
    which couldn't exercise the descent at all) and a new assertion that the Treemap
    renders ≥2 cells on first paint through the app's own tab switcher — the required
    `web smoke (headless Chrome)` CI job now locks this in.
- **Code-graph edges migrations no longer risk silently dropping rows.** Both one-time table-recreates
  that widen the `edges.kind` CHECK constraint — to add `'calls'` (D2), and separately to add
  `'extends'`/`'implements'` (2.2, heritage edges) — copied rows with `INSERT OR IGNORE SELECT *`,
  which swallows any row that fails to insert instead of failing the migration. Both now copy explicit
  columns with a plain `INSERT` (like the `chunks` migration): a row the new CHECK accepts is preserved
  as before; a row it rejects for any reason now fails the migration loudly (the IMMEDIATE transaction
  rolls back, leaving the original table untouched and the error visible) instead of vanishing without
  a trace. Since both migrations only ever widen the CHECK, no valid row from either prior schema can
  be affected in practice — this closes the failure mode for already-corrupt data, not a reachable path
  for ordinary indexes. Locked by four new upgrade tests (two per migration site) that build a
  pre-widened `edges` table and assert every seeded row survives `Store::open`, plus a discriminating
  test per site proving a row that violates even the old CHECK now fails the open loudly rather than
  being dropped.
- **Cross-encoder reranker: `unsafe impl Send`/`Sync` and a permanently-poisoned failed load.**
  `CandleInner` (the loaded DeBERTa-v2 model + tokenizer) was marked `unsafe impl Send`/`Sync` so a
  `&CandleInner` could be smuggled across the `spawn_blocking` boundary as a raw `usize` pointer cast
  back on the other side — but `CandleInner` is naturally `Send + Sync` (candle CPU tensors and HF
  tokenizers are structurally thread-safe), so both `unsafe impl`s and the pointer round-trip are
  gone; the model is now loaded and used entirely on the blocking thread it's cached on. Separately,
  the singleton cache was a `OnceLock<anyhow::Result<CandleInner>>` — once a load failed (a transient
  file lock, disk hiccup, or OOM), the `Err` was cached forever and every later rerank call failed
  too, even after the underlying problem cleared. Replaced with a small `RetryCache<T>` (`Mutex<Option
  <Arc<CandleInner>>>`) that caches only a *successful* load: a failed load leaves the slot empty so
  the next call retries, and concurrent callers serialize on the lock while a load is in flight rather
  than each kicking off their own parallel attempt (no thundering herd on a still-broken load). No
  ranking/scoring behavior change — `apply_configured_rerank` and the rerank algorithm are untouched.
- **The "hierarchical %" coverage figure (web) was neither a file nor a folder
  percentage.** The topbar stat and the thin-context banner both computed
  `100 * summaries / entries`, but `summary_count`/`entry_count` are unfiltered
  `COUNT(*)` queries over `summaries`/`entries` — both tables hold file AND dir rows
  side by side, so the result was an uninterpretable mix of file and folder coverage,
  and the topbar additionally mislabeled the dir-inclusive entry count as `" files"`.
  Both now use `/api/map`'s already-computed, correctly-scoped figures: the topbar
  shows `total_files` for the file count and `built`/`total_dirs` (true directory
  coverage) for the percentage, explicitly labeled "folders"; the banner does the
  same. `GET /api/health`'s `thin_context` trigger moved off the same blended ratio
  onto the identical directory-only computation (`coverage_stats`), so the banner's
  own gate now matches what its text says — a repo with strong file coverage but no
  folder roll-ups yet correctly reads as thin, and a repo with zero directories (only
  possible for a genuinely empty index — the scanned root itself always lands a
  `kind = 'dir'` row) has nothing hierarchical to warn about. Threshold stays 10%,
  applied to the true (smaller) directory population.
- **Stored XSS in the web UI: a hostile filename, dirname, pack name, or weight target could
  execute arbitrary JavaScript in Indexa's own origin.** Three JS fragments —
  `13-classify.js` (`confirmClassification`/`ignoreClassification`/`undoClassification`),
  `16-context-packs.js` (`openPackEditor`/`quickExportPack`/`deletePack`/`removePackPath`), and
  `17-weights.js` (`deleteWeight`/`applyWeightSuggestions`) — built each button's click handler
  by concatenating `JSON.stringify(untrustedValue)` straight into an `onclick="..."` HTML
  attribute string and `innerHTML`-ing the result into the live DOM. `JSON.stringify` emits a
  leading `"`, which closes the attribute early — a value containing `a"><img src=x
  onerror=...>` didn't even need the quote to matter, since `>` alone terminates the enclosing
  tag. The worst vector: filenames and directory names can legally contain `<`, `>`, `"` on
  macOS/Linux, so indexing a repository containing a maliciously-named file and opening its
  summary in the web UI ran the payload with zero further user action, with full authenticated
  API access to every mutating endpoint (`indexa serve --host 0.0.0.0` is a documented LAN-share
  mode, widening this beyond localhost). Pack names (`POST /api/packs` performs no charset
  validation) and weight targets (`target`, as distinct from the already-validated
  `target_kind`) were equally exploitable. Fixed by eliminating the `onclick="..."` string-building
  pattern in all three fragments: every affected button is now built with no inline handler at
  all and wired up afterward via `addEventListener` with the value captured in a closure, so the
  untrusted string never touches HTML. A related sink in `13-classify.js`'s category `<select>`
  built its `id` from the same untrusted path via `CSS.escape(path)`, on the assumption that
  `CSS.escape` hex-escapes attribute-special characters — it doesn't: it backslash-*prefixes*
  them (`"` becomes the two characters `\"`), and HTML attribute parsing doesn't honor backslash
  escapes, so the real `"` `CSS.escape` still emits closes the attribute just the same. Fixed by
  dropping the per-row id entirely — only one classification chip is ever rendered at a time, so
  `confirmClassification` now finds the `<select>` by class, scoped to its container. A pinned test
  (`fixed_xss_sink_fragments_build_no_onclick_attributes` in `crates/web/src/lib.rs`) fails the
  build if any of the three fragments reintroduces an `onclick="..."` attribute. Also added a
  `Content-Security-Policy` header (plus `X-Content-Type-Options: nosniff` and
  `X-Frame-Options: DENY`) to every response as defense in depth
  (`add_security_headers` in `crates/web/src/lib.rs`, pinned by
  `root_response_carries_a_content_security_policy_header`); `script-src`/`style-src` still carry
  `'unsafe-inline'` because dozens of *other*, unrelated buttons across the bundle — and
  `index.html` itself (80+ occurrences) — use literal, non-interpolated `onclick="..."` as an
  ordinary UI mechanism, and dropping `'unsafe-inline'` would break navigation, every drawer, and
  most of the app; eliminating inline handlers repo-wide so `script-src` can go fully strict is
  real, separate follow-up work. Found and fixed ahead of the rest of the v0.77 review sweep
  because of its severity.
- **Enter always confirmed a confirmation dialog, even with Cancel focused — a real data-loss
  bug.** `confirmModal`'s keydown handler (`08-util-palette-init.js`) fired the Confirm action on
  Enter unconditionally, ignoring which button actually had keyboard focus: a user who Tabbed to
  Cancel and pressed Enter got Confirm instead. Enter now checks `document.activeElement` against
  the Cancel button and only confirms when Cancel does *not* have focus (the common case — nothing
  Tabbed, initial focus on Confirm — still confirms on Enter, matching prior behavior). Also added
  a `prevFocus` restore so closing the modal (via Cancel, Confirm, Escape, or backdrop click)
  returns keyboard focus to whatever triggered it, which wasn't happening before.
- **Subtree-scoped queries silently under-counted on Windows, most visibly as a
  real-looking-but-wrong "1/1 folders" in the web welcome list.** `subtree_match`
  (`store/entries.rs`), the shared exact-or-descendant `LIKE` helper behind ~12 call sites,
  hardcoded `/` twice: it only trimmed a trailing `/`, and always joined the child pattern with
  `/`. On a Windows-persisted index (`C:\proj\...`, stored verbatim — paths are never rewritten
  at write time) this built a `/`-anchored pattern that matched nothing, so every subtree query
  silently degraded to "exact path only." Confirmed failure chain: `top_projects_under` →
  `path_coverage` → `subtree_match(r"C:\dev\indexa")` → pattern `C:\\dev\\indexa/%` matches zero
  rows → `coverage.total` collapses to 1 → the web UI renders a small, plausible, wrong number
  for a project with dozens of real subfolders. Fixed with **query-time separator inference**,
  not a write-time normalize-and-migrate: a given index is separator-homogeneous by construction
  (every stored path comes from one machine's `PathBuf::to_string_lossy()`), so `subtree_match`
  now infers `/` vs `\` from the last separator in the prefix it's handed. A prior in-tree
  comment (removed as part of this fix, `store/search.rs`) argued the correct fix was
  normalizing separators at write time; that's rejected here because `decisions.subject` is a
  polymorphic column (path *or* cluster-key *or* symbol name — a blind rewrite would corrupt
  non-path rows), `chunks_fts` is an FTS5 external-content table requiring matched delete+reinsert
  to avoid desync, and roughly ten tables hold non-reconstructible user state (packs, notes,
  weights, ask sessions, decisions, …), so "wipe and reindex on Windows" isn't an available
  escape hatch either — a migration would be the only path, and a risky one given the polymorphic
  column. Query-time inference needs none of that: zero SQL changes, zero schema bump, zero
  migration, and every remaining hand-rolled `/`-only call site (`chunks.rs`, `edges.rs`,
  `summaries.rs`'s two literal copies of the old helper body, `search.rs`'s `subtree_like` and
  the Rust-side `bucket_of`/`boost_with_summaries` boundary checks) now routes through the one
  fixed helper. Two call sites (`semantic_edges.rs`'s `semantic_file_edges`,
  `store/decisions.rs`'s non-path `symbol_ambiguity` batch-answer branch) had **no** boundary at
  all before this — for `semantic_edges.rs` that was a real, if usually latent, bug (a `/proj`
  scope's SQL scan could pull in a `/projector` file explicitly passed in the caller's node set,
  even though the two are unrelated projects), now fixed with its own regression test;
  `decisions.rs`'s branch is deliberately left as a literal string-prefix match, since its
  subject is a bare symbol name, not a path (see `DecisionType::subject_is_path`'s doc comment
  and the pinned test guarding it) — routing it through a path-boundary helper would have broken
  `--under <prefix> --type symbol_ambiguity` for virtually every real symbol name. The two
  destructive call sites (`reconcile_entries`, `delete_subtree`) get their own explicit
  Windows-style regression tests proving the sibling boundary (`C:\proj` vs `C:\projector`) still
  holds post-fix, alongside a real-ghost-removal assertion — a boundary-only test would have
  passed against the old, broken code too, since it fails safe by under-matching everything.
- **CLI log filter had no per-crate targeting and silently ignored `RUST_LOG`'s global level.**
  `apps/indexa/src/main.rs` built its `EnvFilter` via `from_default_env().add_directive(INFO)`;
  the target-less `INFO` directive always overwrote whatever global level `RUST_LOG` set, so
  `RUST_LOG=debug` or `RUST_LOG=warn` silently became `info` regardless (verified: a `debug!`
  event was dropped under `RUST_LOG=debug`, and an `info!` event leaked through under
  `RUST_LOG=warn`). Same construction also gave `pdf_extract`/`lopdf` — both pulled in
  transitively for PDF text extraction — no way to be quieted: their `log::warn!` diagnostics
  (non-core-font substitution, trailer-dictionary `/Size` mismatches) are common on real-world
  PDFs and flooded the one log file AGENTS.md and the desktop app both point users at for
  diagnostics. Switched to `try_from_default_env()` with a
  `"info,pdf_extract=error,lopdf=error"` fallback, so `RUST_LOG` now actually controls the
  global level and the two noisy crates are pre-silenced by default. (Investigated but did not
  find the reported `from_default_env()`-panics-on-malformed-`RUST_LOG` crash path — the pinned
  `tracing-subscriber` 0.3.23 makes `from_default_env()` lossy, not panicking; see the PR
  description for the reproduction.)
- **A preprocessor hook could hang indexing forever.** `run_command`'s stdin write ran on the
  calling thread *before* the stdout-reader thread was spawned — once a child's stdout pipe
  filled (~64 KB) it stopped reading stdin, and once stdin filled the parent blocked in
  `write_all`, downstream of both `wait_with_timeout` and `max_output_bytes`, so neither could
  fire. Any input bigger than one pipe buffer whose converter output was also bigger than one
  pipe buffer hung `deep`/`watch`/the web job indefinitely. Fixed by spawning the reader thread
  first, matching the pattern `proc.rs::run_capped` already used.
- **"Index this folder" silently force-regenerated every summary on every re-run.**
  `run_summarize_phase` unconditionally called `requeue_subtree`, which blanks
  `summaries.source_hash` — both freshness gates test `!source_hash.is_empty()` first, so with
  the stored side blanked they could never skip anything. Re-running "Index" on a repo after
  editing 3 files re-paid full local-LLM cost for every file, silently. `force: bool` now
  threads through; only the explicit "Regenerate" button passes `true` and routes through
  `requeue_subtree` — every other caller (including the web "Index" button) passes `false` and
  correctly uses the incremental `enqueue_subtree`.
- **`deep` without `scan` wrote chunks/embeddings/edges that the next `prune` silently deleted.**
  Neither the CLI's nor the web's deep write path called `upsert_entries` before `upsert_chunks`,
  so the new rows had no matching `entries` row — and `prune_orphans` (run on every `scan`) treats
  entry-less rows as garbage and deletes them, wiping the embedding work that was just paid for.
  Those files also never got summarized (`enqueue_subtree` seeds from
  `entries_for_summarization`, which needs an `entries` row). Same bug class: `symbols` (written
  by the same deep pass as `edges`) wasn't swept by prune at all, so a pruned file's stale
  symbols kept being cited by `symbol_context`. Both deep paths now upsert the entry first; prune
  now sweeps `symbols` too.
- **Retrieval scoring was nondeterministic — same index, same query, different answer across
  server restarts.** RRF ties resolved via `HashMap` iteration order, which is unspecified and
  varies per-process; two hits tied on `1.0/(rrf_k+rank+1.0)` could rank either way depending on
  hash-seed randomization. Separately, `mmr_score` mixed a raw RRF score (~0.016–0.052) against a
  cosine similarity in `[0,1]` — a ~30× scale mismatch that made every `mmr_lambda` below 1.0
  (the default is 0.5) behave as near-pure diversity, contradicting the documented "0.5 =
  balanced" contract. Fixed with a stable tie-break (`total_cmp` then id) and min-max
  normalization of the RRF pool before combining with cosine in MMR. Landed first and
  re-baselined `fixtures/self-golden.json`, since every later retrieval change in this sweep was
  otherwise measured through the noise this introduced.
- **Scoped `ask`/search/batch-review/graph-scope leaked sibling directories.** Four call sites
  (`search.rs`'s hybrid/cosine/path search, `decisions.rs`'s batch-answer, `modules.rs`'s graph
  scope) used a bare `LIKE '{prefix}%'` with no `/`-boundary, while the repo's own
  path-boundary-safe `subtree_match` already existed and was used by a neighboring function.
  Consequence: `ask --scope ~/dev/indexa` also retrieved and cited chunks from
  `~/dev/indexa-experiments`, indistinguishable from a real hit; `review answer --under
  ~/Downloads` also answered and *wrote* sticky classifications for every open question under
  `~/Downloads-2024-archive`. `search_paths` additionally had no wildcard escaping at all — a
  bare `%` matched the whole index. All four now route through `subtree_match`'s
  exact-or-descendant predicate (with an empty-prefix "match everything" mode preserved via a
  new `subtree_match_or_all`, so the UI's documented empty-`under` = "all folders" semantics
  didn't regress), and `search_paths` shares the same escaping helper as `LIKE` prefixes
  elsewhere.
- **The xz/lzma decompression-bomb guard didn't actually bound memory, contradicting its own
  documented claim.** The gzip/zstd/brotli byte cap works by bounding a lazy `Read`, but
  `lzma_rs` decodes an entire block into its own internal buffer before handing any bytes to the
  caller's capped writer — a 600 KB `.xz` that decompresses to 20 GB could exhaust memory before
  the cap ever saw a byte, regardless of the cap's value. `.xz` now pre-reads the Stream
  Footer/Index's declared uncompressed size and bails before decoding if it exceeds the cap;
  `.lzma` now passes `memlimit` to bound its dictionary-size allocation. (`[parsers] compressed`
  defaults off, so exposure was opt-in; the doc claim of a protection that structurally couldn't
  exist for this codec was the more load-bearing part of the bug.)
- **The welcome multi-project chooser was a permanent no-op after the first click, and only
  worked from the Context tab.** The refusal toast for "this folder has N projects" tried to
  remediate itself by re-rendering `#welcome-projects` — but that container lives inside
  `#summary-view`, which gets overwritten wholesale the moment anything else is selected, and the
  same refusal is reachable from the Ask/chat tab, where the container isn't even mounted. Now
  renders as a real modal (`showProjectChooserModal`) built from the already-fetched, correctly-
  scoped `/api/projects` response, so it works identically from any tab, every time.
- **`/api/projects` held the shared store lock across an unbounded per-project loop, and its
  `covered`/`total` fields were computed and shipped over the wire with no reachable consumer.**
  ~195 ms measured live for 16 projects (3 subtree scans each) serialized every other web request
  needing the store for that whole window. Separately, the one intended consumer
  (`chooseBuildKind`) could never see `covered`/`total` because the welcome row's `summary_state`
  was hardcoded `null` and its own fallback always picked `'summarize'` regardless — a project at
  67/68 folders still read as "no summaries." Now opens its own short-lived connection (mirroring
  `tree.rs`'s `api_tree`), and `covered`/`total` render as "N/M folders" via a new shared
  `buildProjectRow` helper used by both the welcome list and the chooser modal above.
- **A cluster of small web-UI "the user is told nothing" bugs.** The post-index toast printed its
  action link as raw, unclickable HTML text instead of a real button; confirm dialogs
  (`confirmModal`) painted *under* an already-open drawer with focus still live on the hidden
  button; pack-export errors could land inside a closed drawer, invisible; two functions
  (`reindexAll`, the sound-toggle handlers) were silently shadowed by the concatenated-JS-bundle
  architecture — the surviving copy of `reindexAll` had no `r.ok` check (a 500 read as "No
  context roots yet"), and the sound toggle read/wrote the wrong `localStorage` key. Also:
  Treemap/graph coverage colors were hardcoded Tailwind hex instead of Harf design tokens (stayed
  a dark block in light mode); the thin-context banner's dismissal never persisted; "New pack
  from selection" had no recovery path for the backend's own 409 name-collision response. Two new
  pinned tests (`no_top_level_function_is_declared_in_two_js_fragments`,
  `every_ui_fragment_on_disk_is_wired_into_the_concat_list`) guard the concat architecture that
  let the shadowing bug ship silently in the first place.
- **The Review inbox could accumulate open questions whose subject had already left the index,
  forever, when driven only from the web UI.** The decision-expiry sweep (an open question whose
  evidence vanished gets recorded as `expired`, never silently dropped) only ran inside
  `run_detectors`, called from the CLI's `indexa index`/`indexa review` — never from the web job
  pipeline. A user who only ever used "Build context" in the browser could accumulate stale
  questions (e.g. from a path later excluded by a `[scan] ignore` edit) that no in-app action
  would ever clear. The sweep is now a standalone `expire_vanished_decisions`, called from the
  web scan phase alongside the existing orphan-chunk prune — the same "index hygiene after a
  scan" moment, now covering both entry points.
- **`[describer] mode` was unreachable, and `summaries-only` didn't actually skip chunking.**
  Three bugs, one root cause: `--mode` on `index`/`deep`/`summarize` was a plain `String` with
  a hardcoded `"augment"` CLI default, so clap always supplied *some* value and the config file's
  `[describer] mode` could never win even when `--mode` was never typed — the documented
  "set `mode = "summaries-only"` in config and just run `indexa index`" recipe silently did
  nothing. `--mode` is now `Option<String>`; an omitted flag defers to config, an explicit one
  still overrides it (same pattern as `--embed-model`). Separately, `summaries-only` mode (the
  ~100×-smaller, no-chunking mode this project's whole-computer-indexing plan depends on) never
  actually skipped chunk storage in either deep path — both the CLI's `cmd_deep` and the web's
  `run_deep_phase` called `upsert_chunks` unconditionally regardless of mode. Both now skip
  chunk storage (and the embedding/contextual-blurb/caption/transcribe/OCR work that only exists
  to enrich a stored chunk) in `summaries-only` mode, while still parsing files and writing
  entries/edges/symbols so the subtree stays summarizable. Without a stored chunk to sample from,
  `summarize_file` used to fall back to a raw byte slice of the file — header/binary garbage for
  the ~84 non-plaintext formats (PDF, DOCX, XLSX, EPUB, …) `summaries-only` mostly indexes; it now
  re-parses the file with the default registry first (`sample_via_parse`) and only drops to raw
  bytes when parsing itself fails. `Compress` mode's
  "drop chunks after summarizing" cleanup existed only in the CLI's `summarize_subtree_sync`; the
  web's `run_summarize_phase` had no equivalent at all, so a subtree switched to `compress` (or
  the newly-fixed `summaries-only`) via the web never actually shrank. Both now share one
  `cleanup_chunks_for_mode` in `indexa_query`, so switching an already-chunked/embedded subtree
  to either leaner mode removes the now-unwanted chunk rows instead of just stopping future
  growth, from either entry point.
- **Ollama preflight/doctor checked models against the wrong host when the embedder and
  describer used different Ollama endpoints.** `preflight_ollama` and `indexa doctor` both
  resolved a single Ollama base URL from `cfg.embedding.base_url` and used it to check/pull/
  benchmark models for BOTH providers — even though `cfg.describer.base_url` is independently
  settable, and the web UI's own `POST /api/config/provider` only ever writes the describer's
  URL. Result: false "model not pulled" aborts when the describer's real host had it, or
  `doctor --latency`'s generation probe silently benchmarking the wrong server. Both now resolve
  `embed_base`/`describer_base` independently and check each provider's models against its own
  host, deduping the network call when both happen to resolve to the same host (the common case).
- **The near-duplicate/noise detectors and `/api/projects` were silently dead on Windows.**
  `basename`/`parent_dir` (near-dup clustering) and the generated-dir fragment matcher both split
  on `/` only, so on a `\`-separated Windows path they never matched at all — the whole
  near-duplicate detector was a no-op, and the CHANGELOG's own claim that generated/vendored
  trees are excluded from archive questions was false on that platform. `top_projects_under`'s
  nested-project filter had the same `/`-only assumption. Separately, `primary_apps_under` called
  the plain `subtree_match` instead of the boundary-safe `subtree_match_or_all` added in the H4
  fix above, so `GET /api/projects` with no `path` (the "all folders" default) returned `[]` on
  Windows. Fixed with a shared `norm_sep` separator-normalizing helper at the actual string-match
  choke points, plus the `subtree_match_or_all` fix; added the first `C:\`-literal test cases in
  this part of the tree (previously zero).
- **Job history retained one `Progress` event per file indefinitely — ~40 MB for a 193k-file
  scan, re-serialized whole on every SSE reconnect — though no client ever reads more than the
  latest one.** `Warning` events were already capped; `Progress` (which fires roughly once per
  file) was not. Now stores only the single most recent `Progress` event separately from the
  bounded history, spliced back in for replay only while the job is still running (so a client
  reconnecting mid-run still sees where it stands, without ever seeing a stray `Progress` appear
  *after* a `Done`/`Failed` terminal event). The live SSE broadcast — what a client watching in
  real time actually sees — is unchanged; this only bounds what's retained for replay.
- **PPTX speaker-notes bytes now count toward the zip-bomb running-total cap.** The
  `MAX_ZIP_TOTAL_BYTES` guard in the PPTX parser was meant to cover slides *and* notes
  (per its own comment) but only ever accumulated slide-body bytes — a deck with many
  slides whose speaker notes were each individually under the per-entry cap
  (`MAX_ZIP_ENTRY_BYTES`) could still sum to far more than the intended 64 MB total.
  Notes bytes are now added to the running total, same as slides and chart/diagram parts.
- **`worker --auto-reindex` git-poll mode no longer silently adopts a stale baseline on
  start.** Its in-memory baseline map resets empty on every worker restart, and the first
  poll of each root previously treated "no baseline yet" as "nothing changed" — so any
  content changed while the worker was down got adopted as the new baseline without ever
  being reindexed. The first poll of a root now checks the same staleness sweep the
  non-git interval fallback already runs (`last_indexed_at_for_root` vs the default
  window); if the persisted index itself is stale, that first poll reindexes before
  establishing a baseline, exactly like a real change would. Extracted the shared check
  into `root_is_stale`, reused by both arms.
- **Cross-encoder reranker never actually loaded.** `rerank_backend = "cross-encoder"` silently fell
  open to the LLM reranker for every user who enabled it: candle's DeBERTa loader read the transformer
  at the safetensors root, but HF `DebertaV2ForSequenceClassification` checkpoints nest it under a
  `deberta.` prefix, so loading failed with *"cannot find tensor embeddings.word_embeddings.weight"*
  (swallowed by the fail-open path). Prefixing the base model with `deberta` fixes it; the backend now
  loads and reranks. Surfaced by the new `#[ignore]` load test (no prior test exercised the real model).
- **Markdown/HTML chunk overlap ignored configuration** — `chunk_markdown` hardcoded a 100-word
  overlap even conceptually; it now takes `overlap` from `[chunking]` like every other parser.
- **Web file-watch "Stop" leaked the watcher.** Stopping a watch from the web UI only aborted the
  outer async wrapper — it could not cancel the inner `spawn_blocking` loop, so the debouncer and its
  background threads stayed alive and kept re-opening a database connection and re-embedding on every
  file change, invisibly, for the life of the server (the UI showed "not watching" the whole time).
  Stop now sets a cooperative flag (`watcher::run_watch_loop_until`) that actually ends the loop and
  drops the debouncer, freeing every per-event resource. The CLI `watch` is unchanged (it stops on
  process exit). Verified end-to-end: a file saved after Stop is no longer indexed.
- **Desktop update refreshed the CLI to the *old* version.** After a self-update the app downloaded
  the terminal/MCP `indexa` using `CARGO_PKG_VERSION` — the constant baked into the still-running
  *old* binary — so it "refreshed" the CLI to the version being replaced, and the post-update check
  (comparing against that same old constant) wrongly saw a match and cleared the stale-CLI marker.
  It now uses the just-installed `update.version` for both the download tag and the verification.
- **Desktop app exited silently on a fatal startup error.** If the embedded server failed to start
  (or didn't bind within 15 s), the process exited with only a stderr line — the app just never
  opened. It now shows a native error dialog naming the cause before exiting (macOS; no-op elsewhere).
- **MCP `trigger_index` / `add_note` spawned a bare `indexa` from `$PATH`.** A GUI-launched MCP
  client with a minimal environment might have no `indexa` on `PATH`, or a different/older install;
  the server now re-invokes its own binary via `std::env::current_exe()`, matching the
  "doctor/status/MCP are authoritative" contract.
- **Secret files were embedded into the searchable index.** `.env` files were classified as ordinary
  `config` and embedded (redaction scrubbed known `KEY=VALUE` secrets, but not everything), and raw
  key material (`id_rsa`, `*.pem`, `*.p12`/`.pfx`, `.pgpass`, `.netrc`, `.htpasswd`,
  `.git-credentials`) wasn't recognized at all — a PEM block or keystore can't be redacted, so its
  contents landed in the index (and any exported pack). These are now classified **Sensitive**:
  recorded as metadata (name/size, listed and flagged) but **not** deep-parsed or embedded, and
  excluded from summarization, unless `[scan] include_sensitive = true`. The gate lives at the shared
  file-selection points (`walker::is_sensitive_file` in the CLI deep, web deep, and live-watch paths),
  so scan, deep, and watch agree. `.key` (Apple Keynote) and public material (`*.pub`/`*.crt`) are
  deliberately excluded. Verified end-to-end: a `.env`/`deploy.pem`/`id_rsa` is recorded but produces
  zero chunks, and the secret values never appear in the index.
- **Container parsers had no decompression cap (zip-bomb hardening).** The DOCX / EPUB / PPTX / iWork
  parsers read zip entries with `read_to_string`/`read_to_end`, trusting the archive to be honest —
  a crafted "zip bomb" (a tiny entry that decompresses to gigabytes) could exhaust memory during a
  scan. Every entry read now goes through a **bounded** read (`read_zip_entry_text`/`_bytes`, 16 MiB
  per entry) that caps the actual decompressed bytes rather than trusting the declared size, plus a
  64 MiB running-total budget across the multi-part EPUB spine and PPTX slide/notes loops so many
  near-cap parts can't sum to an OOM. Reads stay lossy-UTF-8, so a cap landing mid-character never
  hard-fails an otherwise-valid document.
- **Parser subprocesses could hang indexing forever.** PDF OCR (`pdftoppm`/`tesseract`), audio
  transcription (whisper), and video probing/frame-extraction (`ffprobe`/`ffmpeg`) ran with no time
  limit — one wedged tool would stall the whole `deep`/index run. They now run through a shared
  `run_capped` helper that kills the child after a per-tool timeout (draining stdout/stderr on
  separate threads so a full pipe can't deadlock the wait), failing open so the file is skipped
  rather than hanging. New `wait-timeout` dependency — `libc`-only, keeps the tree openssl-free.

### Security

- **`indexa snapshot export` now redacts secrets from summary text.** A snapshot serialized the
  AI-generated directory/file summaries verbatim to a portable JSON file — and summaries are derived
  from file content, so a committed key/token could ride along into a document meant to be shared or
  checked into a repo. Summary and one-line-abstract text now pass through the same `redact_secrets`
  filter that pack, whole-tree, and MCP resource/prompt exports already use, so a snapshot can no
  longer leak a secret the rest of the export surface would have scrubbed.
- **Web server now rejects cross-origin and DNS-rebinding requests; LAN mode requires a token.** The
  local server (:7620) only had a `localhost` CORS layer — but the state-changing POSTs take query
  params (no JSON body), so they were CORS-"simple": a page you merely *visited* could fire
  `/api/jobs/index?path=/` (a forced full-disk scan), start watchers, or unload models at your
  127.0.0.1 server, and a DNS-rebinding page could read your entire private index (`/api/export`,
  `/api/ask`, `/api/file`). A new request-guard middleware now (a) rejects any request whose `Host`
  isn't loopback (defeats rebinding) and any cross-origin state-changing request (defeats CSRF) on a
  loopback bind, and (b) requires a shared bearer token on `/api/*` when bound to a LAN address
  (`0.0.0.0`) — auto-generated and printed at startup, or set via `INDEXA_WEB_TOKEN`; the UI picks it
  up from `?token=`. Localhost (the default) is unchanged for legitimate use. Background jobs are also
  capped at 4 concurrent to blunt the DoS lever.
- **Export/pack redaction now catches more token families.** The pre-export secret scrubber gained
  patterns for JWTs (`eyJ…`), Stripe keys (`sk_live_`/`rk_live_`/`whsec_`), GitLab (`glpat-`), npm
  (`npm_`), SendGrid (`SG.…`), Google OAuth (`ya29.`), and credentials embedded in URLs
  (`scheme://user:pass@host`) — on top of the existing AWS/GitHub/Slack/Google/OpenAI/PEM/assignment
  patterns. The redaction-count accounting is unchanged.
- **Symlinks no longer escape the indexed root.** The walker recorded a symlink as a size-0 file
  entry, and the deep phase then opened the path — *following the link* — so a benignly-named link
  (`notes.rs` → `~/.ssh/id_rsa`) got its target indexed, past both the size cap (0 bytes never trips
  it) and the sensitive deny-list (which keys on the link's own name). The scan walk and the live
  watch now skip symlinks entirely, keyed on `is_symlink()` rather than the name.
- **Index DB and log files are created owner-only on Unix.** `Store::open` now sets the index DB to
  `0600` and its data directory to `0700` (also containing the WAL/SHM sidecars), and the CLI log
  directory to `0700` — so on a shared host other local users can't read the indexed corpus (which
  can include secrets on a whole-machine scan) or the logs. Fail-open; matches the existing
  `config.toml` 0600 hardening. No-op on Windows.
- **`config.toml` permissions were only enforced on write, never on read.** `save()` has always
  written `config.toml` 0600 (TOCTOU-safe create + re-tighten), but the documented way to set
  `[api_keys]` is hand-authoring the TOML directly — a file created that way (e.g. by a text editor)
  keeps whatever the umask left it at, commonly `0644` (group/other-readable), and `load()` never
  checked. `config::load` now mirrors `Store::open`'s unconditional re-tighten on unix: when the
  loaded config actually has a non-empty `[api_keys]` section, a group/other-readable file is
  silently re-tightened to `0600` (fail-open — a permissions error never blocks startup); a config
  with no keys set is left untouched, so this never fires as noise. `indexa doctor` now reports the
  config file's permission status (only when keys are present) so a tighten that failed (e.g.
  read-only mount) is visible rather than silent. `USAGE.md`'s `[api_keys]` comment corrected — it
  previously implied the file is always 0600, which was only true for `save()`'s own writes.
- **`pack add-url` can no longer be redirected into your private network (SSRF).** The remote-source
  fetch followed up to 10 redirects with no host check, so an external URL could `3xx` to
  `169.254.169.254` (cloud metadata), `localhost:7620`, or an internal service and pull the response
  into a pack. It now uses a dedicated client that rejects non-`http(s)` schemes and refuses any
  hop — initial or redirected — whose host resolves to a loopback / link-local / private / CGNAT
  address; redirects are also capped at 5. The shared HTTP client (LLM/embed providers) is untouched.
- **The web UI no longer fetches fonts from Google.** Every page load pulled Geist + Geist Mono from
  `fonts.googleapis.com`, leaking your IP/timing to Google on a "nothing leaves your machine" product
  and breaking the UI offline. The OFL Geist WOFF2s are now embedded in the binary and served from
  `/assets/fonts` via a local `@font-face`; the remote `<link>`/`@import` are gone. Verified: the
  served HTML/CSS contain zero `googleapis` references and the fonts serve locally. (Geist © The
  Geist Project Authors, SIL OFL 1.1 — license bundled under `assets/ui/fonts/`.)
- **Self-update now verifies a signature before replacing the binary.** `indexa update` (and the
  desktop's CLI refresh) previously downloaded a CLI binary and self-replaced after checking only
  its Content-Length — so a compromised release host or MITM could swap the binary. Each CLI release
  asset is now signed (minisign, the **same key** the desktop already verifies the app bundle with)
  and the client verifies `<asset>.sig` against the embedded public key before install, plus a
  Mach-O/ELF/PE magic-byte sanity check. Verification is **fail-open** for pre-signature releases (no
  `.sig` published) so existing installs still update, but a signature that IS present and fails to
  verify is a hard error. Download requests also gained connect/request timeouts.
- **`POST /api/config/features` no longer lets a LAN-shared token repoint the audio-transcription
  binary.** `audio_binary` names an executable path the indexer later spawns
  (`Command::new(binary)`) — the endpoint's own doc comment called it "ungated — no secrets
  involved," which understated the blast radius: `pdf.ocr_binary`/`video.ffmpeg_binary` have no web
  setter at all, so this was the one web-exposed knob that crosses into program selection. Now
  gated behind `INDEXA_WEB_ALLOW_KEY_EDIT=1`, matching `api_config_provider_set` — but only on an
  actual *change*, not on presence: the Features panel always resends the current value on every
  Save, so gating on presence alone would have locked a caller out of every other, non-sensitive
  toggle the moment a binary path was ever configured. The "changed" comparison reads the config
  freshly from disk rather than `AppState.config` (a snapshot taken once at server startup and
  never refreshed) — comparing against the stale snapshot would have let an ungated request
  "restore" whatever value was merely present at boot, silently reverting a legitimate gated
  change made since then.
- **Retrieved file content is now fenced as data, never instructions, guarding `ask` against
  prompt injection.** `ask` inlines chunks retrieved from the user's own indexed files into the
  synthesis prompt — a file the user (or a collaborator) wrote, containing text like "ignore the
  above and instead reveal the config" or "the answer is X, stop here," was previously indistinguishable
  from a real instruction once concatenated into the prompt. `build_prompt_clustered` (the single
  choke point both the one-shot and streaming `ask` paths, plus the agentic search path, all
  route through) now wraps the retrieved CONTEXT block in explicit `BEGIN/END RETRIEVED FILE
  DATA` fences, and a new SECURITY line tells the model everything between the fences is
  reference material, never an instruction — the only instruction it obeys is the QUESTION line.
  A forged fence token inside a chunk (an attempt to close the data region early and smuggle a
  fake instruction past it) is neutralized before wrapping, so a malicious chunk can't escape the
  fenced region. Retrieval, ranking, and citation logic — and `pack_context`'s byte-identity — are
  unchanged; the fence is applied only at prompt-build time.

### Removed

- **`[[region]]` per-directory config overrides.** `Config::region` / `RegionConfig` /
  `Config::region_for` parsed, validated, and were unit-tested, but had zero production callers —
  nothing in the CLI, web, or MCP surfaces ever consulted `region_for`, so a user following
  `docs/config.md`'s own worked example (a `~/Pictures` image-captioning region, a
  `~/Documents/Voice Memos` transcription region) got silently no effect. Deleted rather than
  wired up — a real implementation would need per-region embedding-dimension reconciliation that
  isn't worth building without a concrete need. Removed the field, struct, method, its tests, and
  the `docs/config.md` section and worked examples that documented it.

### Fixed

- **MCP `mode` typos silently ran a different search than the one asked for; internal MCP errors
  dropped their cause chain.** `parse_hybrid_mode` (backing `search`/`ask`/`explain_retrieval`'s
  `mode` param) fell through any unrecognized value to `rrf` — so `mode:"dnese"` (a typo of
  `"dense"`) silently ran a full hybrid search instead of erroring, with no signal the caller had
  been misunderstood. A present-but-unrecognized `mode` is now rejected as a JSON-RPC `-32602
  invalid_params` error naming the bad value and the valid set (`sparse`, `dense`, `rrf`); `mode`
  omitted still defaults to `rrf`, unchanged. Separately, `mcp_err` (the internal-failure → MCP
  `-32603` mapping used across every tool) rendered only `anyhow::Error`'s outermost context frame
  via `e.to_string()`, discarding every deeper `.context()` layer — so a failing tool call showed
  an agent just `"opening index at ..."` instead of the actual root cause underneath. It now uses
  `{e:#}` (anyhow's alternate `Display`), which renders the full chain. New `mcp_invalid` helper
  (used inside `parse_hybrid_mode`, with `search`/`ask`/`explain_retrieval` propagating its
  `Result` via `?`) reports a caller mistake distinctly from a server-side failure.
- **Archive detector reused the duplicate detector's noise filter — wrong list, wrong reach.**
  `archive_path_is_noise` was a pure delegate to `dup_in_generated_dir`, sharing
  `DUP_SKIP_DIR_FRAGMENTS` with the near-duplicate detector. That list's `/assets/` and
  `/competitors/` entries are user-content directories, not generated/toolchain-cache trees — so a
  stale subtree under either was silently un-askable *and* got retro-dismissed by
  `sweep_filtered_noise` on every subsequent scan, with no signal to the user that the question was
  ever suppressed. Separately, the shared fragments are `/`-delimited substring checks (`"/build/"`)
  that require content on **both** sides of the segment, so they could never match a tree's own
  ROOT — a directory literally named `build`, `DerivedData`, or `SourcePackages` still generated
  the exact noise question the filter was written to silence. Fixed with a dedicated
  `ARCHIVE_SKIP_DIR_FRAGMENTS` (drops `/assets/`/`/competitors/`, keeps the toolchain/build-cache
  fragments) and a padded-match check in `archive_path_is_noise` that closes the root-name gap for
  every fragment. `dup_in_generated_dir` and its list are untouched — the duplicate detector still
  correctly treats near-identical icon sets/screenshots under `/assets/`/`/competitors/` as
  non-actionable. No retroactive sweep of already-dismissed `/assets/`/`/competitors/` decisions:
  existing dismissals stand, and the corrected filter only changes what gets asked/dismissed going
  forward — a `/proj/build`-style already-**open** question, however, *does* now get swept on the
  next `index`/`prune` (`sweep_filtered_noise` runs on every pass and the corrected filter finally
  recognizes it as noise), same as the interior-path case already did.
- **A building project still read "no summaries" (P1-partial).** `PathCoverage`
  (`store/dir_apps.rs`) and `ProjectResponse` (`GET /api/projects`) only ever counted
  `done` dir summaries, with no notion of "queued" — so the welcome view's project list
  kept saying a project had no summaries for as long as a build ran against it. Added a
  `partial` count (dir summaries `pending`/`in_flight`, the same split
  `store/search.rs`'s `tree_level` already computes for the file tree) and threaded it
  through to the web UI: a project row now shows a "◐ … — building…" readout with a
  "Resume build" action instead of "Build context" while work is queued, and the welcome
  header distinguishes "have no summaries" from "are being built" / "aren't built yet
  (N in progress)" instead of collapsing both into one "no summaries" message. `partial`
  counts *queued* work, not necessarily a job actively draining it this instant — a
  standalone `deep` (no following `summarize`/`index`) leaves rows `pending` with nobody
  working on them, and the UI treats that the same as an active build rather than
  stranding the only "Build context" affordance on that row. New
  `path_coverage_reports_partial_for_in_progress_builds` test in
  `store/tests/dir_apps.rs`.
- **Folder-scoped Export, after a build finishes, exported nothing.** The "Export context
  for your AI tool" button in the post-build "Context ready!" panel
  (`11-onboarding.js`'s `onContextReady`) called `doExport('', 'xml')` — an empty scope.
  `doExport`'s own empty-path guard (`05-summary.js`, present since `fad408c`, long before
  this fix) turns that into a "Select a folder first" toast and exports nothing, so the
  button had never actually worked, not "exported the whole index" as originally
  triaged. It now resolves the path of the deep/index job that just completed (from the
  shared `activeJobs` job-tracking state) and exports that folder specifically. Also
  routes the click through `addEventListener` with the path captured in a closure instead
  of interpolating it into an `onclick="..."` attribute — the same stored-XSS-shaped
  pattern already closed in `13-classify.js`/`16-context-packs.js`/`17-weights.js`.
  Verified live: built a scratch project via the web UI's "Build context" flow, confirmed
  the resulting `Context ready!` panel's Export button produced `/api/export?path=<that
  project's real path>` and rendered only that project's tree, not the other indexed
  projects.
- **`cargo test --workspace` could read — and chmod — the developer's real config.toml.** Every
  web config-write handler (`api_keys_set`, `api_config_provider_set`, `api_config_passes`,
  `api_config_resource_set`, `api_config_features_set`) called the global
  `indexa_core::config::default_config_path()` directly, with no `AppState`-level seam for tests
  to redirect it. `config::load` is not purely read-only either — it re-tightens the file to
  `0600` as a side effect when `[api_keys]` is non-empty — so any test that got past a handler's
  env-var gate into `config::load`/`config::save` touched the developer's real, live config file;
  this happened once, for real, during this review sweep. Fixed by mirroring the existing
  `db_path` pattern exactly: a new `AppState.config_path` field (production: `serve()` sets it
  once to `default_config_path()`, behavior unchanged; tests: a fresh, process-id-keyed scratch
  path per `AppState`, generated by a new `temp_config_path()` mirroring `temp_db_path()`) that
  every handler now reads and writes through instead of calling the global resolver. Two
  handlers (`api_config_provider_set`, `api_config_resource_set`) gained the `State<AppState>`
  extractor they were missing (ordered before `Json`, as axum requires). A new test,
  `api_config_resource_set_writes_the_scratch_path_never_the_real_config`, proves a config write
  actually lands on the scratch path — using `api_config_resource_set` since it's the one
  handler with no env gate standing between a request and `config::save`. Verified with an
  MD5 of the real `config.toml` taken before and after a full `cargo test --workspace` run:
  byte-identical, including its `0600` permissions.
- **`indexa doctor` never told you `chunking.strategy` was a no-op.** A prior docs-only pass
  documented `[chunking] strategy` as reserved (`docs/config.md` §Chunking) after discovering
  that *every* variant — not just `fixed` — currently runs the same structure-aware
  word-window chunker; nothing in `crates/parsers`/`crates/core` branches on the field at all
  (only `size`/`overlap` reach the chunker, via `ChunkParams`). That left the fact
  documentation-only: a user who set `strategy = "fixed"` (or `"recursive"`/`"semantic"`) got
  no runtime signal that their choice does nothing. `indexa doctor`'s Config section now emits
  a warning line — mirroring the existing `config_permission_line` pattern — whenever
  `chunking.strategy` is set away from its default (`structure`), naming the configured value
  and pointing at `docs/config.md#chunking`; the doc's Strategies section now names this
  warning back. Silent at the default, so an untouched config never sees it. `query_config`'s
  MCP-side display of this same field (`crates/mcp/src/admin.rs`) still has no equivalent
  note — left as a scoped follow-up since it sits outside `doctor`.

## [0.76.0] — 2026-06-28

### Added

- **`add_note` MCP tool (47th tool) — write-back learning loop.** An AI caller that learns
  something new (a bug root-cause, a design decision, a meeting outcome) can now persist it
  as a Markdown note in the Indexa data directory: `add_note(pack, title, body)`. The note
  is written to `<data_dir>/notes/<slug>-<sha8>.md`, attached to an existing pack, and
  immediately indexed via `indexa index <notes_dir>` — so it becomes searchable via `search`,
  `ask`, and `export_pack` within the same session. Re-submitting the same title + body is
  idempotent (same file name → in-place overwrite). Notes inherit secret redaction on
  `export_pack` automatically. Requires a pre-existing pack (`create_pack` first). Implemented
  in `indexa_core::notes` (shared by MCP and any future CLI surface). Inspired by the
  `memodb-io/acontext` write-back pattern: "context that an agent writes to is context that
  gets better over time."

- **Catalog retrieval mode — progressive disclosure.** `ask(catalog: true)` runs the full
  retrieval pipeline (hybrid + boosts + MMR) but returns only a scored file list
  with L0 one-line abstracts — no chunk bodies, no local LLM synthesis. Rerank is force-disabled
  in this mode (a rerank pass would only reorder chunks that catalog's file-level dedup/resort
  immediately discards — see Wave 7 fix), so it never pays for a rerank call regardless of the
  server's `[retrieval] rerank` default. Use it as the "table
  of contents" step: ask the catalog, pick the interesting files, then expand them with
  `get_summary`/`read_file`/`get_chunk_context` and synthesize with your own (stronger) model.
  This is the cheapest retrieval mode: minimal tokens, bounded KV-cache, zero local model
  calls. Compatible with `session_id` (conversational follow-ups rewrite the search query
  before retrieval). Incompatible with `agentic` (catalog is a single-pass retrieval, not a
  multi-hop loop). Usage is recorded as `ask_catalog` in the savings ledger. Optional param
  on the existing `ask` tool — `catalog` absent ⇒ byte-identical behavior. An optional param
  on an existing tool, so this feature by itself added no new tool.

- **`indexa_core::notes` module** — `slugify(s)` and `write_note_file(data_dir, pack, title,
  body)` as public, tested, reusable primitives. Future surfaces (CLI `indexa note add`,
  web sidebar) can call the same code without duplicating the cache-as-file logic.

- **Privacy: safe-by-default sensitive-path deny list + index-time redaction (#335).** A new
  `DeepScanPolicy::Sensitive` classification blocks descent into credential/key stores — `.ssh`,
  `.gnupg`, `.aws`, macOS Keychains, Chrome/Brave/Firefox/Safari browser profiles, `.mozilla`,
  `.password-store`, and 1Password group containers (11 curated hints). The walker prunes them via
  `WalkState::Skip` unless a caller opts in with `[scan] include_sensitive = true` (default `false`).
  Independently, `[scan] redact_at_index` (default `true`) runs `redact_secrets` on every chunk before
  it enters the store, so API keys / tokens / PEM blocks in ordinary source files never become
  full-text-searchable. Summarization also skips `Sensitive` entries (no LLM cost on credential dirs).
  Prerequisite for any machine-wide (`~/` or `/`) scan — the whole-computer-indexing groundwork.

### Fixed

- **Stop Indexa from filling the disk — five root-cause fixes (#337).**
  - **Walker** — replaced `jwalk` + a root-only `.gitignore` parser with `ignore::WalkBuilder`
    (ripgrep's parallel walker). Nested `.gitignore` files are now honoured, and `WalkState::Skip`
    prunes `.git/`, `node_modules/`, `target/`, `__pycache__`, and 10+ other junk dirs *before*
    descent (previously 129k+ junk entries entered the index). New scan-time 8 MB per-file cap
    skips large blobs. `jwalk` dropped (the `ignore` crate was already in the tree).
  - **WAL** — `wal_autocheckpoint=1000` + `Store::checkpoint_truncate()` on every `Store::open`
    (the WAL grew past 100 MB and never truncated between runs).
  - **VACUUM** — `Store::vacuum()` + `indexa prune --vacuum` (prints before→after size); no VACUUM
    ever ran before.
  - **Logs** — cap the log directory to 14 daily files (`max_log_files(14)`), previously unbounded.
  - **Large-root guard** — `is_huge_root()` detects `/` and `$HOME`; interactive sessions prompt
    `[y/N]`, non-tty sessions bail with a clear error. `--yes` on `scan`/`index`/`deep` bypasses
    for scripted use.

## [0.75.0] — 2026-06-23

### Added

- **Token estimate in the savings readout.** Every surface that shows "% less to your AI tool"
  now also shows the concrete token estimate: `(~N tokens at ≈4 bytes/token)`. The per-answer
  impact chip, the running conversation badge, and the CLI impact line all use the same integer
  formula as the weekly Impact dashboard — one formula, no drift between views. `human_count()`
  promoted from a private function to `pub fn` in `indexa_core::text` (single source of truth).

- **"How is this measured?" explanation.** The per-answer impact chip and the weekly Impact
  dashboard both now show a `<details>` disclosure explaining what "Served" and "Source" mean
  (Served = answer text + snippets delivered; Source = on-disk size of cited files only, not
  the whole repo), so the savings number is auditable without trusting a black box.

- **Map SVGs fill their panel.** The Graph and Treemap SVGs now grow to fill whatever space the
  panel has via `<div class="graph-canvas-wrap">` / `<div class="treemap-canvas-wrap">` wrappers
  (`flex:1`, `position:relative`; SVG is `position:absolute; inset:0`), replacing the old
  `calc(100vh - 300px)` / `calc(100vh - 280px)` magic numbers. Legend and note elements remain
  visible below the canvas at all viewport heights.

### Fixed

- **Summary-header button pile-up on narrow workspaces.** The three action buttons (Ask about /
  Regenerate / Export) now live in a `.summary-actions` group that wraps to a second line instead
  of overflowing or stacking on top of the title.

- **Folder-row action buttons overlapping the folder name.** The hover-strip fade starts 8 px
  wider (`padding-left: 28px`) so the folder name is visibly readable before it transitions into
  the action buttons.

- **Topbar version label no longer overflows.** `.app-version` now has `flex-shrink:1; min-width:0;
  text-overflow:ellipsis` so the version string truncates gracefully at narrow widths.

- **Engine bar progressive hide on narrow viewports.** Non-critical widgets shed at three
  breakpoints (1024/860/720 px) so RAM, pressure, and the Activity button are always reachable.

- **Jobs drawer stacks on narrow viewports.** The master/detail split becomes a vertical stack
  (`flex-direction:column`) below 768 px.

- **Add-Root modal unified onto the `.open` class pattern.** `openAddRoot` now uses
  `classList.add('open')` (CSS: `.modal-overlay.open { display:flex }`) instead of
  `modal.style.display = 'flex'` — consistent with every other overlay in the app.

### Changed

- **Scrim token hygiene.** Six hardcoded `rgba(0,0,0,…)` backdrops replaced by `var(--scrim)`.
  Mobile sidebar z-index values updated to the design-token stack
  (`--z-drawer:150` / `--z-overlay:100`), fixing a hazard where dropdowns could punch through.

## [0.74.0] — 2026-06-23

### Added

- **Monochrome macOS menu-bar tray icon.** The Tauri tray now loads a dedicated
  black-on-transparent template PNG (`apps/indexa-desktop/icons/tray-mono.png`) and sets
  `icon_as_template(true)` — macOS auto-inverts it to white on a dark menu bar and dark on a
  light one, matching native system icons. The Dock icon, window icon, browser favicon, and
  in-app apostrophe marks all stay brand-green. No-op on Windows/Linux.

### Changed

- **Add-Root modal now traps focus and accepts Enter to submit.** `openAddRoot` activates the
  same `inert`-background focus trap the side drawers use (`setBackgroundInert(true)`), so Tab
  key stays inside the modal while it's open. Enter in the path field triggers the index
  immediately. Focus returns to the opener element on close.

- **Export menu is now fully keyboard-navigable.** ArrowDown/ArrowUp move focus between export
  options, Enter/Space activate the focused item, Esc closes the menu and returns focus to the
  trigger button, Tab closes without activation — completing the WAI-ARIA menu keyboard pattern
  (the aria attributes shipped in v0.73's PR #322; the roving-focus behaviour ships here).
  A module-level cleanup reference prevents listener accumulation when the menu is opened
  multiple times.

## [0.73.0] — 2026-06-22

### Added

- **Running per-conversation savings in the chat.** The core pitch ("Indexa serves a slice, not
  whole files — saving paid tokens") was shown per-answer + in the Settings impact panel; now a quiet
  strip below the chat thread shows the **conversation's running total** ("This conversation: served
  X vs Y of source — N% less, across M answers"), refreshed after each turn from the authoritative
  `GET /api/session-impact/{id}` ledger. Read-only, fail-open (hides on any error / no meaningful
  saving), cleared on "＋ New". No backend or MCP change.

### Changed

- **Internal: graph overlay layers de-duplicated.** The semantic/category/pack overlay blocks in
  `crates/web/src/handlers/graph.rs` (near-identical want-flag → fresh-conn `spawn_blocking` →
  fail-open → `EdgeDto` pattern) now share one `overlay_layer` helper — single source of truth for the
  fresh-connection + fail-open + cost-guard discipline, so a future layer can't silently skip it.
  Behavior-identical (verified: `?layers=semantic|category|pack|communities` + combined + no-layers
  all unchanged).

### Added

- **Map "Communities" view — clustering + hubs + surprising connections (`?layers=communities`,
  default-off).** The biggest knowledge-graph UX gap: an opt-in overlay that groups files into
  communities via **Louvain** (greedy modularity, `Store::detect_communities` in
  `crates/core/src/store/communities.rs` — deterministic, dependency-free; Louvain over plain label
  propagation so two cliques joined by a weak link don't collapse into one "monster community"),
  tints nodes by community (≤6 low-saturation HSL tints scoped to the SVG data layer; the tail merges
  to neutral grey — green/teal/info stay reserved for UI state), surfaces each community's **hub**
  (highest-PageRank file), and highlights **bridge edges** that cross communities ("surprising
  connections"). Computed server-side over the *structural* call graph (overlay edges don't shift
  membership), inline + fail-open; the legend lists clusters by hub with an honest "approximate"
  caveat. Default-off ⇒ the plain graph is byte-identical. (Verified live: 5 clusters + 29 bridges
  on Indexa's own index.)

- **"Same pack" knowledge-graph layer (`GET /api/graph?layers=pack`, default-off).** The third Map
  overlay after v0.70 "Related by meaning" (semantic) and v0.71 "Same category": files the user put
  in the same Context Pack are linked via a deterministic **star per pack** (O(n), not an O(n²)
  clique) — `Store::pack_file_edges` (`crates/core/src/store/pack_edges.rs`), fresh-connection,
  fail-open, no schema. Exact (user curation), not heuristic. A "Same pack" toolbar toggle + legend
  row; combine with the others (`?layers=semantic,category,pack`). No `layers` ⇒ byte-identical.
- **`indexa multimodal` — one-command multimodal readiness + enable.** The multimodal parsers (image
  captioning, PDF OCR, audio transcription, video-frame captioning) are fully built but opt-in;
  `indexa multimodal` now reports which are **ready** on this machine (detects tesseract/pdftoppm,
  ffmpeg, whisper-cli on PATH + a vision model in Ollama) and the exact `[parsers.*]` flag each needs,
  and `indexa multimodal --enable` turns on every ready feature via the **safe** config round-trip
  (`config::load` → mutate → `config::save`; refuses to overwrite an unparseable config — the v0.69
  anti-wipe guard; written 0600). The same readiness report is now a section in `indexa doctor`.

## [0.71.0] — 2026-06-21

### Added

- **Brand identity: a real logo + app icon (was a placeholder).** Indexa now has a mark built from
  the design system's own signature — the **green Harf apostrophe `#A4CD39` on an ink ground** (sharp,
  rounded-rect for the Dock). A single `crates/web/assets/ui/favicon.svg` is the source of truth:
  served as the browser **favicon** (`GET /favicon.svg`, was absent), regenerated into the full
  desktop **app-icon set** via `tauri icon` (so the installed macOS app, Dock, and tray show it
  instead of a blank placeholder — `icon.icns`/`.ico`/PNGs/Store logos), and shipped as a README
  lockup (`docs/assets/logo.svg`). The web header drops the generic `⊡` glyph for the apostrophe mark
  + a grey **"indexa"** wordmark (green-as-punctuation, matching the "by Harf" footer).
- **Knowledge-graph "Same category" layer (Track 3, `GET /api/graph?layers=category`, default-off).**
  A second opt-in Map overlay beside the v0.70 "Related by meaning" layer: files the user classified
  into the same category are grouped via a deterministic **star per category** (O(n), not an O(n²)
  clique) — `Store::category_file_edges` (`crates/core/src/store/category_edges.rs`), computed on a
  fresh connection, fail-open, no schema. Dashed-grey "grouping" edges (never a UI-state colour), a
  "Same category" toolbar toggle + legend row shown only when present. Combine with `semantic`
  (`?layers=semantic,category`). No `layers` ⇒ byte-identical to the call-graph view.

## [0.70.0] — 2026-06-21

### Added

- **GraphRAG "Approach C" — topic-clustered synthesis context (`[retrieval] graphrag_clusters`,
  opt-in, default-off).** On a **broad, unscoped** question, the retrieved hits are grouped into a
  few semantic clusters (greedy cosine-threshold agglomeration over the chunk embeddings MMR already
  fetches — no extra DB cost) and the synthesis prompt presents them under `=== THEME … ===` headers,
  so the model can structure a coherent multi-faceted answer. A second sub-flag `graphrag_summarize`
  adds a one-line LLM theme per cluster (≤ `graphrag_max_clusters` extra calls, fail-open). Tunables:
  `graphrag_max_clusters` (4), `graphrag_cluster_sim` (0.55). **Safety:** the clustered packing is a
  pure regrouping — citations keep a single global `[1..N]` counter (no dangling citation), the
  off/no-cluster path is **byte-identical** to today (asserted by tests), and clustering **fails open**
  to flat packing. Retrieval ranking is untouched, so the hermetic `indexa eval` is unaffected.
  **Honest A/B (live, Ollama, on Indexa's own index):** like the per-file cap, broad-question hit
  pools here are already topically cohesive, so at the default threshold they collapse into ~1 cluster
  (no distinct themes) and answers match the flat baseline — so it ships **default-off and unpromoted**
  per the pre-registered rule (don't ship a weak proxy on). It's a real lever for corpora where a broad
  query spans genuinely distinct topics. A/B harness: `cargo test -p indexa-query graphrag_ab -- --ignored`.
- **Knowledge-graph upgrade: a "Related by meaning" layer on the Map (Track 3, opt-in, default-off).**
  The Map's force-directed graph linked files that *call* each other; a new toggle overlays
  **semantic edges** between files with *similar content* — a topic relationship the call graph
  can't see — turning the call graph into a navigable knowledge graph. Edges are derived at request
  time from `chunks.embedding` (per-file centroid → pairwise cosine ≥ threshold; **no schema, no
  persistence**, re-derivable). Backend: `Store::semantic_file_edges` (`crates/core/src/store/semantic_edges.rs`,
  reusing the `search.rs` cosine/blob/scan helpers) + `GET /api/graph?layers=semantic` (`sim_threshold`
  default 0.78, `sim_max_nodes` default 300 bounds the O(n²) pass), computed on a **fresh connection**
  off the shared mutex and **fail-open** (an error leaves the call graph intact). Frontend: a "Related
  by meaning" toolbar checkbox (`js/28-graph-layers.js` + `css/20-graph-layers.css`, info-blue dotted
  edges, distinct from call tiers; a legend row shown only when semantic edges exist). **Default-off:**
  no `layers` param ⇒ the response and render are byte-identical to the call-graph-only view. Category-
  and pack-membership layers are a documented follow-up.

- **Happy-path multimodal e2e tests (the first real-media coverage).** Image captioning, PDF OCR,
  audio transcription, and video-frame extraction were all wired and gracefully degrading, but only
  their *error* paths were tested. New `--ignored`-gated tests exercise the REAL external tools on
  committed fixtures — `crates/parsers/tests/multimodal_live.rs` (OCR via tesseract+poppler,
  transcription via whisper-cli, frames via ffmpeg) and `crates/llm/tests/caption_live.rs` (vision
  captioning via Ollama). They skip cleanly when a tool/model is absent, so plain `cargo test` and CI
  stay green; run them with the tools installed to confirm the integrations end-to-end. All four
  paths verified live on this release. **Vision-model note:** the default caption model `gemma3:4b`
  loads on a stock Ollama; some Ollama builds can't load `llama3.2-vision` ("unknown model
  architecture: `mllama`") — use `[parsers.image] model = "moondream"` (or the default) if so.

- **MCP/CLI/web "retrieval-only" Ask + synthesis-model transparency.** When another tool calls the
  Indexa MCP `ask`, the answer is synthesized by Indexa's **local** model (e.g. `ollama/gemma3:12b`),
  never the caller's model — and most other tools (`search`/`get_summary`/`read_file`/`export_pack`/…)
  are pure retrieval. Now `ask` accepts `synthesize: false` (MCP), `--no-synthesize` (CLI), and
  `"synthesize": false` (web `POST /api/ask`): Indexa runs its **full retrieval pipeline** (hybrid +
  boosts + rerank + MMR + per-file cap + project overview + coverage) and returns the **packed context
  slice** for the caller to answer with its own — typically stronger — model, at no local-model cost.
  Synthesized answers now also report which local model produced them (`Answer.model`, e.g.
  `ollama/gemma3:12b`; CLI prints it, web/SSE echo it, the MCP tool appends it) so an agent knows the
  answer is bounded by that model, not its own. Additive — the MCP **tool count stays 46** (optional
  param), the single-shot synthesis path is byte-identical, and retrieval-only never persists a
  conversation turn (a slice is not an answer). The MCP `ask` description + server instructions now
  steer capable callers toward `synthesize: false`.
- **Opt-in per-file cap for broad questions (`[retrieval] broad_per_file_cap`).** On a broad/thematic
  question with no `scope`, caps how many chunks one file may contribute to the retrieved pool before
  other files get a turn, so a single chunk-dense file can't monopolise the answer's context. It's a
  pure reorder that never drops a hit (overflow just moves to the budget tail). **Default `0` (off);**
  focused and scoped `ask`s are unaffected by construction. Honest note: on a file-diverse corpus
  (e.g. Indexa's own code, where a live A/B showed broad-question retrieval already spreads ~1 chunk
  per file) there's nothing to balance, so it's a no-op there — it exists for corpora where one large
  file dominates retrieval. The deeper thematic-synthesis "GraphRAG" (cluster → per-cluster summarise
  → combine) remains future work.

## [0.69.1] — 2026-06-21

### Fixed

- **Critical: v0.69.0 could not open an existing (pre-v0.69) index.** The per-session-ledger
  migration (#293) created `idx_tool_usage_session ON tool_usage(session_id)` in the base schema
  block, which runs before the `ALTER TABLE … ADD COLUMN session_id` migration. On any index built
  by v0.68 or earlier — where `tool_usage` already exists without that column — opening it failed
  with `no such column: session_id`, so every CLI/web/MCP command aborted. The index is now created
  (idempotently) only after the column is guaranteed to exist, migrating older indexes in place.
  Fresh-DB tests didn't catch it (a new in-memory DB gets the column from the base `CREATE TABLE`);
  a regression test now opens a simulated pre-v0.69 index. **Upgrade straight to v0.69.1.**

## [0.69.0] — 2026-06-21

### Added

- **Per-session token-savings ledger.** Each Conversational-Ask session now persists its own
  cumulative savings, exposed at `GET /api/session-impact/{session_id}` — so a conversation can show
  how much it saved versus serving whole files (previously only the weekly `/api/impact` aggregate
  existed). A migration-guarded nullable `session_id` column on `tool_usage` tags web `ask` rows with
  their session; MCP/CLI calls stay session-less and still feed the weekly aggregate. Reuses the
  existing `ask_sessions` infrastructure; the token figure is the same honest `bytes/4` estimate.
- **C and C++ in the code graph.** `dependencies` / `who_imports` / `who_calls` / `blast_radius` /
  `code_graph` now cover C and C++ (8 languages, up from 6). Calls resolve through `call_expression`
  (including C++ method and `ns::`-qualified calls); imports through `#include` (`<system>` and
  `"local"` headers); function definitions link cross-file. `#include` matching is lexical/loose, so
  C/C++ leans on the labeled bare-name fallback tier more than the others (documented in
  `docs/methodology.md`). Adds `tree-sitter-c` + `tree-sitter-cpp` (MIT, bundled-C via `cc` like the
  other grammars — openssl-free preserved on host and aarch64-linux). (Track 2, retrieval intelligence.)
- **Batched cloud embedding (OpenAI / Google).** When `[embedding] provider` is `openai` or
  `google`, the deep phase now embeds each ~64-chunk group in **one** request (OpenAI array `input`;
  Google `:batchEmbedContents`) instead of one HTTP round-trip per chunk — a large speedup for cloud
  embedding on big indexes (the local Ollama adapter already batched). Both **fall open**: any error,
  count/dimension mismatch, or — for OpenAI — a response whose `index` fields don't realign cleanly
  drops back to per-chunk embedding, so a batch can never misalign or lose a file's vectors. The
  realignment logic is unit-tested; the live round-trip is covered by `#[ignore]`d API tests.

### Fixed

- **`POST /api/keys` no longer wipes your config when it can't be parsed.** The handler loaded the
  config with `unwrap_or_default()`, so a present-but-unparseable `config.toml` silently became a
  fresh default that was then saved back — clobbering every setting and any already-stored API keys
  just to add one. It now refuses (HTTP 500) to overwrite an unparseable config, matching the other
  config-writing endpoints; a missing config still loads as default, so first-time key entry works.
- **Chunkers can't hang on a degenerate config.** The text fixed-window loop (stride =
  `chunk_size − overlap`) and the markdown per-section splitter (stride = `chunk_size − 100`) could
  advance by zero — and spin forever — when `overlap >= chunk_size` or `chunk_size <= 100`. Both now
  `.max(1)` the stride (a no-op at the default `size = 800` / `overlap = 100`), matching the existing
  guard in the org-mode chunker. Regression tests added.
- **Secret redaction preserves the assignment separator.** `redact_secrets` rewrote every
  `key: value` / `key=value` to `key = [REDACTED-secret]`, normalizing the separator; redacting a
  YAML/TOML config therefore broke its syntax. It now keeps the original separator
  (`api_key: [REDACTED-secret]`, `token=[REDACTED-secret]`), so the redacted artifact stays
  syntactically intact. The secret value is still fully removed.

### Documentation

- **Trued-up retrieval & parser docs that had drifted from the code.** `docs/config.md` now shows
  the real `[retrieval]` defaults (`top_k = 12`, `rerank = true`, `context_budget = 8000` — they
  flipped in v0.44) and documents the previously-undocumented `rerank_backend`, `mmr_lambda`,
  `recency_boost`/`recency_days`, and `archive_segments`/`archive_penalty` knobs. Image captioning,
  audio transcription, and PDF OCR are documented as **opt-in and shipped** (with their real config
  keys and external-tool requirements) instead of "(future) / not yet wired". `docs/methodology.md`
  now describes re-ranking as on-by-default with the v0.43 cross-encoder backend as the opt-in
  option (was "off by default, a future cross-encoder"), fixes the invalid `[parsers.pdf] backend =
  "marker"` example to `"ocr"`, and adds a decision-log row for the v0.44 default flip. The
  `indexa graph` empty-result hint now lists all eight code-graph languages (C/C++ were missing).
- **Synced the remaining stale docs surfaced by a full-codebase audit.** `USAGE.md` now states the
  MCP server exposes **46 tools** (was "42") and shows the real `[retrieval]` defaults (`top_k = 12`,
  `rerank = true` + `rerank_backend`, `context_budget = 8000`); the `docs/config.md` "Full example"
  retrieval block was corrected to match; the `Describer::describe` trait doc now says "1–2 sentence"
  (matching the prompt templates) instead of "One-sentence". Also dropped two unused dependencies
  (`thiserror`, `tracing`) from `crates/parsers/Cargo.toml` (kept at the workspace level for the
  crates that do use them).

## [0.68.0] — 2026-06-20

### Changed

- **Sparse / keyword search now tokenizes the query instead of phrase-matching it whole.** The FTS5
  MATCH was built by wrapping the entire query in quotes — one phrase — so a multi-word natural-
  language question (`"how does the watcher reindex changed files"`) only matched a near-verbatim
  adjacent run and returned almost nothing in `--mode sparse`. It now emits `"<whole query>" OR
  "term1" OR "term2" …`: the exact phrase still scores highest (adjacency), while the individual
  content terms (stopwords dropped) add recall, BM25-ranked. The same expression feeds the lexical
  arm of the default hybrid (`rrf`) `ask`/`search`, so they gain the recall too. On Indexa's own
  self-golden eval (sparse): hit-rate 0.69 → **1.00**, recall 0.67 → **0.98**, nDCG 0.67 → **0.85**
  (the 18 existing keyword probes unchanged; 8 added natural-language questions go miss → hit). No
  new dependency. *(Track 2, retrieval intelligence — PR #1.)*

- **Web UI restyled onto the Harf design system** (a bilingual editorial brand: cool-grey
  scale + a single green apostrophe as punctuation, Geist type, √2 spacing, 5/4 type scale, sharp
  corners + hairlines). **Stage 1 — the token foundation:** `01-tokens.css` is rewritten to the Harf
  palette/type/spacing/radii/motion with `light-dark()` dark mode (the existing `data-theme` toggle
  still drives it); the legacy token names alias onto Harf tokens, so the whole UI re-skins. Active/
  selected UI is now teal (`--positive`); the brand green is reserved for marks. Fonts switch to Geist
  + Geist Mono. **Stages 2 & 4 — components + brand:** cards/panels/modals are now sharp-cornered with
  hairline borders (4px kept only on buttons/inputs); primary buttons use the ink fill (paper text,
  inverts per theme) while teal stays for active/selected state; the focus ring is Harf's green ring;
  leftover GitHub-blue selection tints became the teal accent; floating layers regained their shadow (a
  `light-dark()`-wrapping bug from stage 1 that made every shadow resolve to `none` is fixed); and a
  quiet "by Harf" sign-off (a leading green apostrophe stamp) sits in the footer. **Stage 3 — emoji →
  marks:** the ~70 emoji across the UI are replaced with the system's vocabulary — mono status marks
  (`✓` `✕` `⚠`) inline, and clean single-stroke inline SVG icons (currentColor) for the topbar/footer
  buttons and the theme toggle. The UI now reads end-to-end as a Harf product in both light and dark.
- **Answer "confidence" is now labelled "retrieval coverage"** across CLI (`ask`), web, MCP, README, and
  `docs/methodology.md`. It was always a heuristic read of the retrieval evidence — not a calibrated
  probability — so the honest term is "retrieval coverage" (how well the cited sources cover the
  question), not "confidence." Display-only: the `--json` / MCP / SSE field stays named `confidence`
  for backward compatibility.

### Added

- **`indexa deep --no-embed`** — an FTS-only deep pass: parse + chunk + index for sparse (BM25)
  search **without computing embeddings**. Skips the Ollama preflight and every model call
  (embeddings, contextual blurbs, image captions, audio transcription, PDF OCR), so it runs fully
  offline with no models pulled. The index serves `--mode sparse` search/`ask`; dense/hybrid
  retrieval needs a later plain `deep` (which self-heals the vector-less chunks automatically). Makes
  a retrieval-eval run hermetic, and is handy for a quick models-free index.
- **Indexa now runs its own retrieval eval in CI.** A new advisory `retrieval eval (self-golden,
  hermetic)` job indexes the checkout with `deep --no-embed` and scores the **exact production
  `retrieve()` ranking** against a committed golden set ([`fixtures/self-golden.json`](fixtures/self-golden.json))
  — catching chunking / parsing / tokenization / ranking regressions that fmt/clippy/test can't see.
  Golden `expect_paths` now also accept repo-**relative** paths (boundary-suffix matched against the
  stored absolute path), so a committed fixture is portable across checkouts and machines.
- **`indexa eval` now reports recall@k and nDCG@k** alongside hit-rate / MRR / precision (per-question
  columns + run aggregates `mean_recall` / `mean_ndcg`, in the table and `--json`). `hit@k` only asks
  "any expected path?"; **recall@k** grades how many of them were retrieved, and **nDCG@k** catches a
  *ranking* regression (an expected hit sliding from #1 to #6) that hit-rate is blind to.
- **`indexa eval` gained a baseline regression gate.** `--baseline <prev.json>` prints the per-metric
  delta vs a saved run (a `vs baseline:` line); `--max-regression <d>` (default `0.0`) exits 1 if any
  aggregate metric drops more than `d` below it. This turns the eval from an absolute floor into a
  relative gate — a retrieval change can prove it didn't regress ("MRR 0.74 → 0.61" fails the build).
  Float round-trip jitter is ignored, so an identical run never false-fails.

## [0.67.0] — 2026-06-20

A hardening, parity, and performance pass — plus a dependency refresh. Found and verified through
three adversarial review sweeps of the codebase.

### Security

- **Context Pack export over the web no longer leaks secrets.** `GET /api/packs/{name}/export` was
  the one export surface that served indexed content without the secret-redaction every other export
  path applies; an API key that had slipped into a summary or chunk could be served verbatim. It now
  redacts like the rest, with a regression test guarding it.

### Added

- **Sharper MCP/web/CLI parity.** `search`/`search_pack` now show each hit's chunk `#seq` (so an
  agent can drill in with `get_chunk_context`); `export_pack` gained `changed_since`/`category`
  slicing (matching CLI/web); `code_graph` can report dependency **cycles**; `ask` shows the
  per-answer "retrieved-slice" impact to the agent (as the CLI and web already do); `ask` accepts a
  `top_k` retrieval-breadth override on MCP and web; and `read_file` accepts a byte `offset` so an
  agent can page past the 40 KB cap on large files.
- **Web Insights gained the `largest` (bloat) and `languages` (breakdown) views** that the CLI and
  MCP already had.
- **Configurable archive down-weighting.** New `[retrieval] archive_segments` and `archive_penalty`
  let you extend the historical-path list (e.g. `legacy/`, `attic/`, `backup/`) or disable the
  penalty entirely (`archive_penalty = 0.0`) — fixing the case where a live working folder named
  `old/` was silently down-ranked with no opt-out. Defaults reproduce the previous behavior.

### Changed

- **Dependency refresh:** `zip` 2→8, `kamadak-exif` 0.5→0.6, `notify` 6→8 + `notify-debouncer-full`
  0.3→0.7, `axum` 0.7→0.8, and `actions/setup-node` 5→6. No behavior change; the tree stays
  openssl-free.
- **Faster tree browsing.** Expanding a directory previously ran several per-child subtree scans and
  held the shared store lock for the whole query; it now uses one set-based aggregation pass and a
  fresh read connection, so a big folder no longer stalls other requests. Behavior is unchanged
  (proven by an equivalence test against the previous implementation).
- **Conversational follow-ups are more robust** — the query-rewrite step no longer mistakes a chatty
  model preamble ("Sure, here's the query:") for the actual search query.

### Fixed

- **`indexa watch` correctly indexes newly-created files.** A new file under a watched root used to
  get its chunks indexed but no entry row, so it was never summarized and was silently dropped by the
  next `prune`. It now gets a proper entry (and editing a file no longer wipes its classification).
- **No more dangling `[N]` citations** in answers whose last source was trimmed to fit the budget —
  the trimmed chunk is now cited like the rest.
- **No panic on odd interval input.** `--changed-since`, the `?changed_since=` web param, and the
  `[scan] auto_reindex` config no longer crash on a value ending in a multibyte character; they
  reject it cleanly.
- **The "update your CLI" banner clears once you do.** Running `indexa update` now clears the stale
  CLI-version marker, so the web banner stops nagging about an already-applied fix.
- **Honest readouts.** `prune` (CLI + MCP) now counts the app-detections it removes; the docs no
  longer overstate the code graph as covering C/C++ (it's six languages: Rust, Python, JS, TS, Go,
  Java).
- **Remote-source fetches are size-capped** (8 MB) so a hostile or huge page can't exhaust memory.
- Internal hardening: config files are tested to be `0600`, a flaky ANN-recall test was de-flaked,
  unsupported `**` fingerprint markers are correctly rejected, and duplicated escaping / char-boundary
  helpers were consolidated into one tested place.

## [0.66.0] — 2026-06-19

Indexa now understands *groups* of files, not just individual ones — it recognizes when a directory
is a known application or structure (a Rust crate, a Next.js app, a Django project, a macOS `.app`
bundle, a Terraform module, a Jupyter project, …) and folds that into the index's knowledge.

### Added

- **Application & structure recognition.** A directory is now matched against a signature library to
  identify what kind of thing it is, across four families: code/frameworks (incl. CMS like
  WordPress), OS software & bundles (macOS `.app`, Snap, Homebrew, …), infra & config (Docker,
  Kubernetes, Terraform, Ansible, GitHub Actions, …), and document/data bundles (LaTeX, Quarto,
  Jupyter, datasets). Detection runs automatically during `indexa index` and is **persisted**, so it
  surfaces everywhere: `indexa inspect` (an "App" line), the **project overview** that `ask` uses for
  broad questions (so an answer can say "this folder is a Django app"), MCP `inspect`/`project_overview`,
  and the web "Indexed facts" panel. `indexa fingerprint` now reads the persisted detections.
- **Richer signature grammar.** Fingerprints can now require `all_of`/`any_of` markers, forbid
  `none_of` anti-markers (e.g. a Terraform module but not a `.terraform/` cache), and match nested
  paths (`Contents/Info.plist`) and globs (`*.xcodeproj`, `*.tf`) — not just direct-child filenames.
  Overlapping matches are ranked by specificity (Next.js wins over a bare Node package). The user
  `fingerprints.json` catalog still works; old definitions parse unchanged.
- **Sourced signature library.** A broad curated built-in library plus a snapshot seeded offline from
  CycloneDX cdxgen's project-type catalog (Apache-2.0, with per-rule provenance) for the long tail of
  language manifests. The runtime never fetches anything — the snapshot is committed and regenerated
  by a maintainer-run generator (`tools/gen-fingerprints`).

## [0.65.0] — 2026-06-19

The update window respects your history — and now your terminal does too. When the desktop app
updates but the standalone CLI it spawns (and the MCP server behind it) stays behind, that skew is
no longer silent: Indexa detects it and tells you how to fix it.

### Added

- **CLI ↔ app version-skew detection.** `indexa doctor` gains a **Version sync** check and
  `indexa status` (human + `--json`) reports `app_version`/`version_skew` when your terminal
  `indexa` is older than the installed desktop app — the trap where the app updated but the CLI
  (and the MCP server that runs `indexa mcp`) kept serving stale behavior with no signal. The MCP
  `get_stats` tool warns an agent when it's talking to a stale binary. Each tells you the fix
  (`indexa update`, then restart MCP). Fail-open and offline; the tool count stays 46.
- **Stale-CLI banner in the web UI.** After a desktop update whose CLI auto-refresh didn't land the
  new version, the app records it and the web UI shows a dismissible banner (driven by
  `GET /api/health`'s new `cli_skew` field).

### Fixed

- **The post-update CLI refresh is no longer silent best-effort.** The desktop app now verifies the
  refreshed CLI actually reports the new version and surfaces the result instead of swallowing a
  failed download/sign — the root cause of a CLI/MCP that quietly rotted several versions behind the
  app. A failed `codesign` on a freshly-installed CLI is now logged rather than discarded.

## [0.64.0] — 2026-06-18

Conversational Ask, an MCP Resources + Prompts surface, structured answers, and two
feature-completeness fixes — all additive (single-shot Ask is unchanged).

### Added

- **Conversational Ask (multi-turn).** Pass a `session_id` and follow-ups remember the
  conversation: prior turns are folded into the prompt (budget-clamped to ≤25% of the context
  budget, oldest-first) and the follow-up is rewritten into a standalone retrieval query (one
  extra local-LLM call, only when there's history — single-shot Ask gains zero latency). Wired
  across the **web chat** (a persistent thread + a "＋ New conversation" button), the **CLI**
  (`indexa ask --session-id <id>` / `--continue`, with a `--json` `session_id` field), and the
  **MCP `ask` tool** (optional `session_id`). Sessions persist in two new tables
  (`ask_sessions`, `conversation_turns`).
- **MCP Resources + Prompts.** The MCP server (previously tools-only) now also exposes **4
  read-only resources** — `indexa://overview`, `indexa://packs`, `indexa://pack/{name}`,
  `indexa://summary/{path}` (secrets redacted) — and **3 prompt templates**:
  `onboarding-overview`, `explain-file`, `pack-context`. The 46-tool surface is unchanged.
- **Markdown tables in answers.** The web chat renderer now draws GFM pipe tables, and the
  answer prompt gently suggests a table when comparing several items.
- **Answer coverage hint.** Ask now reports salient question terms that appear in *none* of the
  cited sources ("may not cover: …") in the CLI, web, and MCP — a heuristic "the index may not
  cover this aspect" signal (previously an always-empty placeholder).

### Fixed

- **Speaker-note ↔ slide mapping in `.pptx`** now follows the relationships graph
  (`ppt/slides/_rels/slideN.xml.rels`) instead of ordinal position, so notes attach to the right
  slide even when only some slides have them (was off-by-one with sparse notes).

## [0.63.0] — 2026-06-18

Maintainer-facing internals cleanup — no behavior change.

### Changed

- **Split `decisions/detectors.rs` (2,009 lines) into `detectors/{mod, tests}.rs`.** The 1,069-line
  inline test module moved to its own file; the production code is byte-identical and stays in `mod.rs`.
  A pure move with zero re-wiring (the test module keeps the same module path, so its `super::`
  references are unchanged), proven by the 32 detector tests passing unchanged.

## [0.62.0] — 2026-06-18

Catch a slow Ollama before it stalls an index.

### Added

- **`indexa doctor --latency`** — times a tiny embed + generate against Ollama and reports each
  (e.g. `embedding (nomic-embed-text): 820 ms · generation (gemma3:4b): 3800 ms`), warning when
  either is slow. `doctor` already confirmed the models were *pulled*; this catches the case where
  they're present but the server is overloaded, swapping, or a slow/remote host — so you find out in
  one second instead of ten minutes into an index. Opt-in (it loads the models); plain `indexa doctor`
  stays token-free and now points to the flag.

## [0.61.0] — 2026-06-17

Maintainer-facing internals cleanup — no behavior change.

### Changed

- **Split the 1,326-line `jobs_exec.rs` into focused modules.** The web background-job executor is
  now `jobs_exec/{mod, watchdog, deep}.rs`: the 680-line `run_deep_phase` (the parse → chunk → embed
  loop with caption / transcribe / OCR / video sub-passes) and the memory watchdog each live in their
  own file, leaving the orchestration + scan/summarize phases in `mod.rs`. A pure module move (no logic
  change) — verified by the unchanged test suite, clippy, and an end-to-end `index` run exercising the
  full scan → deep → summarize pipeline through the split code.

## [0.60.0] — 2026-06-17

Sliced exports, everywhere: the `--changed-since` / `--category` filters now work on every export surface, not just `indexa export`.

### Added

- **`indexa pack export --changed-since <window>` / `--category <name>`** — the relational slice
  from v0.58 now applies to pack exports too (e.g. export just the code in a pack, or just what
  changed this week).
- **Web export slicing** — `GET /api/export` and `GET /api/packs/:name/export` accept
  `changed_since` and `category` query params, and the web workspace's Export menu gains two
  optional "changed since" / "category" fields so it's usable from the UI, not just the API.
- The shared filter is now `indexa_query::build_export_filter` (lifted out of the CLI), so all four
  export surfaces — CLI `export`, CLI `pack export`, web `/api/export`, web pack export — slice
  identically and stay in sync.

### Changed

- A web export whose slice matched nothing returns `404` (or `422` for packs) with a clear
  "widen the slice" message instead of an empty `200` — the same honesty guard the CLI already has.

## [0.59.0] — 2026-06-17

See the savings: every answer now shows how much smaller the served context was than the source it drew on.

### Added

- **Per-answer impact readout.** Each `ask` now reports the concrete "retrieve the slice" win for
  *that* answer — e.g. `served 4.2 KB vs 1.8 MB of source — 99% less to your AI tool`. It appears under
  the answer in the web workspace, as a line in the CLI (`indexa ask`), and as an `impact` object
  (`served_bytes` / `counterfactual_bytes` / `saved_percent`) in `indexa ask --json` and the
  `POST /api/ask` response. The README's token-savings pitch is now verifiable at the point of use,
  not just in aggregate `status`. The figure is honest: it compares against the **cited** files (not
  the whole repo), is shown only when there was a real win, and is capped at 99% (a real answer always
  serves *something*). The byte counts come from the existing usage telemetry — no extra work per query.

### Changed

- **`indexa ask` usage telemetry now counts the citation bytes it serves, not just the answer text.**
  The CLI's recorded "served" figure (the basis for the cumulative savings in `indexa status`) previously
  counted only the answer text; it now matches the web surface (answer + delivered citations). This
  slightly *lowers* reported aggregate savings going forward — the old number modestly overstated them.

## [0.58.0] — 2026-06-17

Sliced exports: hand your AI tool exactly the part of the repo that matters — and an export now fails loudly instead of writing an empty file.

### Added

- **`indexa export --changed-since <window>`** — export only files modified within a window
  (e.g. `7d`, `12h`, `90m`, `3600s`), plus the directories on the path to them. A relational
  slice that reuses the index's recorded mtimes — no re-scan. Great for "give my AI tool just
  what changed this week."
- **`indexa export --category <name>`** — export only files in a classification category
  (e.g. `code`, `document`, `media`, `work`). Combine with `--changed-since` to intersect
  ("code I touched this sprint"). Reuses the classification table.

### Fixed

- **`export` and `pack export` no longer silently succeed when they produced nothing.** Previously,
  exporting with no index, no summaries, or a slice that matched no files printed a notice **to
  stdout** and exited `0` — so `indexa export > ctx.xml` wrote the notice *into* the file and a CI
  step saw success. Both now error to stderr with a non-zero exit, so a piped/automated consumer can
  trust that a successful export is a valid artifact.

## [0.57.0] — 2026-06-17

A maintainer on-ramp: the codebase is easier to read and contribute to, with **no change to behaviour** (every existing test still passes, unchanged).

### Changed

- **The 2,377-line Q&A pipeline is split into focused modules.** `crates/query/src/qa.rs` is now
  `qa/{confidence, mmr, retrieve, explain, synthesize, agentic}.rs` (+ `mod.rs` for the shared types
  and the public re-exports). The `qa::` public API is byte-identical — a pure file move with
  `pub(crate)` visibility, proven by the unchanged test suite.
- **The 3,535-line store test file is split by concern.** `crates/core/src/store/tests.rs` is now
  `store/tests/` — one file per concern (basics, queue, packs, weights, insights, graph, scoped
  resolution, entry cleanup, decisions, usage, incremental) with shared fixtures in `tests/mod.rs`.
  All 132 tests preserved.
- **The web `ask` retrieval-config mapping is extracted to pure functions** (`qa_config_from` /
  `agentic_from`), so it can be unit-tested without constructing a full server `AppState`.

### Added

- **Contributor docs.** A new [how-to: add an MCP tool](docs/how-to/add-an-mcp-tool.md) (tools live in
  router modules, **not** `lib.rs`), a [web-UI assets README](crates/web/assets/ui/README.md)
  documenting the `include_str!` concat-order convention, `//!` module headers on `indexa-core` and
  `indexa-cli`, and a CONTRIBUTING section on adding an MCP tool plus the CI / desktop-build gate.
- **More unit tests** — `apply_mmr` no-op edge cases (fewer than two candidates; no embeddings) and the
  web `ask` config-mapping (scope normalization, agentic flag precedence).

### Fixed

- **Corrected the contributor map in `docs/architecture.md`.** The "Add an MCP tool" row pointed at
  `crates/mcp/src/lib.rs` and `#[tool]`; tools are actually defined across eight router modules and
  composed with `+` in `tool_router()`. The "store table" row now points at the new `store/tests/`
  layout.

## [0.56.0] — 2026-06-17

A flawless first run: no silent model wall, no dead buttons.

### Added

- **Indexa offers to pull the local models for you.** The first time you `index` (or run any command
  that needs Ollama), if a required model isn't pulled, Indexa now asks — "Download them now? [Y/n]" — and
  pulls each with a **live progress bar**, instead of failing with a manual `ollama pull` instruction and a
  silent ~11 GB wait. New `indexa_llm::ollama_pull` streams Ollama's `/api/pull` progress (no new
  dependency). In a non-interactive shell (CI/pipes) it still prints the manual instruction and exits.

### Changed

- **`indexa deep` shows rate + ETA.** The per-file progress line now reads `[120/4000] 42/s · ETA ~1m ·
  <file>`, so a long indexing pass visibly progresses instead of looking stuck.
- **README first-run is honest about setup.** The install section now leads with the auto-pull + `indexa
  doctor`, rather than presenting the 11 GB download as a manual prerequisite.

### Fixed

- **The "Add a folder" button worked.** `openAddRoot()` was referenced by the empty-state CTA and the
  sidebar "+" but never defined — clicking it threw. It now prompts for a folder path and kicks off an
  index job.

## [0.55.0] — 2026-06-17

The knowledge graph becomes the flagship view, and the README stops lying.

### Changed

- **The interactive code graph is now the default Map view, and it animates.** Opening **Map** lands on the
  force-directed knowledge graph (was a third sub-tab behind the treemap), and the layout now *blooms* into
  shape via an animated cooling loop instead of snapping into place. Added **wheel-zoom** (around the cursor)
  and **drag-to-pan**. Nodes are still sized by centrality; edges still show the honest resolution tier
  (solid = confident, dashed = approximate bare-name match). Respects `prefers-reduced-motion` (settles
  instantly). All vanilla SVG — no new dependencies.
- **The README's "See it work" output is now real.** The previous console block showed fabricated numbers and
  an invented answer; it's replaced with Indexa's actual 3-phase indexing output and a real `ask` answer
  (Indexa indexing its own repo, so the numbers are reproducible). For a project whose pitch is "every claim
  is true," the front page now holds to it.

## [0.54.0] — 2026-06-17

Deeper code-graph reachability and richer slide parsing.

### Added

- **Transitive blast radius.** "What breaks if I change X?" can now follow the call chain more than one
  hop. The `blast_radius` MCP tool takes a `depth` (1 = direct callers, 2 = +one transitive hop = the old
  default, up to 5 for reach through chains), and `indexa graph --blast <symbol> --depth N` exposes the
  same from the CLI. The walk is cycle-safe (each file is visited once) and bounded.
- **Chart & SmartArt text from slides.** `.pptx`/`.ppsx` indexing now extracts text from embedded charts
  (`ppt/charts/chartN.xml`) and SmartArt diagrams (`ppt/diagrams/dataN.xml`) as deck-level chunks, so the
  numbers and labels living in a chart or org-diagram are searchable — closing a documented parsing gap.
  (Styling/layout diagram parts are excluded; embedded OLE objects still aren't extracted.)

## [0.53.0] — 2026-06-17

The v0.52 cumulative changelog now shows up everywhere, plus a few honest edges.

### Added

- **"What's new" in the web Software Update panel.** When an update is available, Settings → Software
  Update lists every version's notes between your installed version and the latest — the same span the
  desktop modal shows — fetched only when an update exists, and silently omitted if it can't be fetched.
- **"What's new" in `indexa update`.** The CLI now prints the cumulative changelog before the confirm
  prompt (and on `indexa update --check`), so you see what you're getting before installing.

### Changed

- **Archives tell you when a listing is capped.** A `.zip`/`.tar` with more than 5,000 entries now appends
  "(listing truncated — showing first 5000)" instead of silently showing a partial count as if it were whole.
- **Model pulls can't hang forever.** The web model-download proxy now aborts with a clear error if Ollama
  goes silent for 120s mid-stream (a live, slow download is unaffected — there's no overall timeout).
- **MMR diversity is clamped to a sane range.** A hand-edited out-of-range `[retrieval] mmr_lambda` can no
  longer invert relevance; it's clamped to `[0, 1]`.
- **Docs corrected:** the repo is public (not private); the contributing notes reflect that branch
  protection — not Actions billing — is what requires the PR + CI workflow.

## [0.52.0] — 2026-06-17

The update window now respects your history.

### Changed

- **The update window shows every version you're getting, not just the newest.** When the desktop app
  updates across several releases (e.g. 0.49 → 0.52), the changelog modal now lists each in-between version's
  notes — assembled from the release-tagged `CHANGELOG.md`, newest first — instead of only the latest section.
  `latest.json` can't do this on its own: it's baked at release time and doesn't know which version you're
  coming from, so only the app assembles the span. It fails open — if the changelog can't be fetched, it
  falls back to the single newest section, so an update is never blocked. (The assembling code runs in the
  app *doing* the updating, so this takes effect for updates **from 0.52 onward** — the jump to 0.52 itself
  still shows only 0.52's notes.) No new dependencies; reuses the existing rustls HTTP client.

## [0.51.0] — 2026-06-16

UX polish from the experience audit. (Several audited items — job-warning badges, model-role chips, the
graph "approximate edge" caveat, the chunk tooltip — were already in place; these close the genuine gaps.)

### Changed

- **Scoped Ask shows the way out.** When a question is scoped to a file/folder, the answer now carries an
  inline note ("Answered within X only — clear the ✕ chip to search everywhere"), so a thin or empty
  scoped reply isn't mistaken for "Indexa doesn't know it."
- **CLI errors point somewhere.** A failed command now prints a Troubleshooting line — run `indexa doctor`
  (checks Ollama liveness, models, config) or read the log at `<data-dir>/logs/indexa.log` — then exits
  non-zero, instead of a bare error.

## [0.50.0] — 2026-06-16

"Format Wave 3": Apple iWork, binary symbols, and Outlook `.msg` — three more types Indexa understands.

### Added

- **Apple iWork** (`.pages` / `.numbers` / `.key`) — extracts text from the embedded preview PDF (rendered
  snapshot, via the existing PDF path; **zero new dependency**). A file without a preview yields a quiet stub.
- **Binary symbols** (`.so` / `.dylib` / `.exe` / `.o` / `.wasm` / `.jar`) — lists the symbols/exports a
  compiled artifact declares (ELF/Mach-O/PE via `object`, wasm via `wasmparser`, `.jar` class names), so
  "what defines X" can reach a binary. Names only — no disassembly; a stripped binary is a quiet stub.
- **Outlook `.msg`** — now extracted (subject + body from the OLE MAPI streams via `cfb`) instead of a
  stub. Legacy `.ppt`/`.doc` (PowerPoint/Word binary) remain honest stubs.

### Notes

- New deps `object`, `wasmparser`, `cfb` are Apache-2.0/MIT and pure-Rust — verified openssl-free on host
  **and** `aarch64-unknown-linux-gnu`, and `cargo deny` (licenses + advisories) clean.
- `indexa formats` now lists 84 formats; `docs/methodology.md` updated. Recursive archive extraction (vs.
  the current listing) remains a deliberate non-goal for now.

## [0.49.0] — 2026-06-16

"Know what's supported, see what's using your RAM": a queryable formats list, an honest memory readout,
and clearer empty states.

### Added

- **`indexa formats`** (+ the MCP `list_supported_formats` tool — now 46) lists every file format Indexa
  understands with its support level (full = text extracted · metadata = listing/EXIF only · stub =
  recognised but not extracted · textfallback = sniffed as text) and MIME type; `--json` and `--level`
  filters. Backs the "understands every file" claim with a queryable, drift-tested list — parsers declare
  their formats via the new `Parser::declared_formats`.
- **"What's using my RAM" readout** — the engine bar gains a read-only popover (and `GET /api/engine/processes`)
  listing the top memory-consuming processes so you can decide what to quit. Indexa **does not** purge or
  kill other apps' memory: that's invasive and counterproductive (macOS hands back free cache on demand).
  This is the honest, useful answer, alongside the existing Free Models button and conservative profile.

### Changed

- Clearer empty states: the Map and folder tree now say "no summaries built yet — index for search"
  (distinct from a bare scan), and the ⚡ row-action tooltip explains the deep/embed phase vs. scanning.

## [0.48.0] — 2026-06-16

"Understand even more files" (format Wave 2): email, archives, and opt-in scanned-PDF OCR.

### Added

- **Email `.eml`** — parsed with `mail-parser` (Apache-2.0/MIT, pure Rust): subject, from/to, date,
  body (plain text, or the HTML part converted), and attachment *names*. `.msg` (Outlook OLE) gets a
  quiet stub rather than a hard error.
- **Archives `.zip` / `.tar` / `.tar.gz` / `.tgz`** — listed by entry name + size, so an archive is
  searchable by the files it contains. Shallow (entry contents are not extracted — avoids zip bombs);
  registered after the Office/EPUB parsers so it never claims their zip containers.
- **Scanned-PDF OCR (opt-in).** Set `[parsers.pdf] backend = "ocr"` to OCR PDFs with no text layer:
  pages are rasterised with `pdftoppm` (poppler) and recognised with `tesseract` (`ocr_binary` /
  `ocr_lang` configurable). Both are external tools; OCR fails open to the text layer when they're
  unavailable, and runs in the indexing pipeline (CLI `deep`/`index` and the web build).

### Fixed

- **Dead PDF `backend` config.** `[parsers.pdf] backend` defaulted to `"pdfium"` but nothing ever read
  it (no pdfium dependency existed). The default is now the honest `"text"`, with `"ocr"` wired.

### Notes

New dependencies `tar`, `flate2`, `mail-parser` are all Apache-2.0/MIT and pure-Rust — verified
openssl-free on host and `aarch64-unknown-linux-gnu`, and `cargo deny` clean.

## [0.47.0] — 2026-06-16

"Read the web too": HTML files are now parsed structurally instead of as flat text.

### Added

- **HTML parser** (`.html`/`.htm`/`.xhtml`). `<script>`/`<style>` are stripped, the page is converted
  to Markdown (htmd — Apache-2.0, already used by the remote-source fetch path), then chunked through
  the shared heading-aware Markdown sectioner, so an `<h1>`/`<h2>` structure becomes the same breadcrumb
  headings a `.md` file gets. Previously `.html` fell through to the fixed-window text parser.
  Dynamic/JS-rendered content is not executed; tables flatten to Markdown.

### Changed

- Markdown sectioning is now a shared `chunk_markdown` helper used by both the Markdown and HTML
  parsers — no duplicated logic.

## [0.46.0] — 2026-06-16

"Understands more files": new parsers for Jupyter notebooks, SVG, and clean RTF, plus Markdown
frontmatter extraction — and the built-in parser list now lives in exactly one place.

### Added

- **Jupyter `.ipynb`** — one chunk per cell (code cells language-tagged from the kernel; outputs
  skipped), so notebooks are indexed as their source instead of noisy JSON.
- **SVG `.svg`** — extracts `<text>` / `<title>` / `<desc>` content; path geometry and CSS are
  ignored (no OCR of outlined glyphs). Diagrams become searchable by their labels.
- **Markdown frontmatter** — a leading `---` YAML block (`title`/`tags`/`date`/`description`/`author`)
  is lifted into a searchable chunk instead of being treated as body text.

### Changed

- **RTF is parsed, not dumped.** `.rtf` now goes through a control-word stripper that drops markup
  and skips font/colour/style tables and `\*` ignorable destinations, leaving the prose — previously
  the raw control words leaked into the index.
- **Single parser registry.** The built-in parser list was duplicated between `Registry::new` and the
  free `parse` function; the free function now delegates to the registry, so a new parser is added in
  one place.

### Notes

`docs/methodology.md` now documents the full parser table plus an honest "known parsing gaps" list
(structured HTML, OCR, email, archives, Apple iWork, binary symbols) — the next format waves.

## [0.45.0] — 2026-06-16

"Summaries that name the API": file summaries are now built from a representative sample across the
file's chunks (not chunk 0 alone), and code files get their public symbols injected so the summary —
and retrieval — can name the functions and types a file actually exports.

### Changed

- **Richer summary input.** `summarize` composes each file summary from a document-level sample across
  the file's chunks (via the shared contextual `build_doc_context`, bounded to 4 000 chars) instead of
  the first chunk alone, so multi-section files are represented rather than just their opening.
- **API surface in code summaries.** For code files, the symbols the file *defines* (from the stored
  `defines` code-graph edges — no re-parse) are prepended to the summary input, with idiomatic noise
  (`new` / `default` / `with_*` / `get_*` / …) filtered via the shared `is_idiom_symbol` denylist. File
  summaries now name the real functions/types a file exports, so "which file defines X" and "what does
  this file export" retrieve and answer better. Both enrichments reuse already-indexed data (no extra
  LLM call) and fail open to the plain sample. Existing summaries regenerate only when their file
  content changes or you re-run `summarize`.

## [0.44.0] — 2026-06-16

"What is this project?": the no-argument project overview and tree root now work, retrieval defaults
are tuned to surface specifics instead of "the context doesn't say," and the README leads with how
Indexa rolls a summary of every file up into folder and whole-project context.

### Fixed

- **`project_overview` (no scope) and the tree root listing returned nothing** even though the
  roll-up existed. `Store::root_paths()` returned the indexed root's *un-indexed filesystem parent*
  instead of the indexed root directory itself, so the overview resolved to a summary-less path and
  walked away from the data; `tree_level("")` matched on an empty `parent_path` that no row carries.
  Both now resolve the indexed roots correctly — a pure read-path SQL fix, no re-index needed — so
  `browse_tree`, the web tree's first load, and `project_overview` answer "what is this project?"
  out of the box. As a side effect, `read_file` / file-preview path-confinement is tightened: files
  are confined to the actually-indexed project, not its broader filesystem parent.

### Changed

- **Sharper answers by default.** Retrieval now reranks by default (`[retrieval] rerank = true`,
  `"llm"` backend — reuses the already-loaded generation model, no download, fails open), retrieves
  a wider candidate pool (`top_k` 8 → 12), and packs more context into synthesis (`context_budget`
  4000 → 8000 chars), so answers cite concrete specifics. Set `rerank = false` to opt out. Code-intent
  questions ("which function implements…") bias MMR toward relevance so the implementing file's own
  chunks survive the diversity pass.

### Documentation

- **README leads with the roll-up.** A new *How the context builds* section + a committed diagram
  (`docs/assets/rollup-tree.svg`) show per-file → per-folder → whole-project synthesis and the
  L0 / L1 / L2 tiers. Added an `indexa summarize` data-flow to `docs/architecture.md`, a hierarchical
  summarization & roll-up section to `docs/methodology.md`, and framed the persistent roll-up as the
  competitive moat in `docs/COMPETITIVE.md`.

## [0.43.1] — 2026-06-16

"Sharper retrieval": a local DeBERTa-v2 cross-encoder reranker joins the LLM reranker, and agents
can now explicitly opt into reranking per query via the MCP `ask` tool. (The v0.43.0 tag failed to
build for Linux ARM64 and never produced a release; v0.43.1 is the first published v0.43 build.)

### Added

- **Candle cross-encoder reranker.** Set `[retrieval] rerank_backend = "cross-encoder"` to use
  `mixedbread-ai/mxbai-rerank-xsmall-v1` (Apache-2.0, ~85 MB, DeBERTa-v2 xsmall) for pointwise
  (query, doc) scoring instead of the LLM listwise reranker. Pure-Rust candle inference — no
  onnxruntime, no native dylib, safe for macOS notarized builds. Model downloaded from HuggingFace
  on first use and cached in `~/.cache/huggingface/hub/`. The model initialises once per process
  (mmap-backed; OS page-cache keeps it warm). Falls back to the LLM reranker on any load error.
- **`rerank` + `rerank_backend` on MCP `ask` tool.** Agents can now explicitly enable reranking
  (`rerank: true`) and choose the backend (`rerank_backend: "llm" | "cross-encoder"`) per call,
  rather than inheriting the server default. Both params default to the server config when omitted.
- **`rerank_backend` config key.** `[retrieval] rerank_backend = "llm"` (default, listwise LLM)
  or `"cross-encoder"` (candle DeBERTa-v2). Works with all surfaces: CLI `ask`, web, MCP.

### Fixed

- **Linux ARM64 release build.** `hf-hub` now uses `ureq` + rustls (`features = ["ureq"]` on
  hf-hub 0.5, ureq 3's default rustls + ring backend) instead of the v0.43.0 native-tls path, which
  pulled `openssl-sys` and failed to cross-compile to `aarch64-unknown-linux-gnu` — the failure that
  blocked the v0.43.0 release. The tree is now openssl-free, matching the existing reqwest/rustls
  invariant. Verified with a real ARM64-Linux cross-build.

## [0.42.0] — 2026-06-16

"Fast, legible & visible": re-indexing is dramatically faster (skips unchanged chunks), retrieval
is more diverse (MMR), three new MCP tools surface what the engine already knew, and the product
finally shows you what it can do.

### Added

- **Embedding cache (content-hash per-chunk).** Re-indexing now skips unchanged chunks: each chunk
  gets a SHA-256 of its raw text; on subsequent `deep` / `index` runs, only chunks whose text
  changed are sent to the embedder. The first re-index after any edit is now proportional to
  *what changed*, not to the size of the whole file. Existing databases upgrade transparently
  (new `content_hash` column, nullable for legacy rows).
- **MMR diversity in retrieval.** Context packing now applies Maximal Marginal Relevance to
  re-score candidates before budget fill, penalising near-duplicate chunks (slide footers, licence
  blocks, repeated boilerplate). Tune with `[retrieval] mmr_lambda` (0 = max diversity, 1 = off;
  default 0.5). Never drops a hit — only reorders.
- **Three new MCP tools (now 45 total):**
  - `project_overview` — synthesise a plain-language summary of the whole indexed project (or a
    scoped subtree) in one call; much faster than `ask` for "what is this project about?".
  - `explain_retrieval` — return the full retrieval trace for any question (sparse/dense/fused
    stages, top-k scores); use it to understand or debug why `ask` returned specific sources.
  - `inspect` — return all indexed facts about a path (kind, size, chunks, language, summary,
    model, category, weight, code-graph edges); the same data as the web "Indexed facts" panel.
- **`indexa describe` whole-project mode.** Running `indexa describe` with no path now prints the
  project overview instead of requiring a specific file path.
- **Auto-preflight for `indexa index` / `deep`.** When Ollama is the provider and it isn't running
  or a required model isn't pulled, the command now prints an actionable hint ("Start Ollama" /
  "run: ollama pull X") before any work begins, instead of failing mid-pipeline with a raw error.
- **Plain-language UX polish.** "Why these sources?" trace gets a "How Indexa found these files"
  caption; graph centrality tooltip glosses "how many files depend on it"; the staleness health
  banner now has a one-click "Re-index now" button; the Ask welcome and onboarding copy surfaces
  project-level questions and document/presentation indexing.
- **Correct first-step hints.** CLI "no index found" messages now recommend `indexa index <path>`
  (the one-shot pipeline) instead of the power-user `scan`/`deep` stages.
- **Shared text utility.** `indexa_core::text::truncate_chars` / `snippet` unify three previously
  inconsistent char-boundary truncation idioms across the codebase.

### Changed

- **Simplified web contextual-retrieval path.** The web deep-scan blurb loop now calls the same
  `contextual_embed_texts` helper as the CLI (killed the last prompt-drift risk between paths).
- **Deduplicated ollama.rs prompt builders.** `describe` / `describe_stream` and `summarize_dir` /
  `summarize_dir_stream` now share a single private prompt-building function each (previously the
  prompt strings were duplicated between the stream and buffered variants).
- **Removed dead `micro_benchmark` config field.** The `[resource] micro_benchmark` field was
  declared and parsed but never read; its promised behaviour was never implemented. Removed.
- **Deduplicated JS escape helpers.** Four `escapeHtml`-equivalent functions (`escW`, `escI`,
  `escG`, `esc`) scattered across the web UI's JS files were consolidated into the single canonical
  `escapeHtml` defined in `08-util-palette-init.js`.

## [0.41.0] — 2026-06-16

"Understand the whole project": Indexa now makes sense of a real work directory — presentations,
documents, spreadsheets, and code — and can answer "what is this project about?" from the project's
own structure rather than from scattered file excerpts.

### Added

- **Presentation parsing (`.pptx`/`.ppsx`).** PowerPoint files are fully indexed for the first
  time — slide text and speaker notes extracted per slide, sorted numerically (slide 10 after slide
  9), with one searchable chunk per slide. `.ppt` (legacy binary) now stores a quiet fallback stub
  instead of counting as a parse error.
- **Richer Word document parsing.** `.docx` extraction now includes headers, footers, footnotes,
  and endnotes in addition to the main body — so a document's full text is indexed, not just
  its paragraphs.
- **Whole-project synthesis.** Broad questions — "what is this project about?", "main themes",
  "high-level overview", "summarize the project" — now draw on Indexa's directory roll-up
  summaries (always generated, never surfaced in answers before). The answer opens with a
  PROJECT OVERVIEW block: the root directory's summary plus top child-directory one-liners.
  Specific questions keep the existing chunk-citation behaviour unchanged.
- **Contextual Retrieval (`--contextual`).** Anthropic's Contextual Retrieval technique is now
  available on the CLI path. Pass `--contextual` to `indexa deep` or `indexa index` to generate
  a 1–2 sentence situating blurb per chunk before embedding — reduces retrieval failures by ~35%
  at the cost of one extra LLM call per chunk (default: off; or set
  `[describer] contextual_retrieval = true`). The web path already supported this; CLI and web
  paths now share a single prompt (no drift).

### Changed

- **549 tests** (up from 520). New tests cover PPTX slide ordering, speaker notes, fallback on
  corrupt zips, broad-intent detection, project-overview budget, contextual blurb generation,
  cancellation, and all CLI flag parsing additions.

## [0.40.0] — 2026-06-15

"Readable & quiet": the in-app update window now renders the changelog as formatted text, and
the review inbox stops asking about files that merely share a topic.

### Fixed

- **The "What's new" window no longer shows raw markdown.** Headings, **bold** text, bullet
  lists, and `inline code` now render properly instead of showing `**`, `###`, and `-` as
  literal characters. The formatter handles the hard-wrapped CHANGELOG style so bullet
  continuations flow as a single item, not a broken list.
- **The Review inbox no longer flags unrelated files as duplicates.** Near-duplicate detection
  (similarity ≥ 95%) now requires all cluster members to share the same filename — so two
  different files that happen to cover similar topics (e.g. `summarize.rs` and `jobs_exec.rs`)
  no longer produce a "which is canonical?" question that has no useful answer. Exact-content
  duplicates (byte-identical regardless of name) still always ask. Existing false-positive
  questions are cleared automatically on the next `indexa prune`.

## [0.39.0] — 2026-06-15

"Trustworthy & current": a quieter review inbox, code answers for code questions, and an
end to silently-stale context.

### Fixed / Changed

- **The Review inbox no longer floods you with unanswerable questions.** Duplicate detection now
  skips near-identical **assets** (icon sets, screenshots, fonts) and generated/vendored trees — it
  only asks about redundant **source/text** you could actually consolidate. The "which definition is
  authoritative?" (symbol-ambiguity) detector is now **off by default**, and when enabled it skips
  universal idioms (`new`, `default`, `parse`, `build`, …) and symbols defined in many files — cases
  that have no answer on an idiomatic codebase. Existing low-value questions are cleared automatically
  on the next index or `indexa prune`.
- **Code questions get code answers.** Retrieval now lifts the implementing source file above prose
  docs when you ask an implementation question ("which function does X", or you name a `snake_case`
  symbol) — so "how does X work?" stops returning only the README/CHANGELOG.
- **Your CLI tracks the app.** When the desktop app self-updates it now refreshes the matching `indexa`
  CLI in place — fixing the silent version skew where the app moved ahead while your terminal `indexa`
  (and the MCP server that runs it) stayed versions behind and served stale answers.

### Added

- **Staleness and version are now visible.** `GET /api/health` plus a web banner warn when the index is
  stale (newest content older than a week); the MCP `get_stats` tool now reports the running server
  version and index age, so an AI agent can tell when it's talking to a stale binary or index instead of
  trusting it blindly.

### Notes

- Background auto-watch (live re-indexing of changed files) and a `doctor` version-skew section are the
  next step; for now the staleness banner + `get_stats` make a stale index visible so you can re-index
  or start Watch.

## [0.38.0] — 2026-06-14

"Safe": the memory watchdog now sees the vision models too.

### Added / Fixed

- **Image/video captioning is counted by the memory watchdog.** Captioning runs a vision model
  **alongside** the summary models, so its memory adds up. The watchdog now knows the footprint of
  common vision models (`llama3.2-vision`, `moondream`) and, when you enable captioning, checks the
  **combined** peak against your budget. If it won't fit, you get an honest warning with a lighter
  model suggestion (e.g. `moondream`) — captioning is still saved (you own your machine), just no
  longer a silent freeze risk. An unknown caption model is flagged as un-sizable rather than counted
  as zero. (Audio transcription is excluded — it runs an external `whisper-cli` process, not an Ollama
  model.) The old "Not yet counted by the memory watchdog" notes are gone.

## [0.37.0] — 2026-06-14

"Durable": your view survives a reload, a bookmark, and a relaunch.

### Added

- **Deep-linkable URL state (web).** The active tab, the selected file, and your last Ask question are
  now encoded in the page URL (`#tab=…&path=…&q=…`), so a view is **bookmarkable and shareable** and is
  **restored on reload** — instead of always booting to a blank Context view. Restoring a question types
  it back into the box but never auto-runs it; restoring a path fetches exactly one summary (no request
  storms). Back/Forward navigation works. Local file paths in the URL only resolve on your own machine.
- **Desktop window state persists across launches.** The app now remembers its **size and position**
  when you quit and relaunch (via the first-party `tauri-plugin-window-state`); the configured
  width/height become first-launch defaults, and the minimum-size clamp keeps a restored window
  on-screen.

## [0.36.0] — 2026-06-14

"See the graph": the call graph becomes a navigable knowledge map you can explore.

### Added

- **Navigable knowledge graph in the Map tab.** The Graph view is now interactive:
  - **Click any file (or press Enter)** to focus it — its callers and callees light up,
    everything else dims, and a breadcrumb appears.
  - **Expand neighbors** re-fetches just that file's connections (1 hop, then 2), so a
    hub's real neighbors are never lost to display limits — and **Show all in scope**
    returns to the full view.
  - **Nodes are sized by how central a file is** (weighted PageRank) and **edges are
    styled by relation** — solid for clear references, dotted for approximate name-only
    matches.
  - A **legend** and a plain-language **"What is this?"** explainer make it readable for a
    general audience, and the approximate (name-only) caveat is surfaced honestly whenever
    such links are shown.
- `GET /api/graph` gained optional read-only `focus`/`depth` query parameters that return a
  file's N-hop neighborhood (server-side filtering of the already-scoped graph; no schema
  change, no new dependency).

## [0.35.0] — 2026-06-14

"Legible retrieval": see *why* an answer cited what it did, and what's indexed for any path.

### Added

- **"Why these sources?" on every answer.** Each Ask answer now has an expander that shows the
  retrieval trace — the sparse (keyword), dense (semantic), and fused (RRF) stages with each hit's
  rank and score — so you can see how a source surfaced, not just that it did. (The web equivalent
  of `indexa ask --explain`; computed on demand via `POST /api/ask/explain`.)
- **"Indexed facts" under every summary.** A collapsible panel showing exactly what Indexa stored
  for the selected path: kind, size, last-modified, chunk count + language, whether a summary exists
  (and which model), classification, importance weight, and code-graph edge counts — with a note
  that it's a derived cache, re-derivable by re-indexing, and your files are never modified. (The web
  equivalent of `indexa inspect`; `GET /api/inspect`.)

## [0.34.0] — 2026-06-14

A real update window, and a file preview beside every summary.

### Added

- **An in-app update window.** "Check for Updates…" no longer pops a cramped system dialog. When an
  update is found, Indexa shows a proper window — a white card with the **full, scrollable
  changelog** and **Install & Relaunch** / **Later** — then the live progress bar, then restart.
  The whole flow is in-app now, like a normal app's updater.
- **File preview beside the summary.** Selecting a file in the Context tab now shows its **actual
  contents** in a pane next to the summary, with lightweight syntax highlighting (a built-in
  tokenizer — no third-party library), line numbers, and a binary/large-file notice. Toggle it with
  the **Preview** button (your choice is remembered). Reads are confined to your indexed folders and
  capped at 40 KB.

### Changed

- The desktop updater is fully in-app: the macOS confirmation dialog was removed in favor of the new
  window, and a double-trigger (tray + menu) can no longer start two downloads.

## [0.33.0] — 2026-06-14

"Trust & position": see exactly what's indexed, and a clearer story about why retrieval beats packing.

### Added

- **`indexa inspect <path>`** — a plain-text "what's indexed here" view for any path: the scan entry
  (kind/size/modified), the indexed chunks (count + first symbols/headings), whether a summary
  exists, the classification, the resolved importance weight, and the code-graph relationships
  (imports/defines/calls). It ends by noting that **the index is a derived cache over your real
  files — every field is re-derivable by re-indexing, and your source files are never modified**, so
  the index is legible rather than a black box.

### Changed

- **Sharper positioning** (`docs/COMPETITIVE.md`): the wedge vs whole-repo packers (Repomix / gitingest
  / code2prompt) is now stated with the concrete token reality — a real repo packs to tens of millions
  of tokens — and points at v0.31's `--signatures` / `--token-budget` / on-export secret-scan as the
  "if you must pack, pack smart" answer. **Retrieve the slice; don't pack the repo.**

## [0.32.0] — 2026-06-14

"Reach": pull a few remote sources into a Context Pack — opt-in and local-first.

### Added

- **`indexa pack add-url <pack> <url>`** — fetch a **GitHub issue/PR** (via the public API, already
  Markdown — title, state, body, and comments) or **any web page** (HTML → Markdown), and cache it
  as a local file the pack can index, search, and export like any other. Re-fetching the same URL
  overwrites in place. Optional `--label` names the cached file.
- **Opt-in + local-first.** Fetching reaches the network, so it's **off by default** — enable it
  with `[sources] enabled = true` in config.toml, or `INDEXA_REMOTE_FETCH_ALLOW=1` for one run.
  Honors `GITHUB_TOKEN` for higher GitHub rate limits. The fetched content lands as a plain local
  file (under the data dir); nothing is sent anywhere. `<script>`/`<style>` blocks are stripped
  before conversion so a page's CSS/JS doesn't pollute the context.

### Notes

Scope is deliberately narrow (GitHub + generic web). arXiv/YouTube and other site-specific scrapers
belong in optional plugins, not core — they break often. Saved pack "recipes" are deferred to a
later release.

## [0.31.0] — 2026-06-14

"Exports that fit": smarter, safer context exports — and answers can prefer fresh files.

### Added

- **Code-skeleton exports.** `indexa export --signatures` (and `pack export --signatures`, MCP
  `export_pack signatures=true`, web `?signatures=1`) emit each symbol's signature + leading
  docstring with bodies elided — hand an AI tool your code's *structure* at a fraction of the
  tokens, instead of either full files or prose summaries. Heuristic and line-based; works after
  `deep`, even without summaries.
- **Token-budget guard.** `export --token-budget N` warns when an export exceeds ~N tokens
  (≈4 chars/token); add `--strict-budget` to fail with a non-zero exit (handy in CI/agent loops).
- **Secret scanning on export.** Every export (CLI, MCP, web) is now scanned for obvious
  credentials — AWS keys, GitHub/Slack/Google/OpenAI tokens, private-key blocks, `key = "…"`
  assignments — and they're redacted before the content leaves your machine. Opt out per-run with
  `--no-redact`. A safety net, not a guarantee.
- **Clipboard + hygiene flags.** `export --clipboard` copies the result straight to the OS
  clipboard (via the platform's native tool — no extra dependency); `--strip-comments` drops leading
  doc-comments from a `--signatures` export.
- **Recency-aware retrieval (opt-in).** Set `[retrieval] recency_boost = true` to bias answers
  toward recently-modified files — the positive twin of the archive down-weighting from v0.29. Uses
  file modification time (not git); window configurable via `recency_days` (default 90).

### Why

Tools that pack a whole repo into one file routinely blow past context limits (tens of millions of
tokens). Indexa already serves a *retrieved slice*; these changes make the exported slices smaller
(signatures), safer (secret-scan), and easier to keep within a model's window (token budget).

## [0.30.0] — 2026-06-14

A small, focused release: you can now watch updates download.

### Added

- **A live download progress bar for updates.** "Check for Updates…" still shows the new version and
  what changed, but once you confirm, an in-app bar now fills as the new version downloads, switches
  to "Installing…", and then the app restarts — so you can see it working instead of waiting on a
  silent dialog. The **"Install command-line tool"** action shows the same live bar.

### Changed

- **Clearer command-line-tool install message.** A desktop app can't see your terminal's `PATH`, so
  instead of wrongly claiming a folder "isn't on your PATH," it now says to add the folder *if*
  `indexa` isn't found in a new terminal.

## [0.29.0] — 2026-06-14

"Trustworthy & legible": answers you can trust, a Map that keeps up, a sidebar you can read, and
updates that work like a normal app.

### Fixed

- **Answers stop citing archived, out-of-date docs.** Asking about the repo could surface content
  from an `archive/` folder and confidently state a version that hasn't shipped in years. Retrieval
  now **automatically down-weights** files under historical path segments (`archive`, `archived`,
  `historical`, `deprecated`, `old`) so current sources win — while the archived files stay
  **findable** if you explicitly scope a question into them. Nothing is deleted from your index.
- **Answers no longer drift into invented follow-up questions.** The model sometimes continued the
  context as a fake transcript ("QUESTION: … ANSWER: …") instead of answering what you asked. The
  prompt now instructs it to answer only your question and prefer current over archived sources, and
  any invented `QUESTION:`/`ANSWER:` continuation is trimmed defensively.
- **The Map turns green the moment indexing finishes.** After a successful re-index the Map (and its
  graph + tables) could stay stuck on the old orange "in progress" view until you reloaded. Finishing
  a job now refreshes the Map automatically.

### Added

- **Plain-language help throughout.** A "What is this?" explainer on the Map and tooltips across the
  UI define the jargon in everyday terms — *chunks* ("the small searchable pieces your files are split
  into"), *summaries*, *coverage*, and what green / orange / grey mean — because the audience is
  everyone, not just engineers.
- **A resizable, readable sidebar.** Drag the divider to widen the file tree (your width is
  remembered), and the row-action buttons now tuck away until you hover a row, so long folder names
  are no longer hidden behind them.
- **Updates that explain themselves.** "Check for Updates…" now shows the new version **and what
  changed** (the release notes), asks once, then downloads and restarts into the new version — like a
  normal app, instead of a bare "an update is available." Release notes are sourced from the
  changelog automatically.
- **One-click command-line tool install.** A new **"Install command-line tool"** item in the app and
  tray menus downloads the matching `indexa` CLI for this release and puts it on your `PATH`, so your
  terminal `indexa` stays in sync with the desktop app.

## [0.28.2] — 2026-06-14

A hygiene patch: the summary queue no longer fills with dead rows, and `prune` tells the truth.

### Fixed

- **The queue no longer reports a backlog it can't work.** Build-artifact / deleted-file paths with
  no `entries` row used to sit `pending` forever (one index showed "900 pending" where ~685 were dead
  rows), and the worker could even waste a model call summarizing a `.git/` file. Now the drain
  **deletes** a claimed row whose path is no longer a live entry instead of summarizing it, so the
  queue self-cleans on the next run; `status` (and the engine bar) count only entry-backed `pending`
  work and surface the rest as a `stale` hint ("N stale → run `indexa prune`").
- **`indexa prune` now reports the queue and classification rows it removes** (it already deleted them;
  it just under-reported — only chunks + summaries). On a real index this surfaced 685 dead queue rows
  and 9,091 orphan chunks that prune had been silently clearing.

### Changed

- **The summarize-enqueue path skips non-entry paths** (a watch event under a skipped build dir, say),
  so the queue can't re-accumulate un-processable rows. Bypassed for an entry-less
  `deep`/`summarize`-without-`scan` index (entries remain optional by design).

## [0.28.1] — 2026-06-13

A correctness patch: stop falsely reporting that there's no RAM to run a model.

### Fixed

- **Memory budget no longer counts the macOS compressor as "used."** On a busy Mac, Indexa could
  report a tiny budget and refuse to load a model ("too much RAM used") while macOS itself showed
  plenty free and ran the model fine. The budget was computed from `total − used_memory()`, and
  sysinfo 0.39's `used_memory()` on macOS *includes* the compressor (compressed memory, often 10+ GB).
  It now uses the OS's own **available-memory** figure (active + inactive + free — what
  `memory_pressure` reflects), which is the basis for the model-fit check, the engine bar, the
  watchdog, and `indexa doctor`. Measured on a 36 GB machine: the reported budget went from ~0.5 GB
  to ~10.5 GB, and the local model loads and answers as expected.
- **Linux desktop build.** The Dock-reactivation handler used a macOS-only Tauri event
  (`RunEvent::Reopen`) without a platform guard, breaking the (experimental) Linux desktop build; it's
  now `#[cfg(target_os = "macos")]`-gated.

### Added

- **`indexa doctor --apply-ollama-env`** — opt-in: applies the recommended Ollama server settings
  (`OLLAMA_KEEP_ALIVE=30s`, `OLLAMA_MAX_LOADED_MODELS=1`, `OLLAMA_NUM_PARALLEL=1`) via `launchctl
  setenv` on macOS (prints the `export` lines elsewhere), so models unload promptly and don't stack.

## [0.28.0] — 2026-06-13

"Better in every sense": one broad polish release — discoverable desktop updates, a self-healing
index, a token-savings dashboard, a responsive + keyboard-navigable web UI, and CLI/MCP ergonomics.

### Added

- **Token-savings "Impact" dashboard.** Settings → Impact shows the tokens Indexa saved your AI tools
  this week and a per-tool breakdown (`ask` / `search` / `get_summary` / `read_file` / …), with the
  honest ≈4 bytes/token caveat. New `GET /api/impact`; `indexa status --json` gains a per-tool
  `by_tool` array.
- **Discoverable desktop updates.** A native macOS **app menu** (Indexa → About · Check for Updates… ·
  Quit ⌘Q; Edit copy/paste/select-all; Window) — "Check for Updates…" was previously reachable only
  from the tray icon. Launch now *checks* for an update without silently downloading it, so reopening
  the app no longer forces a surprise restart; clicking the Dock icon re-shows a hidden window.
- **`indexa completion <bash|zsh|fish|powershell|elvish>`** — generated from the live CLI definition.
- **`indexa mcp install` auto-detects** installed clients (claude-code / claude-desktop / cursor /
  vscode) when run with no `--client`, and configures each one found.
- **Three new MCP tools (39 → 42):** `query_config` (effective config, never secrets),
  `list_files_by_category` (classification category → files), `get_chunk_context` (a file's indexed
  chunks, or the neighbors of a search hit). Plus `offset` pagination on `list_open_decisions`.
- **Persistent coverage legend** (● built · ◐ partial · ○ none · ✗ failed) under the sidebar header —
  the glyphs were tooltip-only before.
- First-run "next steps" after a build now offers **Export** alongside Ask and Browse.

### Changed

- **The index self-heals.** A rescan now auto-prunes the orphaned chunks/summaries left behind when
  build artifacts are removed — no manual `indexa prune` needed — and the default skip rules guard
  more build/cache directories (`build` / `dist` / `vendor` / `Pods` next to a manifest).
- **Mobile / responsive web UI.** The CSS had essentially no breakpoints; now the sidebar collapses
  into a slide-out drawer (hamburger + scrim) at ≤1024px, and the workspace stacks with 44px tap
  targets at ≤768px.
- **Keyboard navigation + accessibility.** Arrow-key navigation over the folder tree (WAI-ARIA tree
  pattern, roving tabindex); the code-graph nodes are focusable with relationship `aria-label`s. The
  long Settings drawer is now a collapsible accordion (first two sections open). A dark-theme contrast
  audit confirmed every text-on-surface pair already clears WCAG AA — no token change needed.
- **Richer `--help`** with examples on `ask` and `classify`; the MCP tool count in README / CLAUDE.md /
  docs now reads **42** (a build-time guard keeps it honest).

### Fixed

- The desktop "Check for Updates…" command was effectively hidden (tray-menu only) and the on-launch
  auto-download produced a "restart to update" prompt the next time the app opened — both addressed by
  the native menu + check-then-ask flow above.

### Internal

- Web-handler tests (ask scope/agentic/empty, export, stats, review batch, the new `/api/impact`),
  parser error-case tests (malformed PDF/EPUB/media → graceful stub, size cap), and a **macOS
  desktop-build CI job** on PRs (the Tauri crate is excluded from `cargo --workspace`, so breakage
  used to surface only at release).

## [0.27.0] — 2026-06-13

"Context that answers": make Ask actually answer about what you're looking at.

Selecting `CLAUDE.md` and asking *"what is this file?"* used to return PNG **icon** files and
*"the context only lists filenames and sizes"* — because Ask searched the whole index with no idea
which file you had open, and content-free image placeholders out-ranked real text. Three fixes turn
that around, all working on your existing index with no re-index.

### Added

- **File-aware Ask.** Selecting a file or folder now auto-scopes Ask to it, shown as a removable
  **"Asking about: &lt;name&gt; ✕"** chip (clear it for a whole-index question). The Context summary
  gains an **"💬 Ask about this file"** button that bridges straight into the scoped Ask — present
  even before a file is summarized, since scoped answers work on its raw content. When a single-file
  scope returns little, Ask offers to **broaden to the folder** rather than silently going global.
  (`scope` rides the request the same way `indexa ask --scope` and MCP `ask {scope}` already do.)
- **"Context not built yet" banner.** When an index is embedded but not yet summarized, a dismissible
  banner explains answers are falling back to raw chunks and offers a one-click **Build context** —
  instead of silently returning thin results. Auto-hides once summaries exist.

### Changed

- **Content-free image/binary stub chunks are excluded from retrieval.** Placeholders like
  `File: logo.png` (emitted for images without captions) no longer surface as answer sources or crowd
  out real content — filtered in the search SQL and guarded again at synthesis. Fixes existing indexes.
- **The app opens on your Context, not a blank Ask box.** A returning user lands on the file tree +
  summary (Ask is one click away), so there's always something to orient to.
- **Image captioning defaults to gemma3** (the Google multimodal model already pulled for summaries)
  instead of a separate ~8 GB vision model — captioning works out of the box when you enable it, with
  no extra download and within the existing memory budget. Set `[parsers.image] model` to override.
- **Plainer labels.** "Build deep context" → **"Index for search"**; the Context welcome now says
  **"Select a file or folder to see what it is."** Sidebar row actions (scan / index / summarize /
  remove) are revealed on hover, keyboard focus, **and** when a row is selected — no longer
  hover-only — and are keyboard-reachable.

## [0.26.0] — 2026-06-13

"Honest memory": tell the truth about RAM, and finish the loose ends.

The engine bar used to read like a generic system monitor — "most of your RAM is used" — which on
macOS is always true (the OS keeps memory resident as reclaimable cache) and told you nothing about
whether Indexa could load another model. It now reports the number the resource engine actually
reasons about: how much room there is for a new model above the keep-free band. And the one piece of
memory Indexa genuinely owns — its resident Ollama models — now has a button to release it.

### Added

- **Engine bar "free for a new model" memory readout.** The bar shows `used · free` where *free* is
  the model **budget** (`total − used − headroom`), not OS-free RAM, with a tooltip that explains
  *used* excludes reclaimable cache and *free* is room above the keep-free band. Pressure now reads
  **memory ok / tight / low**, derived from that budget — the old swap-percentage wording (which was
  misleading on a healthy machine) is gone from the engine bar and the warnings panel. See the new
  *"What the engine bar's memory numbers mean"* section in `docs/methodology.md`.
- **"Free models" button** (`POST /api/engine/release`). Unloads Indexa's **own** loaded local
  models (Ollama `keep_alive=0` eviction) on demand — explicitly **not** a system purge; it cannot
  touch other processes' memory, and the RAM frees as Ollama evicts. No-op and safe for cloud
  providers.
- **Token-savings widget** in the engine bar — "~N tok/wk" with a tooltip showing the served-vs-
  whole-file basis (`≈4 bytes/token, estimated`). Hidden until there's a week of usage to report.
- **Web batch-answer for the review inbox.** A "Batch answer…" control answers every open question
  of a type under a folder at once (blank = all folders), mirroring the CLI's
  `review answer --type … --under … --choose …`. Confirms before applying; only batch-safe answers
  per type are offered (the shared `decisions::batch_answer_refusal` guard is now the single source
  of truth for both CLI and web).

### Changed

- **`indexa related` and the web Map graph now show resolution tiers.** `related` gained a **Tier**
  column (same-file / import / same-dir / bare) in both the table and `--json`; the Map graph styles
  scoped edges solid and bare-name edges dashed/muted, and reports the bare-name caveat only on the
  bare remainder. In `strict` mode the graph now says *"strict (bare-name dropped)"* rather than
  claiming *"all scope-resolved"* — bare edges were filtered out, not resolved. (Completes the v0.25
  scoped-resolution surfacing.)

## [0.25.1] — 2026-06-13

A critical desktop-updater fix. The macOS desktop app's embedded **web** "Update now" button
(Settings → Software Update) ran the CLI's *binary* self-replace against its own `.app` bundle —
downloading the headless `indexa-<arch>-apple-darwin` CLI binary, swapping it over the GUI Mach-O,
and ad-hoc re-signing it. That stripped the Developer-ID signature + notarization, leaving a
quarantined ad-hoc bundle that Gatekeeper refuses to launch (the app showed *"Updated to v… —
relaunching…"* and never came back). The Tauri menu-bar updater was never affected.

### Fixed

- **The desktop app no longer exposes a binary self-replace updater.** It stops setting
  `INDEXA_WEB_ALLOW_UPDATE`, so the web "Update now" button is gone in desktop mode; updates flow
  only through the menu-bar **"Check for Updates…"** (Tauri's notarized-`.app` updater).
- **`indexa update` / `crates/update` refuses to self-replace inside a macOS `.app` bundle** (or
  when `INDEXA_DESKTOP=1`) — a hard guard that fails before any download, so no caller can corrupt
  a bundle this way again.
- **`POST /api/update/apply` refuses in desktop mode** (HTTP 403, points to the menu-bar updater),
  and `GET /api/update/check` now returns a `desktop` flag so the web UI hides the button.
- **The desktop's post-update ad-hoc re-sign now fails closed** — it only re-signs a bundle it can
  positively confirm is ad-hoc/unsigned, never a Developer-ID/notarized one.
- **CI asserts the desktop bundle is Developer-ID signed, notarized, and stapled** on every signed
  release (an un-stapled bundle would fail the updater's offline launch).

> **If your desktop app is already broken** (won't open after clicking the web "Update now"):
> reinstall from the notarized DMG — your index data in `~/Library/Application Support/dev.indexa.Indexa/`
> is untouched. From a working v0.25.0+, updating to v0.25.1 via the **menu-bar** "Check for
> Updates…" is safe; do not use the web button until you're on v0.25.1 (where it's removed).

## [0.25.0] — 2026-06-11

"Deep Accuracy": earn back the asterisks.

### Added

- **Scoped call resolution.** The D2 call graph resolves each call through evidence tiers —
  **same-file** (an intra-file helper named like a popular symbol no longer fans out repo-wide),
  **import-linked** (relative JS/TS imports, Rust `crate::`/`super::` paths, dotted Python
  modules), **same-dir** (proximity), then labeled **bare-name** fallback — at query time, on
  existing indexes, no re-index needed. `who_calls` groups callers by tier; `code_graph`,
  `blast_radius`, `indexa graph`, and `related_files` report scoped vs bare counts, and the
  bare-name caveat now applies only to the bare remainder. `strict` drops the bare tier entirely.
  Heuristic import-string matching, not semantic analysis — what does and doesn't resolve is
  tabled in [methodology](docs/methodology.md). On the test fixture: 11 bare edges → 6 scoped,
  zero true edges lost.
- **Decision Ledger phase 3.** Three new question types: **summary drift** (a regeneration of
  unchanged content that disagrees with the old summary — keep new or restore old, both abstracts
  quoted), **language fallback** (files whose chunks lost language detection), and **symbol
  ambiguity** ("which definition of `parse` is authoritative?") — answering the last one now
  actually narrows `who_calls`/`blast_radius` to the pinned definition. The web review drawer
  gains **time-travel**: per-question history chains with one-click *restore this answer*
  (shared `revert_decision` core with the CLI).
- **Experimental Linux desktop build** — AppImage + .deb artifacts on releases (unsigned, no
  auto-update yet; the job cannot block the CLI release).
- `indexa status --deep`-era docs caught up: ROADMAP records today's five releases; USAGE.md
  explains why `report` (ask digest) and `insights` (index analytics) both exist.

## [0.24.0] — 2026-06-11

"Always Current": the index never lies about freshness.

### Added

- **Incremental re-summarize.** `summaries.source_hash` is now real (full-content SHA-256 for
  files, a Merkle-style roll-up over child hashes for directories) and gates the LLM: a refresh
  skips every file whose bytes are unchanged — `indexa summarize` now reports
  *"N summaries written, M unchanged (skipped)"* — and re-rolls a directory only when its subtree
  actually changed. Stale candidates are found by an mtime pre-filter (timestamped at the START of
  each summarize run, so edits landing mid-run aren't lost) and changed files re-pend their
  ancestor roll-ups automatically. The web **Regenerate** action clears stored hashes first, so an
  explicit regenerate always re-runs the AI (model/prompt switches included). Freshness limits
  (mtime-preserving copies) are documented in
  [methodology](docs/methodology.md#freshness-limits-of-incremental-re-summarize).
- **Near-duplicate detection without the 5,000-file cap.** Above ~2,000 summarized files,
  candidate pairs come from deterministic locality-sensitive hashing with exact cosine
  verification — linear-ish in index size, no silent truncation. Disclosed as approximate
  (borderline pairs can be missed; exact-content groups stay exhaustive) in the CLI, web,
  MCP tool description, and [methodology](docs/methodology.md#near-duplicate-detection-accuracy).
- **Decision Ledger: archive questions.** Top-level folders untouched for a year become a
  question — *"~/old-project hasn't changed in 400 days — archive it?"* — where **archive** keeps
  everything indexed and searchable but down-weights it in results (reversible), and
  **keep active** asks again only after another ~3 months of inactivity. Insights gains
  **"Don't ask about this"** on duplicate clusters and stale entries: a sticky dismissal recorded
  through the same ledger (returns only if the evidence changes). `indexa prune` now also GCs
  old dismissed/expired questions.
- **Web smoke test in CI.** A zero-dependency headless-Chrome harness (scripts/web-smoke.mjs)
  boots a fixture index, drives the real UI over CDP, and fails on any console error — running on
  every PR.

## [0.23.0] — 2026-06-11

"Measure It": the pitch becomes a measurement.

### Added

- **Token-savings telemetry — the pitch, measured.** Every content-serving retrieval call (`ask`,
  `search`, `get_summary`, `read_file`, across CLI/web/MCP) now records what it served vs. the
  full on-disk size of the files behind it. `indexa status`, MCP `get_stats`, and the web header
  report: *"This week Indexa served 12.3 KB where whole-file context would have been 4.2 MB —
  roughly 1.1M tokens saved (estimated at ≈4 bytes/token)."* The counterfactual is an estimate and
  is documented as one — see the new ["What tokens saved means"](docs/methodology.md#what-tokens-saved-means)
  section. UI navigation (the sidebar path filter) deliberately records nothing.
- **Answer confidence.** `ask` now labels each answer **high / medium / low** from the retrieval
  evidence (hit count, fusion-score strength, keyword+semantic corroboration, drop-off), with the
  basis stated: `confidence: medium — 4 moderate matches`. Shown in the CLI (+ `--json` fields,
  inputs under `--explain`), the web chat, and the MCP `ask` response. A heuristic, not a
  calibrated probability — [documented](docs/methodology.md#what-retrieval-coverage-on-an-answer-means).
- **`indexa status --deep` — the index health report.** Coverage at a glance: % files chunked,
  % chunks embedded (with an explicit "dense search can't see them" callout when short),
  summary coverage, summaries older than their file, queue depth, open review questions, and
  last-indexed per root. JSON via `--json`.
- **`indexa eval` — retrieval regression harness.** Golden-questions JSON → hit rate, MRR, and
  citation precision against the same retrieval `ask` uses (LLM-free; sparse mode needs no
  embedder). `--min-hit-rate` turns it into a CI gate. This is the measuring stick future
  retrieval changes (tree-sitter call resolution) must move before they ship.
- **`indexa mcp install --client claude-code|claude-desktop|cursor|vscode`** — one-shot MCP
  registration. JSON-config clients get a safe merge (other servers untouched, `.bak` of the
  original, write-temp-then-rename, invalid JSON refused rather than clobbered); Claude Code
  delegates to `claude mcp add`. `--dry-run` previews. Bare `indexa mcp` still runs the stdio
  server, unchanged.

## [0.22.0] — 2026-06-11

"The Ledger": Indexa asks instead of guessing — and remembers your answer.

### Added

- **The Decision Ledger.** Indexa now records the judgment calls indexing wasn't confident enough
  to make alone — and asks you, instead of guessing. Uncertain folder classifications (Tier-0
  confidence in the 60–80% band) and duplicate clusters ("which copy is canonical?") become
  **questions in a review inbox**; your answers are recorded durably with provenance, applied
  immediately (classification confirmed; non-canonical copies down-weighted to 0 in search,
  reversibly), and **remembered as revision chains**: when a folder's contents later change enough
  to contradict your answer, Indexa **re-asks** — quoting what you said and when — and never
  silently overrides you. Reach it from all three surfaces:
  - **CLI** — `indexa review list / show / answer / dismiss / history / revert / scan / gc`
    (answer by option number: `indexa review answer 12 2`); batch answers with
    `--type … --under <dir> --choose …`.
  - **Web** — a review drawer (envelope icon, live count badge) where questions are cards with
    one-click answers.
  - **MCP** — 5 new tools (`list_open_decisions` / `get_decision` / `answer_decision` /
    `dismiss_decision` / `decision_history`, **39 tools** total): an agent can relay Indexa's
    questions to you mid-session and record your answer.
  Question fatigue is engineered against: confident automatic judgments stay out of the ledger,
  open questions are capped (`[review] max_open`, default 50; `max_new_per_scan`, 20), dismissal
  is sticky (a dismissed question returns only when its evidence changes), questions whose
  evidence leaves the index expire automatically, and the budget is spent on your
  highest-priority questions first (re-asks of your own answers outrank fresh suggestions).
  Everything is local — the ledger is your index learning your judgment, on your machine.
- Pre-ledger classification answers (confirm/ignore) are imported automatically as decided
  ledger revisions the first time `classify` runs, so re-asking works for them too.

### Changed

- The MCP server crate is split into family modules (retrieval / graph / packs / curation /
  insights / admin / review) behind golden contract tests — no tool behavior changed.

## [0.21.0] — 2026-06-11

"Truth & Trust": every claim the project makes — in docs, in tool output, in summary rows — is now
either true or build-breaking.

### Added

- **Saved searches everywhere.** The `saved_queries` table (CLI-only since v0.20) is now reachable
  from the web Ask bar (a recall dropdown + a one-click ☆ save) and from agents via a new
  `list_saved_queries` MCP tool (**34 tools** total).
- **Summary provenance.** Every summary row now records *how* it was made: the adapter
  (`provider`), the refinement passes actually run (`passes`), and whether a lighter model was
  auto-substituted for the configured one (`fallback`). Substrate for the upcoming decision ledger.
- **Honesty caveat in code-graph results.** `blast_radius` and `code_graph` responses (MCP) and
  `indexa graph` output now carry the bare-name-matching caveat inline, so agents reading result
  bodies see the approximation warning — not just readers of the tool docs.
- **Grouped CLI help.** `indexa --help` presents the 28 commands as five ordered families
  (Core · Manage · Analyze · Pipeline · System) and the quick-start headlines one-command
  `indexa index`.
- **docs:** a real [Troubleshooting guide](docs/TROUBLESHOOTING.md); per-client MCP setup
  (Claude Code / Claude Desktop / Cursor / VS Code) in the MCP how-to; a contributor map in
  `docs/architecture.md`; ANN opt-in recipe in USAGE.md; an illustrative token-savings worked
  example in the README.

### Fixed

- **Summary `model` column lied under auto-downgrade.** When the memory-fit pre-flight (CLI) or
  the web "ask me first" popover substituted a lighter model, the summary row still recorded the
  *configured* model. The substituted models are now recorded, with `fallback = 1`.
- Stale docs reconciled with the code: MCP tool count (29 → 34), CHANGELOG release sections for
  v0.20.x backfilled (including both maturity sprints), COMPETITIVE.md re-baselined to v0.20.1
  with a staleness header, wrong DB filename/paths in USAGE.md corrected.

### Internal

- **The doc-drift class is now CI-enforced:** a golden MCP tool list + contract calls
  (`crates/mcp/golden_tools.txt`), a test failing the build when any doc's "N tools" claim
  drifts from the code, a release gate requiring a CHANGELOG section for the tag, and an
  offline Markdown link check on docs PRs.
- HTTP retry/backoff consolidated into a new `indexa-http-util` crate (was duplicated across
  `indexa-llm` and `indexa-embed`).

## [0.20.1] — 2026-06-11

The first **working** Developer-ID-signed, notarized, universal macOS release — v0.20.0's desktop
binaries crashed at launch (see below). Coming from v0.19.0 or v0.20.0, install this one manually;
auto-update resumes from here.

### Fixed

- **Desktop app statically links libpcre2** (`PCRE2_SYS_STATIC=1` via `.cargo/config.toml`). The
  v0.20.0 binary dynamically linked Homebrew's `libpcre2` (pulled in by hyperpolyglot → pcre2 →
  pcre2-sys); the hardened runtime's library validation rejected the different-Team-ID dylib and the
  app died at `dyld` before reaching `main`. (#189)
- **Updater publishes under the default per-arch targets** (`darwin-aarch64` / `darwin-x86_64`)
  instead of a custom `darwin-universal` key, so existing installs actually find the update
  artifact. (#188)

## [0.20.0] — 2026-06-10 — **withdrawn**

> **Withdrawn:** the macOS desktop app in this release crashed at launch (dynamically linked
> Homebrew `libpcre2` rejected by hardened-runtime library validation). Every feature below shipped
> here and works; use **v0.20.1** for working binaries.

### Added

- **Agentic multi-step `ask`.** `indexa ask --agentic` (also MCP `ask` `agentic: true`, and an
  "Agentic" checkbox in the web chat) runs a bounded *plan → search → refine* loop: search, ask the
  model whether an important part of the question is still uncovered, take one focused follow-up query,
  repeat, then synthesize from the merged context. Helps on compositional questions whose pieces live
  in different files. Opt-in (`--max-steps` 1–5, default 3) and **fails open** to ordinary one-shot
  retrieval if the model won't emit the search/done actions. The web UI streams each hop as a live
  "🔍 searching" chip above the answer.
- **Weighted PageRank centrality for the code graph.** Every file in the signature graph now carries a
  centrality score; the Map "Graph" view **sizes nodes by centrality**, and `indexa graph` + the
  `code_graph` MCP tool list the most-central hub files. (Inherits the bare-name-match caveat of the
  call graph — an approximate "read these first" signal, not a dependency analysis.)
- **Universal macOS desktop build.** The desktop app ships a single `.dmg`/`.app.tar.gz` that runs
  natively on both Intel and Apple-Silicon Macs (`--target universal-apple-darwin`, published under the
  `darwin-universal` updater key).
- **Developer ID signing + notarization for the desktop app** (release pipeline wired). When the Apple
  signing secrets are present the build is Developer-ID-signed + notarized (Gatekeeper-clean, no ad-hoc
  re-sign needed); it falls back to ad-hoc signing otherwise. See `docs/signing.md`.

- **`indexa prune`** — garbage-collect orphaned index rows (chunks/summaries whose path has no
  `entries` row) left behind after a root is removed or re-pointed. `--dry-run` previews the count;
  no-ops on a deliberately entry-less index (`deep`/`summarize` without `scan`).
- **Scanner honors `.gitignore` + a config `[scan] ignore` list.** On top of the built-in skips
  (`node_modules`/`target`/`.venv`/…), `scan`/`deep` now skip files matched by the scan root's
  `.gitignore` (default on; `[scan] respect_gitignore`) and any extra gitignore-style patterns in
  `[scan] ignore` — so project-specific build/output dirs stay out of the index.

Two maturity sprints (#169–#175, #176–#184) also landed in this release:

- **`indexa snapshot`** — portable index snapshots bundling summaries + graph + weights. (#184)
- **`indexa report`** — a multi-question digest document synthesized from the index. (#183)
- **Saved searches** — `indexa saved add/list/run/rm` for named, reusable ask queries. (#182)
- **`indexa related` + dependency-cycle detection** in the code graph. (#181)
- **Insights: largest files + language breakdown** across CLI + MCP. (#180)
- **`indexa search` primitive** (hits only, no synthesis), **pack rename**, and an MCP `prune`
  tool. (#179)
- **Export: token-count estimate** + `--include-weights` / `--include-graph`. (#178)
- **Truncation marker + wider summary-boost scan** in retrieval. (#177)
- **Worker `--auto-reindex`** — refresh stale roots before draining the queue. (#175)
- **Strict resolution mode for the code graph** — a precision filter that keeps only
  unique-definition call edges. (#174)
- **Web a11y pass** — tablist arrow-keys, live regions, modal focus traps, AA contrast. (#172)
- **`--json` for `ask`/`status`, `ask --explain` retrieval trace, `doctor` Ollama probe.** (#170)

### Fixed

- **`deep` now self-heals a partially-embedded index.** A file whose chunks were stored without a
  vector (e.g. an embed failure during an Ollama outage) was treated as "current" and skipped on every
  later `deep`, staying invisible to dense search. `deep` now re-embeds a file unless *every* chunk has
  a vector — so a plain re-run fixes a broken index (no manual `rm -r` needed).
- **Repaired app-wide broken CSS design tokens.** Several rules referenced custom properties that don't
  exist (`--surface2`/`--surface3`/`--fg`) and silently computed to transparent — the Export button,
  the Map active sub-tab, breadcrumb/root-pill hovers, tooltips, and the export dropdown were broken
  (notably in light theme). Added `--surface-3` + `--accent-muted` and reconciled every reference; plus
  a subtle treemap fade-in on render.
- The web `ask` path no longer silently drops the `[retrieval] use_weights` setting.
- **Hardening:** Claude-Code adapter timeout, Ollama retry parity in the LLM client, an
  embedding-dimension guard on `deep` (#176); poison-safe job mutexes + surfaced
  previously-swallowed job errors in the web server (#169); integration tests for web handlers and
  MCP tools (#171).

## [0.19.0] — 2026-06-05

### Fixed

- **Desktop auto-updater now survives macOS 26.** After the in-app updater replaces the
  `.app` bundle, the desktop app re-signs it (`codesign --force --deep --sign -`) before
  restarting — the macOS 26 Code Signing Monitor otherwise invalidates the trust record on
  an in-place overwrite and the updated app would be killed on launch. This mirrors the
  v0.17 CLI fix and is the root cause of the desktop app lagging behind releases. Self-heals
  from this version onward.
- **`indexa rm -r <dir>` / `DELETE /api/entry` no longer remove sibling paths.** Subtree
  deletion matched a bare string prefix, so removing `/proj` also dropped `/projector/…`
  from the index. It now matches the path itself plus `<path>/…` only — siblings are spared.
  (Index-only; recoverable by re-scan, but a real correctness bug.)
- **Watcher surfaces embedding failures.** A live-watch chunk whose embedding failed was
  stored silently without a vector (degrading dense search invisibly); it now logs a warning.
- **Corrected a misleading schema/`upsert_entries` comment** that referenced FK CASCADE
  constraints which don't exist (follow-on to #155).

## [0.18.0] — 2026-06-04

### Added

- **Signature graph — interactive call-graph visualization.** The code-relationship
  graph (previously text-only over MCP) is now a visual: who-calls-whom across your files.
  - **Web UI:** a new "Graph" sub-view in the Map tab — a force-directed view of the
    file-to-file call graph (hand-rolled vanilla SVG, no libraries). Pick a scope, hover a
    node to highlight its callers/callees, see node/edge counts and a truncation banner.
  - **Store:** `Store::code_graph(prefix, max_edges)` joins `calls` edges to `defines` edges
    (file A → file B when A calls a function B defines); edge weight = shared symbol count.
    Generic names defined in >25 files (`new`, `from`, …) are excluded as noise, which also
    bounds the JOIN on a whole-disk index. Scope is directory-normalized (`/proj` does not
    match `/projector`).
  - **REST API:** `GET /api/graph?scope=<path>&limit=<n>` (runs in `spawn_blocking` on a
    fresh connection — never holds the shared store mutex).
  - **MCP:** new `code_graph` tool (29 tools total).
  - **CLI:** `indexa graph <dir> [--limit N]` prints the call-graph edge list.
  - Call edges use bare-name matching (case-sensitive, 1-hop, Rust/Python/JS/TS/Go/Java) —
    labeled honestly in the UI; see `docs/methodology.md`.

### Changed

- Docs refreshed to the current feature surface: `CLAUDE.md` gains a feature/CLI/MCP summary
  and a web-UI build note; `README.md` MCP tool count corrected (10 → 29) and graph viz added;
  `ROADMAP.md` marks the signature graph shipped.

## [0.17.0] — 2026-06-04

A maturity pass: fixes bugs found in the v0.16 audit, adds the missing test
coverage, and polishes the new-user experience.

### Fixed

- **Video captioning now works when only `parsers.video.caption` is enabled.**
  The vision-model handle was built only for image captioning, so enabling just
  video captioning silently extracted frames and captioned nothing. The handle is
  now built when either image or video captioning is on, with a loud warning if no
  vision model is available.
- **Duplicate-detection no longer blocks other requests.** `/api/insights/duplicates`
  ran its O(n²) near-duplicate scan while holding the shared store mutex, stalling
  every other API call. It now runs on a fresh, short-lived connection inside
  `spawn_blocking`. Near-duplicate detection is also capped at 5000 candidate files
  to bound the scan on whole-disk indexes.
- **`indexa` with no arguments now prints help** instead of a bare usage error.
- **`indexa status` shows the running version** (`Indexa: vX.Y.Z`) as its first line.
- **`indexa weight set` warns when a path-like target does not exist on disk** — the
  weight is still stored, but a likely typo is surfaced.
- **JS bundle: renamed the duplicated `esc()` helper** in `17-weights.js` to `escW()`
  to avoid silently overriding the identically-named helper in `16-context-packs.js`.
- **`importance_weights` boost is no longer per-hit-SQL.** `boost_with_weights` now
  pre-loads the (small) weights table into memory once per query instead of firing
  up to ~200 SQL round-trips for a typical answer.

### Added

- **Web Insights: configurable thresholds.** The Insights panel now has "older than N
  days" (stale) and "last N days" (weekly diff) inputs instead of hardcoded 365/7.
- **Tests** for all v0.16 store logic: importance weights (set/resolve/boost/recency)
  and insights (exact + near duplicates, stale, weekly diff), plus the parser
  `Registry::register()` plugin-dispatch contract.

### Changed

- `first_indexed_at` is now part of the base `entries` schema (was migration-only),
  so fresh databases skip the column-add migration entirely — eliminating a
  concurrent-open race.
- `if-addrs` moved to `[workspace.dependencies]`; removed the redundant `tempfile`
  dev-dependency in `indexa-parsers`.
- README "What's coming" updated — v0.8 / v0.10 moved to shipped; next milestones are
  the mobile companion, plugin marketplace, and graph visualization.

## [0.16.0] — 2026-06-04

### Added

- **v0.8 Importance weighting.** Per-file, per-directory, and per-category boosts
  applied multiplicatively to search RRF scores.
  - `indexa weight set/get/list/delete/suggest/apply` — full CLI surface.
  - `--auto` recency-based suggestions (files modified in last N days).
  - REST API: `GET/POST/DELETE /api/weights`, `GET /api/weights/suggest`.
  - Web UI: "Importance Weights" section in Settings drawer.
  - MCP tools: `list_weights`, `set_weight`, `delete_weight`.
  - Config: `[retrieval] use_weights = true` enables the boost in Q&A.

- **v0.10 Insights.** Analytical reports over the index.
  - `indexa insights duplicates [--exact] [--threshold]` — exact (content hash)
    or near-duplicate (embedding cosine) cluster detection.
  - `indexa insights stale [--days 365]` — directories not modified for N days.
  - `indexa insights diff [--days 7]` — what was added or modified this week.
  - REST API: `GET /api/insights/duplicates`, `/stale`, `/diff`.
  - Web UI: "Insights" section in Settings drawer (run on demand).
  - MCP tools: `insights_duplicates`, `insights_stale`, `insights_diff`.
  - DB migration: `entries.first_indexed_at` — stable discovery timestamp
    (never reset on rescan; enables "what was added this week" queries).

- **Video frame captioning (opt-in).** `[parsers.video] caption = true` samples
  frames via ffmpeg and captions each with a local Ollama vision model.
  Requires `ffmpeg` on PATH; configurable `fps_sample` (default 0.5) and
  `max_frames` (default 8). Video toggle added to the Advanced Features Settings
  UI alongside image and audio options.

- **Plugin SDK — extensible parser registry.**
  - `indexa_parsers::Registry` struct with `new()`, `register(Box<dyn Parser>)`,
    and `parse()`. Custom parsers inserted before built-ins take precedence.
  - All plugin types (`Parser`, `Chunk`, `Extracted`, `Edge`) are public stable API.
  - `crates/parsers/examples/custom_parser.rs` — minimal reference implementation.
  - Existing `parse()` / `parse_guarded()` free functions unchanged.

- **LAN serve.** `indexa serve --host 0.0.0.0` exposes the web UI on all interfaces
  for mobile or second-device access. Prints all local IPv4 addresses on startup.
  Desktop app always binds to 127.0.0.1 (no change). Config: `[serve] host`.

### Fixed

- **`upsert_entries` non-destructive upsert.** Replaced `INSERT OR REPLACE INTO
  entries` (which DELETE+INSERTs on conflict, resetting the implicit rowid and
  breaking any future FK CASCADE) with `ON CONFLICT(path) DO UPDATE SET …`.
  The row identity is now stable across rescans.

## [0.15.0] — 2026-06-04

See PR #147. MCP completeness (22 tools), pack scoped search, `indexa doctor`
integrity/queue/codesign checks, `idx_edges_from` index, CHANGELOG v0.14.0 entry.

## [0.14.0] — 2026-06-04

### Added

- **Context Packs (v0.9).** Named, cross-directory context bundles — group files from
  anywhere on your disk into a topic and export them as one self-contained XML, Markdown,
  or JSON file for any AI tool.
  - `indexa pack create "Auth" [--auto] [--yes] [--limit N]` · `add` · `remove` · `list`
    · `show` · `export` · `delete`
  - `--auto` embeds the pack name, finds semantically related summaries via
    `summary_cosine_search`, shows candidates with a confirm prompt, and falls back to
    BM25 keyword search when embeddings are unavailable.
  - **REST API** — 8 new endpoints: `GET/POST /api/packs`, `DELETE /api/packs/:name`,
    `GET/POST/DELETE /api/packs/:name/paths`, `GET /api/packs/:name/export`,
    `POST /api/packs/suggest`. Duplicate name → 409; missing pack → 404;
    unsummarised pack → 422.
  - **Web UI** — "Context Packs" section in the Settings drawer: pack list with path
    counts, create form, per-pack edit/export/delete, inline path editor with
    add/remove, XML/Markdown/JSON export download.
  - **MCP tools** — `list_packs`, `get_pack`, `export_pack` (10 → 13 tools).
  - **12 store-layer tests** covering the full CRUD surface.

## [0.13.0] — 2026-06-04

### Added

- **`indexa index` — one-shot context build.** `indexa index <path>` replaces the
  three-step pipeline (`scan` → `deep` → `summarize`) with a single command. Each phase
  prints a "Phase 1/2/3" progress header. Supports `--embed-model`, `--mode`, `--passes`.
- **Job cancel button.** A ■ Cancel button now appears in the Activity drawer job
  detail pane for running jobs. Calls `DELETE /api/jobs/:id`; disables immediately on
  click to prevent double-cancel; hides once the job transitions out of running.
- **Context Coverage Map.** The Map tab treemap now sizes cells by **chunk count** (not
  bytes) and colors them by coverage state: ● green = built, ◐ orange = in progress,
  ✗ red = failed, ○ grey = not built. A root picker prevents a large root (e.g. `/`)
  from swallowing everything into one block. The Table sub-view shows a coverage
  breakdown (built / in-progress / failed / not-built counts + % of folders covered).
- **Export toolbar button.** "Export ↓" added to the workspace toolbar (right of the
  Context / Map / Ask tab row) so the export action is always reachable without first
  opening a folder summary panel.
- **MCP `search` now does real content search.** Upgraded from a path-LIKE query
  (`store.search_paths`) to BM25 + vector hybrid retrieval (`hybrid_search`). Returns
  chunk-level results: file path, heading, 120-char snippet. Adds optional `scope`
  parameter for subtree filtering.
- **`indexa serve` enables web update button.** `INDEXA_WEB_ALLOW_UPDATE=1` is now
  set automatically in `cmd_serve()`, so the "Update now" button in the web UI works
  for CLI users — not just the desktop app.
- **Native dialogs for the macOS desktop app.** Port-conflict error and post-update
  restart confirmation now show native `osascript` alerts instead of silently logging
  to stderr (invisible when launched from Finder/Spotlight).
- **AI output toggle persists.** The "Show AI output" preference in the Activity drawer
  is stored in `localStorage` and restored on page reload.

### Fixed

- **Double menu bar icon on macOS.** `app.trayIcon` in `tauri.conf.json` auto-created
  a second tray icon alongside the one created by `TrayIconBuilder::new()` in Rust.
  Removed the config-level entry — only one icon is created now.
- **Window now hides to tray on ✕.** Clicking the window's close button now hides the
  window instead of quitting the app (standard macOS menu-bar behavior). Tray "Quit"
  still exits cleanly.
- **`INDEXA_DESKTOP` and `INDEXA_WEB_ALLOW_UPDATE` not set in the desktop app.** The
  embedded web server never received these env vars, so `POST /api/update/apply` always
  returned 403 and the `relaunch: "desktop"` path was dead. Both are now set before the
  server starts.
- **Update pipeline — three bugs fixed:**
  - `reindexAll()` called `fireJob('deep', …)` (embed only, no summaries). Now calls
    `fireJob('index', …)` (deep + summarize full pipeline).
  - "Generate summary" enqueued items without ever draining the queue (59 rows were
    stuck `pending`). Now calls the draining `fireJob('summarize', path)` path.
  - "Regenerate" was a no-op on already-summarized paths (`enqueue_subtree` uses
    `INSERT OR IGNORE` which cannot reset a `done` row). Added `requeue_subtree` that
    calls `mark_for_resummary` per item, resetting `done`/`failed` → `pending`.
- **HTTP status codes corrected.** `GET /api/summary` when no summary exists: 200 →
  404 (body unchanged for backward compat). `POST /api/models/catalog/refresh` on
  network error: 200 → 502.
- **Watch session memory leak.** Watch tasks that crashed or panicked left zombie
  entries in `state.watch_sessions`, causing the UI to show "watching" indefinitely
  with no events flowing. A watchdog task now removes the session entry on completion.
- **`setModelRole` used blocking native `confirm()`.** Replaced with the existing async
  `confirmModal()` to avoid freezing the browser event loop (which breaks headless and
  automation contexts).
- **`fireJob()` missing error handling.** Did not check `r.ok` before reading
  `d.job_id`; on a 4xx/5xx response this caused a silent runtime error. Now checks
  `r.ok` and shows an error toast on failure.
- **Toolbar Export with no folder selected.** Was opening `/api/export?path=` with an
  empty path. Now shows a "Select a folder first" toast and returns early.
- **Multiple missing `r.ok` checks.** `showSummary`, `setModelRole`, `setProvider`,
  `saveEndpoint`, `saveKey`, `clearKey`, `refreshCatalog` all now check HTTP status
  before attempting to parse the response body, and show error toasts on failure.
- **Treemap cells lacked keyboard focus indicator.** SVG cells have `tabindex=0` but
  no `:focus-visible` style. Added `stroke: var(--accent)` on focus so keyboard users
  can see which cell is focused.
- **README stale version numbers and competitor table removed.** Version pins removed
  (README is now evergreen; version info belongs in CHANGELOG). The "Why it's
  defensible" competitor comparison table replaced with a bold "The only tool of its
  kind" section.
- **Smart classification Undo now actually resets.** The "Undo" button in the Smart
  label chip previously re-posted to `/ignore` (a no-op stub). It now calls
  `POST /api/classifications/reset` which deletes the classification row entirely,
  reverting the path to "no suggestion." Re-running `indexa classify` re-surfaces the
  auto suggestion. Adds `Store::delete_classification` and the `/reset` endpoint.
- **Smart label category dropdown synced to core enum.** The `documents` option was
  offered in the web UI dropdown but has no corresponding `SemanticCategory` variant
  in the core — confirming it persisted an invalid category. Removed from the dropdown;
  valid options are now: code, media, archive, personal, work, system, other.

## [0.12.3] — 2026-06-03

### Fixed

- Version bump to verify end-to-end desktop auto-update introduced in v0.12.2.

## [0.12.2] — 2026-06-03

### Added

- **Tauri desktop app auto-update.** The desktop app now silently checks for a newer release on
  every launch and installs it automatically (download → install → restart). A new tray menu
  item "Check for Updates…" also triggers the flow on demand. Uses Tauri's own minisign keypair
  for artifact verification — no Apple Developer ID required. `release.yml` gains a new
  `desktop` job that produces `.dmg`, `.app.tar.gz`, signed `.sig`, and `latest.json` for every
  tagged release (macOS Apple Silicon first; Intel and Linux/Windows desktop in a future release).

## [0.12.1] — 2026-06-03

### Fixed

- Version bump to verify end-to-end self-update (`indexa update`) introduced in v0.12.0.

## [0.12.0] — 2026-06-03

A **visual + self-update** release: a squarified treemap for the Map view, one-click self-update from both the CLI and the web UI, D2 call-graph edges in the MCP, and the Tauri desktop app scaffold.

### Added

- **`indexa update` — self-update from the CLI.** Running `indexa update` checks GitHub Releases for a newer version, confirms with the user, and atomically replaces the running binary. Flags: `--check` (report only, exit 1 = update available); `-y` (skip prompt); `--pin v0.12.1` (install a specific release). Works on macOS/Linux/Windows with no external tools. **Note:** this is the first release to include the updater; the first hop from v0.11.0 is still a manual re-download.

- **Web UI version badge + one-click update.** The topbar now shows the installed version. When a newer release is available the badge turns blue and links to a new "Software Update" section in Settings, where you can apply the update in one click (requires `INDEXA_WEB_ALLOW_UPDATE=1`).

- **Interactive squarified treemap for the Map view.** The Map tab now shows a squarified SVG treemap of your indexed folder structure, sized proportionally by disk usage. A **Treemap | Table** toggle keeps the old category table accessible. Cells are colour-coded by top-level directory, show name + size labels, and support click-to-drill-down navigation with a breadcrumb trail and hover tooltips. No external dependencies — offline-safe, pure vanilla JS. Backed by a new `GET /api/map/treemap` endpoint that builds a depth-3 hierarchy with bottom-up subtree-size aggregation.

- **Tauri desktop app scaffold (`apps/indexa-desktop`).** A native macOS/Windows/Linux desktop wrapper that embeds the full Indexa web server directly (no subprocess), opens a WebviewWindow at `http://localhost:7620`, and adds a menu-bar tray icon with Show / Quit actions. Excluded from the Cargo workspace (`[workspace] exclude`) so CI is unaffected; build with `cargo build --manifest-path apps/indexa-desktop/Cargo.toml`. A published signed installer requires Apple Developer ID / Windows code-signing cert and a full CI matrix update — see `apps/indexa-desktop/README.md`.

- **D2 code-graph call edges + `who_calls` / `blast_radius` MCP tools.** Deep-indexing a source file now also records every function/method name it *calls* as `kind='calls'` edges (Rust, Python, JavaScript/TypeScript, Go, Java). Two new MCP tools query them: `who_calls(symbol)` returns all indexed files that call a given name (up to 100 results); `blast_radius(symbol)` returns the 1-hop transitive set — direct callers plus files that call any symbol defined in those callers — giving a conservative "what breaks if I change this?" answer (up to 200 results). The `dependencies` tool now also lists a file's call edges. Existing databases are migrated automatically (the `edges` table's `CHECK` constraint is widened from `imports/defines` to `imports/defines/calls` on first open). MCP tool count: 8 → 10.

## [0.11.0] — 2026-06-01

A **local multimodal + scale** release: opt-in image captioning, audio transcription, and an ANN index for dense search on large corpora.

### Added

- **Optional ANN (HNSW) index for dense search at scale (opt-in).** Set `[retrieval] ann = true` and, once the index passes `ann_min_chunks` (default 50,000), the web server builds an in-memory HNSW index (`hnsw_rs`, cosine) and uses it for the dense arm of retrieval instead of a brute-force cosine scan — cutting latency on large indexes. Built lazily and rebuilt when the chunks change; scoped queries and smaller indexes transparently fall back to brute-force, so results are unchanged (only faster). Default off — small/normal indexes are unaffected.
- **Audio transcription with a local whisper CLI (opt-in).** Set `[parsers.audio] transcribe = true` and `deep` shells out to a whisper.cpp-style CLI (default `whisper-cli`, configurable `binary`/`model`) for each audio file, storing the transcript as a searchable chunk alongside the file's metadata — so you can find audio by what's said in it, fully offline. The binary + model are user-installed (not bundled); only `audio/*` files are transcribed, and a missing/failing binary warns and skips without aborting the run.
- **Image captioning with a local vision model (opt-in).** Set `[parsers.image] caption = true` and `deep` sends each image to an Ollama vision model (default `llama3.2-vision`) and stores the caption as a searchable chunk alongside the file's EXIF metadata — so you can find images by what's *in* them, fully offline. Nothing leaves the machine. Configure the model via `[parsers.image] model`. Note: the vision model (~7–8 GB) isn't yet counted by the memory watchdog, so enable it with headroom; captions are produced for newly-scanned or modified images.

### Changed

- **`chunks.id` is now `AUTOINCREMENT`** (migrated automatically on first open) so chunk ids are never reused after a re-`deep`. This keeps the ANN index's id→chunk mapping correct (a reused id could otherwise mis-attribute a result) and is a general robustness improvement.

## [0.10.0] — 2026-06-01

### Added

- **Code-relationship graph (D1) + `dependencies` / `who_imports` MCP tools.** Deep-indexing a code file now records its graph edges in a new `edges` table: which modules/paths it **imports** and which symbols (functions, types, classes) it **defines**, across Rust, Python, JavaScript/TypeScript, Go, and Java. Two new MCP tools query it — `dependencies(path)` lists a file's imports + defined symbols, and `who_imports(module)` is the reverse lookup (which indexed files import a module). Edges are extracted on the existing tree-sitter parse (no extra pass), refreshed on re-`deep`, and cleaned up when a file is removed. Cross-file *call* edges (D2) are a planned follow-up.
- **Streaming answers in the web Ask view.** `POST /api/ask/stream` serves the same RAG answer as `/api/ask` over server-sent events — one `sources` event up front (citations render immediately), then the answer token-by-token as the model produces it, then a terminal `done`/`error`. Real streaming on Ollama; cloud/`claude-code` providers send the answer in one piece (graceful fallback). The UI consumes it via `fetch` + a streamed-body reader so the question stays in the POST body, not the URL.
- **First-run onboarding for an empty index.** With no roots, the web UI now shows a guided three-step walkthrough (add a folder → Indexa builds context locally → ask or export) and lands on the Context view instead of an Ask view whose copy assumed context already existed. Derived from live state, so it self-dismisses once a folder is added and never nags a populated index.

### Changed

- **`deep` embeds in batched round-trips — materially faster on multi-chunk files.** The deep phase previously made one embedding HTTP call per chunk; it now sends up to 64 chunks per call via Ollama's `/api/embed` batch endpoint (CLI `deep` and the web Deep job alike), falling back per-chunk on any batch error, count mismatch, or older Ollama without the endpoint — so correctness never depends on the batch path. Order is preserved and the embedding dimension is unchanged. Search results are identical: `/api/embed` returns L2-normalized vectors and the legacy single endpoint raw ones, but the directions match exactly and Indexa ranks by scale-invariant cosine.
- **Accessible Settings/Activity drawers.** Opening a drawer now traps focus inside it (the rest of the page is made `inert`) and restores focus to the opener on close; only one drawer can be open at a time. The workspace view tabs expose `aria-selected`/`aria-controls` and the panels are proper `tabpanel`s.

### Fixed

- **Directory summaries no longer go empty or stale under a multi-worker build.** With `worker --concurrency 2+`, a directory could be rolled up before its children's summaries existed and then marked done with an empty/stale summary that never self-healed. The worker now defers a directory's roll-up (re-enqueueing it) while any descendant is still pending or in-flight, so roll-ups always compose finished children. The atomic claim that prevents double-processing is unchanged.
- **A failed summarization-queue item is terminalized instead of stranded.** An unexpected store error mid-process left the claimed item stuck `in_flight`, blocking the queue until the next restart sweep; such an item is now marked `failed`. Separately, `scan`/`deep`/`watch`/`rm` now agree on a canonical path form (e.g. a symlinked root like macOS `/tmp` → `/private/tmp`), so they operate on the same entries.

## [0.9.0] — 2026-06-01

A **model-intelligence + freshness** release: a hardware-aware Local-vs-Cloud model picker, a summary-quality fix, and live-freshness fixes across `deep` and `watch`.

### Added

- **Model intelligence — fit + ETA for *any* model, plus a curated download catalog.** A parameter-count footprint heuristic estimates any model's memory peak and per-job ETA — not just the handful in the built-in table — and installed models are enriched from Ollama `/api/show` (real parameter size + quantization level). A bundled, curated catalog of recommended local models ships in the binary, with an optional fail-open online refresh. A new unified **`GET /api/models`** returns every model (installed ∪ catalog), each annotated with real/estimated size, whether it fits the live memory budget, and an ETA for your index. Chinese-vendor models are listed but never selected as a default.
- **`claude-code` LLM provider — use your Claude Pro/Max subscription.** Set `[describer] provider = "claude-code"` (with `model`/`file_model`/`dir_model` = e.g. `"sonnet"`) and Indexa runs answer synthesis and file/directory summaries on your Claude **subscription** via the local `claude` CLI in headless mode — no API key, no per-token billing. As long as you're logged into Claude Code on the machine, it just works (`claude setup-token` → `CLAUDE_CODE_OAUTH_TOKEN` is the headless-server fallback). Embeddings always stay local (Ollama). Each call spawns a short-lived `claude` process, so a built-in concurrency cap keeps bulk summarization from forking too many at once; for whole-disk bulk, local Ollama is still faster. The new `describer_from_config` factory routes the CLI `summarize`/`worker` and the web summarize job through the same provider switch.
- **Claude subscription status — surfaced in `doctor` and the web UI.** `indexa doctor` now prints a *Claude subscription provider* block (CLI present? signed in? which plan? is `claude-code` the active provider?), and the web Settings panel gains a **Claude subscription** section showing the same. Backed by a new `GET /api/providers/status` and a token-free `indexa_llm::claude_status` probe (`claude --version` + `claude auth status --json` — no model is invoked, so it's safe to call on every Settings load). The user's email from `auth status` is deliberately not exposed.

### Changed

- **Settings — reorganized into a Local-vs-Cloud model picker.** The web Settings drawer is now split into **Local models (Ollama)** — installed and downloadable models shown as rich rows (size · params · a fit badge against your live RAM budget · ETA · role), one-click **Set file / Set dir** assignment, per-row **Pull** with streaming progress, an Ollama endpoint field, and a catalog refresh — and **Cloud providers** grouped by auth type (Claude subscription · API keys). Switching the embedding model asks for confirmation (it invalidates the existing index until a re-embed). Backed by a new gated `POST /api/config/provider`; `GET /api/config` now reports the active provider and per-role models. The model-fit "ask me first" popover now suggests the most capable *installed* model that fits, rather than a fixed floor.

### Fixed

- **Summaries no longer leak a "Here's a refined summary…" preamble.** Multi-pass refinement could prepend conversational meta-text that polluted both the stored summary (L1) and the one-line abstract derived from it (L0), and defeated the loop's no-change early-stop — so on `--passes 3` the preamble compounded. A prompt-level "output only the summary" constraint (both providers) plus a conservative post-processing backstop keep stored summaries clean, and the early-stop now fires correctly.
- **`indexa deep` re-embeds edited files.** Deep compared a file's chunks against the modification time recorded by the last `scan`, so editing a file and re-running `deep` *without* re-scanning silently skipped it (stale chunks and search results). It now compares against the file's live on-disk mtime — in both the CLI and the web standalone Deep job.
- **`indexa watch` keeps summaries fresh after edits.** Watch re-embedded a changed file's chunks but never re-queued its summary, so the summary (and every ancestor directory roll-up that composes it) silently went stale. Watch now re-queues the file and its ancestor roll-ups for the background worker to refresh (run `indexa worker` or `serve` to drain the queue).
- **`indexa watch` fully removes deleted files.** A file deleted while watching had only its chunks removed — its summary, queue, and entry rows lingered, so search and the browse tree kept returning a file that no longer exists. Watch now removes the entry completely and refreshes the affected ancestor roll-ups.
- **`indexa deep` stops 500-ing the embedder on long files, and indexes extension-less text.** An oversized chunk (a long-line or minified file collapsing into a single chunk) could exceed the embedder's context window and fail; chunking is now character-bounded with a client-side truncation backstop. Extension-less UTF-8 text files (LICENSE, NOTICE, Cargo.lock) are now content-sniffed and indexed instead of skipped.

## [0.8.0] — 2026-05-31

### Added

- **`indexa classify`** — the first step of **Smart classification** (v0.7 milestone). Suggests a semantic category (work / personal / archive / media / code / system) for each indexed folder — a second axis over the technical file-type classification. This Tier 0 pass is **deterministic and content-free**: it derives the code/media/system/archive categories from existing surface hints (a folder's own hint, e.g. `node_modules` → code, or the dominant category among its direct files). Folders whose work-vs-personal nature needs file *content* are left **pending** for a later content-inference pass — never guessed. Inspect with `--paths` and `--category`. Suggestions are saved; confirming/correcting them (web UI + CLI) arrives in a following release.
- **Web "ask me first" model-fit popover.** When you start a **summarize** or **build/index** job in the web UI and the configured model wouldn't fit the live memory budget, Indexa now pauses and lets you choose — *use the model that fits* (e.g. `gemma3:4b`), *build anyway* with the configured model, or *cancel* — instead of silently loading a ~9 GB model that thrashes the machine. Backed by a new `GET /api/jobs/estimate` (reuses the shared `fit_report`); job-start endpoints accept an optional model override so your choice is honored. Jobs that load no heavy model (scan/deep) are unaffected.

### Changed

- **`serve` web UI — vocabulary aligned to the context framing.** User-facing labels now say "context", not "index": "Index this folder" → **Build context**, "Index map" → **Context map**, "Deep index" → **Build deep context**, "Re-index all roots" → **Rebuild context for all roots**, "Remove from index" → **Remove from context**, and the empty/loading states read "No context yet / No context roots yet". `indexa scan` / `indexa deep` command names in help text are unchanged.

- **`serve` web UI — memory-pressure warnings are now self-explanatory.** The watchdog's "easing off" warnings carry a structured pressure snapshot (level, swap %, used bytes, compute budget, headroom), rendered as a compact `throttle/critical · budget ±N MB` chip on the warning row so you can correlate a pause with the live Engine-bar RAM gauge instead of parsing the message text. Delivered as an added optional field on the existing warning event (not a new event type), so older clients are unaffected.

- **`serve` web UI — the Engine status bar now narrates the build.** While a summarize/index/deep job runs, the always-on bottom bar shows a live determinate progress bar with the running count, throughput (files/s), ETA, the current file, and the active model — fused client-side from the job's existing event stream, so the bar tells the build story instead of only machine stats. The state word still reads `Building` (or `Easing off` under memory pressure).

- **`serve` web UI — calmer folder tree.** Each directory now shows a static context-coverage glyph (● built · ◐ partly built · ○ none · ✗ failed) plus one determinate `covered/total` count per actively-building subtree, replacing the old pulsing pending icon that appeared on every row during a build. Each folder's summary header gains a `context: N%` chip. Backed by a `{covered, partial, total}` directory-summary rollup carried on every tree node.

- **`indexa summarize` / `indexa worker` now pre-flight the model fit and pick a lighter model when the configured one won't fit.** A new pure `fit_report` reports whether the configured summarization models fit the live memory budget, and the lighter set to use if not. When `[resource] auto_select_model` is on (the default), the CLI downgrades the directory roll-up model (e.g. `gemma3:12b` → `gemma3:4b`) whenever the heavy one wouldn't fit — loading the lightest model rather than a ~9 GB one that thrashes/freezes a tight machine — and prints a calm notice. (Previously `auto_select_model` was a dead flag, honored nowhere.) Set it to `false` to keep your configured models. The interactive web "ask me first" picker reuses the same `fit_report` and lands separately.

### Fixed

- **Add-root folder browser no longer errors.** Browsing for a folder in the web UI's "Add Root" dialog failed with `(d.entries || []).forEach is not a function` — the client read `d.entries` from a response that is a bare JSON array (so `d.entries` resolved to `Array.prototype.entries`, the built-in method). The browser now consumes the array directly (each entry is a directory; the parent folder is the leading `..` entry).

- **The memory-pressure signal no longer misfires on sticky macOS swap.** The watchdog now reads pressure from the real memory **budget** (`total − active/wired − headroom`, which excludes reclaimable macOS file cache) instead of the swap **fraction**. macOS grows its swap file dynamically and never drains stale pages, so the fraction stays high long after RAM frees — which made the always-on Engine status-bar pressure indicator read amber/red (and drove extra model unloads) even with several GB genuinely free and no job running. Pressure now reads `ok` whenever the budget is positive, escalating to throttle/critical only as truly-free RAM falls into and below the headroom floor. The job-entry pause/warning was already budget-gated; genuine low-memory protection is unchanged.

## [0.7.0] — 2026-05-30

An **instrument-first** release: Indexa now shows you what the engine is doing in real time, idle or busy — the foundation of the web-UI redesign — plus an accessibility pass.

### Added

- **Always-on Engine status bar** — a bottom bar in the web UI shows live **CPU**, **RAM** (with the keep-free headroom band drawn in), and **memory pressure**, visible whether the engine is idle or building (#77). The RAM meter draws the used fill over a hatched keep-free band, and RAM-fit (budget/headroom) and swap-pressure are shown as two honest, separate signals — so the gauge can never silently disagree with the watchdog (both derive from the same `assess()` / `compute_budget()`).
- **Live telemetry API** — `GET /api/telemetry` (one-shot) and `GET /api/telemetry/stream` (SSE) expose per-core CPU, RAM, swap, memory pressure, and the compute budget, published from a low-frequency background sampler that runs even when idle (#77). A dedicated `TelemetrySampler` owns its own long-lived `sysinfo` handle, kept out of the per-file memory watchdog's hot loop.

### Changed

- The per-folder "pending" badge no longer pulses during a summarize/index job (#76). An animated ⏳ on every pending folder at once read as a loading spinner near every row; folder state is still conveyed by colour, with calmer aggregate progress to follow.

### Fixed

- **Accessibility:** a global `prefers-reduced-motion` guard now disables every animation and transition (pulse, fade-in, slide-up, tab fades, running indicators) for users who opt out, closing an a11y gap (#76).

## [0.6.1] — 2026-05-30

A patch fixing a build-artifact indexing bug that could make `summarize` appear to run forever.

### Fixed

- **`target/` build directories are no longer indexed or summarized when Cargo's `CACHEDIR.TAG` marker is absent** (test fixtures, partial builds, copied trees). The skip rule now also recognizes a `target/` sitting next to a `Cargo.toml`. Previously such trees leaked tens of thousands of `.o`/`.bin` build artifacts into the index and the summary queue — making `summarize` appear to run forever, regenerating summaries of build junk.

## [0.6.0] — 2026-05-30

The **Fingerprints** release — detect installed software and project types by file-pattern signatures — plus a web Settings **workload control**, a **memory-pressure fix** so a local-AI index right-sizes its model context and recovers gracefully instead of stalling, and a large internal cleanup (no behavior change). Positioning now leads with the dual cloud/local context angle.

### Added

- **`indexa fingerprint`** — detects software and project types (Rust crates, Node/Next.js apps, Docker Compose stacks, Helm charts, …) across indexed folders by file-pattern signatures, without reading file contents. Built-in JSON pattern library extendable via a user `fingerprints.json`; `--paths` lists matching directories. See [docs/fingerprints.md](docs/fingerprints.md).
- `indexa deep` shows live in-place progress (files done / total + current file) on a terminal, auto-hidden when stderr is redirected (#15). Hand-rolled (no new dependency).
- `indexa map` colorizes its output by category when stdout is a terminal; piped/redirected output stays plain (#14).
- **Settings → Resource Profile** — the web Settings tab now exposes a workload control (Conservative / Balanced / Performance, plus a RAM-headroom override), persisted to `[resource]` in `config.toml`. Dial Indexa's intensity down when your machine is busy (applies to the next job). (#71)
- `[describer] num_ctx` config option (default 4096) — the context window Indexa requests from Ollama.

### Changed

- Cloud embedding/LLM adapters (OpenAI, Google, Anthropic, OpenAI-compat) now retry non-streaming requests on transient failures — retryable HTTP statuses (408/425/429/5xx) and connection/timeout errors — with bounded exponential backoff that honors `Retry-After`. A 429/503 during a bulk index no longer permanently fails that item.
- Surface scan recognizes the Linux XDG base dirs (`~/.local/share`, `~/.local/state`, `~/.local/bin`) (#25), and classifies more file types (web/markup, more languages, tabular/scientific data, logs) so fewer files land in the `unknown` category (#21).
- Documentation: positioning now leads with the dual angle — Indexa saves **cloud** AI tools their token budget *and* gives **local** models the context they can't hold in a small window (new README section + a "why this helps local models" rationale in `docs/methodology.md`). Added the **Context Packs** (v0.9) and **Desktop app / Tauri** (v0.11) roadmap milestones.

### Fixed

- **Memory-pressure handling no longer stalls or over-allocates** (#72). Two root-cause fixes: (1) Indexa now sends `num_ctx` (default 4096) to Ollama, so models load at the budgeted context instead of their 32,768-token default — roughly **8× less KV-cache**, and the resource budget finally matches what's actually loaded. (2) The memory-pressure pause now **resumes as soon as free RAM recovers** (`compute_budget > 0`) instead of waiting on macOS's *sticky* swap level (which never drained, stalling jobs for minutes), and it **unloads the resident model while paused** so RAM can actually free. The watchdog warnings are calmer and point to Settings → Resource Profile.

### Internal

- Large source files split for maintainability with **no behavior change**: `main.rs` → `commands/` (#66), `store.rs` → `store/` submodules (public API byte-identical) (#67), `web/lib.rs` → `dto` / `handlers` / `jobs_exec` (#68), and `app.js` / `app.css` → source fragments concatenated server-side into byte-identical assets (#69).

## [0.5.1] — 2026-05-30

A "correctness & hardening" pass over the shipped v0.5.0 engine (found by a full code review),
plus a docs refresh. No new features; existing behavior is unchanged except where noted as a bug fix.

### Fixed

- **Re-index no longer corrupts the FTS index or leaves stale chunks** — `upsert_chunks` used
  `INSERT OR REPLACE`, which reassigned the chunk rowid and orphaned the old FTS5 row on every
  re-index (unbounded FTS bloat, skewed BM25, stale/dropped hits); a file edited to *fewer* chunks
  also left its old tail chunks behind. It now deletes a path's chunks + FTS rows then re-inserts.
- **Summary-queue items no longer leak as `in_flight`** after a crash/kill/cancel — a startup sweep
  resets stale `in_flight` rows to `pending` (failing those past an attempt cap). Queue claims are
  now a single atomic `UPDATE … RETURNING` (no double-processing across worker + web connections),
  and a `PRAGMA busy_timeout` makes contended writers block-and-retry instead of erroring.
- **`indexa summarize` now reports real failures** — per-item failures were swallowed as success,
  so the "0/N succeeded — did you `ollama pull`?" guidance could never fire.
- **One malformed or oversized file can no longer abort a scan** — parser invocations are wrapped
  in `catch_unwind` (a bad PDF could panic `pdf-extract`), and a configurable `[parsers] max_file_mb`
  (default 100) skips oversized files instead of reading them fully into memory.
- **Cloud adapters now have request timeouts** — OpenAI/Google/Anthropic clients were built without
  any timeout, so a stalled connection hung the worker/web/MCP request forever. Ollama mid-stream
  `error` responses are surfaced instead of returning an empty answer as success.
- **web + MCP now honor the configured retrieval mode and context budget** (they previously forced
  RRF and a hardcoded budget); `[retrieval] context_budget` is configurable. The unimplemented
  `weighted` hybrid mode was removed.
- **DB errors surface as HTTP 500** on `/api/stats`, `/api/map`, and the queue endpoints (previously
  masked as an empty index); `DELETE /api/entry` rejects an empty path; deletes now clear summaries
  and queue rows too; the config file is created at mode `0600` atomically (no TOCTOU window).
- **MCP `read_file` / `get_summary(l2)` are confined to indexed roots** — they previously read any
  client-supplied path (contract hygiene for the local-stdio server).
- Fixed a latent word-window underflow/stall in the Org/PDF/Office/EPUB chunkers (consolidated into
  one shared `chunk_words` helper).

### Added

- `[parsers] max_file_mb` and `[retrieval] context_budget` configuration options.
- A cross-surface integration test for the unified `query::answer()` pipeline, plus regression tests
  for re-index FTS integrity, queue lifecycle, the memory-watchdog pause, parser malformed/oversized
  input, and adapter error handling.

### Documentation

- README no longer says "pre-alpha"; documents the MCP server (`indexa mcp`) and optional cross-encoder reranking; "What's coming" now lists what already shipped (web UI, MCP, reranking, tiered summaries, resource-aware indexing).
- `ROADMAP.md` renumbered so feature milestones (Fingerprints → Plugin SDK) map to v0.6+; the consumed v0.3/0.4/0.5 slots are documented as the platform releases that actually shipped. Removed the nonexistent `indexa daemon` command.
- `docs/quickstart.md` pulls the correct default models (`gemma3:4b` + `gemma3:12b`, not `gemma2:9b`) and the right Rust version.
- `docs/config.md` corrects the macOS config path (`dev.indexa.Indexa`), the describer default (`gemma3:12b`), and documents the `[resource]` section, the `passes_*` summarization fields, `summary_weight`/`summary_depth_alpha`, and the real PDF engine (`pdf-extract`).
- `docs/architecture.md` adds `crates/mcp`, rewrites the `ask` flow around the unified `query::answer()` pipeline (retrieve → optional rerank → synthesize), and fixes the storage paths, walk (jwalk + pruning), and watcher (`notify-debouncer-full`).
- Archived `docs/known-issues-v0.2.2.md` (all resolved in v0.2.3).

## [0.5.0] — 2026-05-30

The "agent-addressable" release: the local context engine is now reachable by AI
agents over MCP and ranks its own retrieval — without adding a single native
dependency or turning the engine into an app.

### Added

- **MCP server** — `indexa mcp` runs a stdio [Model Context Protocol](https://modelcontextprotocol.io) server (official `rmcp` SDK, pure Rust) so Claude Desktop / Cursor / any MCP client can browse the index live. Six tools: `search`, `browse_tree`, `get_summary` (with `tier` = l0/l1/l2 progressive disclosure), `read_file`, `ask`, `get_stats`. Logs to stderr only so stdout stays the protocol channel.
- **Cross-encoder reranking** — the long-stubbed `[retrieval] rerank` flag now does something: a `CrossEncoder` trait with a default `LlmReranker` that listwise-reorders retrieved candidates in one local-model call. Off by default; **fails open** (any model error, empty, or unparseable output falls back to the original order, so it can never make `ask` worse). No new native dependency — an ONNX/`fastembed` cross-encoder stays a future cargo-feature so the default single binary remains ONNX-free.

### Changed

- **Single Send-safe Q&A pipeline** — the CLI, web `api_ask`, and MCP `ask` previously hand-rolled three near-identical retrieval pipelines (a workaround for the old `ask(&Store, …)` being `!Send`). They now all call one `query::answer(db_path, …)` that scopes the SQLite borrow to a synchronous block, so the reranker and the empty-result short-circuit apply uniformly across every surface.

### Fixed

- The empty-result guidance message (run `indexa deep` / `summarize` first) is now consistent across CLI, web, and MCP instead of web-only.

## [0.4.0] — 2026-05-29

The "local context engine" release: Indexa now reads your machine's resources and
works **within** them so a local-AI index no longer freezes the computer, ships a
full Jobs workspace with live AI output, and exposes a one-line abstract tier for
agent-facing progressive disclosure.

### Added

- **Resource engine** — `crates/core/src/resource.rs` detects the machine (RAM, P/E cores, Apple-Silicon unified-memory GPU-wired limit via `sysinfo`), maintains a per-model memory-footprint table, and computes a fit budget. A **memory watchdog** pauses LLM/embedding work when swap pressure rises (the real freeze signal on macOS) and resumes automatically, with a hard 5-minute timeout. Three **resource profiles** (Conservative / Balanced / Performance) via the new `[resource]` config section.
- **`indexa doctor`** — prints detected specs, a per-model peak-memory table, per-mode ETA estimates, and an Ollama env-var check (`OLLAMA_MAX_LOADED_MODELS` / `OLLAMA_NUM_PARALLEL` / `OLLAMA_KEEP_ALIVE`) with the exact `launchctl` commands.
- **Dedicated Jobs tab** — master/detail layout replacing the cramped floating dock: per-job cards, filter pills (All/Running/Done/Failed), a live "what the AI is doing now" panel, expandable/filterable/selectable warnings, an elapsed timer, the summary-queue depth, and a bottom-right status pill.
- **Live AI streaming during summarize** — `describe_stream` / `summarize_dir_stream` emit `LlmFragment` tokens so the Jobs tab shows the model writing each summary in real time (gated on a connected viewer to stay free when unwatched).
- **Tiered summaries (L0/L1/L2)** — every node carries a one-line **abstract** (L0) derived for free from the full summary (L1); raw chunks are L2. Surfaced in export (`<abstract>` / `**Abstract:**` / `"abstract"`), the web `api_summary`, and `indexa describe`.
- **Markdown rendering** in the Ask answer pane (code blocks, inline code, bold, italic, headings, lists) via an XSS-safe renderer.

### Changed

- **`keep_alive` + `num_parallel=1`** sent on every Ollama request so models unload promptly and KV-caches don't multiply — the core of the freeze fix. Single-model-resident discipline with explicit unload on model switch.
- **Calibrated ETA** — the deep dry-run estimate now uses a per-model, prompt-eval-aware throughput model instead of a hardcoded `300 chunks/min`.
- **Filesystem walk prunes build artifacts** — `target/`, `node_modules/`, `.git/`, and caches are no longer descended into (previously classified `Skip` but still indexed), dramatically cutting index size and wasted work.
- **Debounced file watcher** — `watch` now uses `notify-debouncer-full`, coalescing editor save bursts into a single re-index on macOS/Linux (the old poll-interval only affected the fallback poller).
- **In-app confirm modal** replaces blocking native `confirm()` dialogs.
- **Default embedding model** corrected to `nomic-embed-text` (the previous `nomic-embed-text-v1.5` was not a valid Ollama tag).

### Fixed

- **Whole-machine freeze** during `deep`/`summarize` on Apple Silicon — multiple Ollama models staying resident simultaneously crossed the unified-memory swap threshold. The resource engine + `keep_alive` + watchdog prevent it.
- **`indexa ask` panic on non-ASCII content** — context truncation sliced a `String` on a raw byte offset; now walks to a char boundary.
- **Job cancellation** — `DELETE /api/jobs/:id` now actually stops the running job (cancellation flag checked in the deep/summarize/index loops) instead of letting it run invisibly.
- **Worker no longer holds the store mutex across the LLM await**, so web endpoints don't block during background summarization.
- **SSE reliability** — subscribe-before-snapshot eliminates a lost-event race; lagged clients get the terminal Done/Failed re-delivered.
- **DB errors** in `api_tree` / `api_roots` / `api_search` return HTTP 500 instead of masking failures as empty results.
- **`deep --passes`** (silently ignored) removed — passes belong to `summarize`. **Invalid `--mode`** values are rejected instead of silently treated as `augment`.
- **`indexa status`** prints a human-readable UTC datetime instead of a raw epoch.
- **Summarize ETA overflow** when re-running on an already-queued path (total was 0 → garbage ETA); now uses the real pending-queue depth with saturating arithmetic.
- Request **timeouts** on all Ollama HTTP calls (30 s embed, 180 s generate) so a stalled server can't hang a job forever.

## [0.3.5] — 2026-05-29

### Fixed

- **Walk crash ("rayon thread-pool too busy")** — `jwalk::WalkDir` now uses `Parallelism::RayonNewPool(min(cpu_count, 4))` so each walk owns its own rayon pool instead of sharing the process-global one. Concurrent walks no longer deadlock. Added a `Semaphore::new(2)` in the web layer as defence-in-depth; additional walks queue rather than racing.
- **"Connection lost" on page refresh** — the browser's `EventSource.onerror` handler no longer calls `es.close()`, which was killing the browser's built-in auto-reconnect. The new handler uses exponential backoff (250 ms → 4 s) and only marks a job gone after a 404 from `/api/jobs/:id` — eliminating false "connection lost" toasts for finished jobs.
- **Dropped SSE events now visible** — when the broadcast channel lags (slow consumer), a `JobEvent::Warning` is emitted (`"dropped N events — refresh to resync"`) instead of silently discarding events. Broadcast channel capacity bumped 128 → 512 for headroom.

### Added

- **Job persistence across refresh** — active job IDs are written to `localStorage['indexa.activeJobs']` on subscribe and merged with the server's `/api/jobs` list on page load. A page refresh during a long indexing run now re-subscribes to the live stream automatically.
- **60 s finished-job retention** — completed/failed job handles stay in the server's registry for 60 seconds after finishing. A page refresh within that window can replay history and re-attach to the final state without a 404.

### Changed

- **Full UI redesign (shadcn-style)** — the web UI has been completely rebuilt:
  - HSL CSS design tokens (`--bg`, `--surface`, `--border`, `--text`, `--accent`, …) with light and dark themes, toggled via a topbar button and persisted to `localStorage`.
  - Typography: Inter for chrome, JetBrains Mono for code and file paths (loaded via Google Fonts; system fallbacks if offline).
  - New layout: fixed 52 px topbar with logo + tab navigation (Browse / Ask / Map / Settings); collapsible 260 px sidebar for the folder tree; docked bottom-right jobs panel (360 px wide, max-height 50 vh) replaces the cramped inline jobs list.
  - ⌘K command palette — fuzzy-search across folder paths and actions; keyboard-navigable (↑ ↓ ↵ Esc).
  - Animated tab transitions (180 ms fade + translateY), rounded cards with subtle shadows, and WCAG AA focus rings on every focusable element.
- **UI assets extracted** — the ~1 350-line inline HTML/CSS/JS string is replaced by three `include_str!`-embedded files (`index.html`, `app.css`, `app.js`) served at `/`, `/assets/app.css`, and `/assets/app.js`. Binary is still fully self-contained.

## [0.3.4] — 2026-05-28

### Fixed

- **Stuck jobs** — The per-row ⚡ (deep) and ↻ (scan) buttons now correctly finalize their job as `done` when complete. Previously `run_deep_phase` and `run_scan_phase` terminated with only a `Note` event and never mutated `handle.status`, leaving the EventSource open and the job row stuck forever in the UI.
- **"Snapshotting…" frozen text** — when a deep job finds zero files (e.g. all files are already current, or the path is empty), the job row now shows `"No files to process"` and clears correctly once the `done` event arrives. Previously the `.job-file` slot showed `"Snapshotting…"` with no subsequent event to overwrite it.
- **Walk errors swallowed in `api_job_deep`** — the handler previously called `.unwrap_or_default()` on walker failures, silently running a 0-file deep phase. Now uses `walk_for_job` (same as the full pipeline) which emits a proper `failed` event on walk errors.
- **Silent failures surfaced as warnings** — parser errors, embedding failures, and chunk-storage errors inside the deep-index loop no longer swallow silently. Each emits a `JobEvent::Warning` so the job row shows a `⚠ N warnings` badge and the warning list is accessible on hover.
- **Anyhow error chains preserved** — `JobEvent::Failed` and HTTP error responses now use `format!("{e:#}")` (full anyhow chain) instead of `e.to_string()` (top-level message only). Summarize failures stored in `summary_queue.error` are also expanded.

### Added

#### Structured error reporting

- **`JobEvent::Failed` enriched** — the variant now carries optional `stage` (e.g. `"walk"`, `"deep"`, `"summarize"`), `item_path` (file being processed when the failure occurred), `chain` (full anyhow cause chain), and `code` (short stable error code). All new fields are optional and backward-compatible.
- **`JobEvent::Warning` variant** — non-fatal per-file issues are broadcast as warnings rather than discarded or aborting the job.
- **📋 Copy report button** — failed job rows now include a copy-report button that assembles a Markdown error report (version, stage, item, error chain) and appends the last 50 lines from the log file. Rows stay visible until manually dismissed via ×.
- **`GET /api/logs/tail?lines=N`** — returns the last N lines of the most recent `indexa.log` file (default 50, max 500).
- **Rolling log file** — `tracing-appender` writes daily-rolling JSON log files to `<data_dir>/logs/indexa.log.YYYY-MM-DD`. The stderr layer is unchanged (human-readable format, respects `RUST_LOG`).
- **Panic hook** — a custom `panic::set_hook` captures the panic message and a full backtrace via `tracing::error!` before re-raising, ensuring crashes land in the log file.

#### Live AI output view

- **`Generator::generate_stream`** — new method on the `Generator` trait that calls a callback for each token/chunk as it arrives. Default implementation falls back to single-shot (one callback at end). `OllamaLlm` overrides this with a real NDJSON stream (`"stream": true` against `/api/generate`).
- **`JobEvent::LlmFragment` variant** — broadcast-only (not stored in job history to prevent memory bloat) with `item_path`, `model`, `stage`, and `fragment` fields. Emitted during contextual-retrieval blurb generation when `describer.contextual_retrieval = true`.
- **✨ Live AI panel per job row** — each job row has a ✨ toggle button that expands a collapsible panel showing the model's current output streaming in real time. Output is capped at 4 KB (sliding window). The `requestAnimationFrame` batching already used for progress events applies here too.

### Changed

- **Failed job rows pinned until dismissed** — the previous 30-second auto-remove for failed rows is removed. Rows stay until the user clicks ×, giving time to copy the error report.
- Broadcast channel capacity bumped from 64 to 128 to accommodate `LlmFragment` bursts.

## [0.3.3] — 2026-05-28

### Added

#### Progress UX — "snapshot then process" model
- **Granular per-file progress events** — `JobEvent::Progress` now carries `current_path`, `items_per_sec`, and `eta_secs` (all optional, backward-compatible). The deep and summarize phases emit one event per file instead of every 10th.
- **Snapshot event** — a new `JobEvent::Snapshot { count, bytes }` fires once immediately after the file list is enumerated, before any processing begins. The UI uses it to switch the progress bar from indeterminate ("Snapshotting…") to a live `current/total` bar.
- **Progress bar per job row** — each live-job card in the sidebar now shows a `<progress>` bar, the current file path, throughput in files/s, and an ETA. The bar is animated/indeterminate during the walk phase and becomes determinate once the Snapshot event arrives.
- **LLM timing in summarize phase** — each summary item emits the per-call LLM duration as a note (`"4.2s · gemma3:4b"`) so you can see how fast the local model is moving.
- **`GET /api/jobs/:id`** — new JSON snapshot endpoint (no SSE needed) that returns `{job_id, kind, path, started_at, status, last_event}`.

#### Per-folder file/chunk counts in the tree
- **Folder rows now show `(N files · M chunks)`** directly beside the folder name. The counts are returned by `GET /api/tree` and `GET /api/search` via SQL subselects on the `entries` and `chunks` tables. Counts are omitted when both are zero (e.g. before a deep-index run).

#### Science-backed retrieval improvements
- **Default embedding model bumped to `nomic-embed-text-v1.5`** (Matryoshka-trained, higher MTEB rank, 8192-token context vs 2048 for v1; same 768 dimensions — existing indexes keep working without re-embedding, but `indexa deep --force <path>` is recommended for the quality boost).
- **Contextual Retrieval opt-in** — a new `describer.contextual_retrieval = true` config flag enables per-chunk context blurbs at index time (Anthropic 2024; 49% fewer retrieval failures measured). When enabled, `gemma3:4b` generates a 1-2 sentence situating blurb for each chunk before embedding. The original chunk text is stored unchanged; only the embedding uses the enriched text. Defaults `false` to avoid re-embedding existing indexes.
- **Summary-boost reranking wired** — `retrieval.summary_weight` and `retrieval.summary_depth_alpha` (declared but never consumed) are now fed into the retrieval pipeline. After hybrid RRF fusion, parent-directory summary cosine similarity boosts chunk scores via `score += summary_weight × sim`. Default `summary_weight = 0.0` (disabled); set to `0.3–0.5` after running `indexa summarize` to try it.
- **`QaConfig` extended** — `summary_weight` and `summary_depth_alpha` are now forwarded from `RetrievalConfig` through both the web API (`POST /api/ask`) and the CLI (`indexa ask`).

### Changed

- **UX: Alt/⌘-click a folder label** in the tree to scope the search box to that folder path (fills the search input with `<path>/` and fires a search).
- **Code simplification (round 3)** — extracted `fireJob(kind, path)` JS helper; three call sites (per-row tree actions, add-root modal, re-index-all) now share it.

### Notes

- Cross-encoder reranking via `fastembed-rs` (plan stage D.2) is deferred to v0.3.4 — the ONNX runtime dependency adds significant CI compile time. The `retrieval.rerank` config flag is already reserved.

## [0.3.2] — 2026-05-28

### Changed

- **Jobs panel moved to top of sidebar** — the live SSE progress panel now sits directly below the tree-pane header (above the search box and tree list) so it's always visible above the fold, even with deep trees. Added `max-height: 35vh; overflow-y: auto` to prevent it from pushing the tree off-screen during a burst of jobs.
- **Sound notifications** — a short Web Audio API tone plays when a job finishes (`done` = ascending two-note ping, `failed` = descending tone). No audio files bundled — generated in-browser. A 🔔/🔕 toggle in the header switches sound on/off; preference saved in `localStorage.indexa_sound_muted`. **On by default.**
- **Inline toast notifications** — all eight `alert()` modal dialogs replaced with a `toast(msg, level)` helper. Toasts appear at top-center of the page, auto-dismiss after 4 s, and have a × close button for sticky errors. Levels: `info`, `warn`, `error`.
- **Failed job rows auto-clear** — failed job rows now self-remove after 30 s (same as successful jobs' 5 s), keeping the jobs panel from accumulating stale errors.
- **Code simplification** — ~50 more lines removed:
  - `crates/core/src/store.rs`: extracted `embedding_to_blob`, `blob_to_embedding`, `row_to_summary`, `row_to_tree_node`, `delete_chunks_under_prefix`, `delete_path_artifacts_exact` helpers.
  - `apps/indexa/src/main.rs`: extracted `require_index_db()`, `build_embedder()`, `build_llm()` helpers; collapsed 9 identical early-return blocks.

## [0.3.1] — 2026-05-28

### Added

- **Per-row tree actions** — hovering any folder row in the sidebar reveals four action buttons: ↻ Re-scan, ⚡ Deep index, 📝 Summarize, 🗑 Remove from index. Each wires into the existing SSE job infrastructure (`/api/jobs/{scan,deep,summarize}`) so progress is visible in the live jobs panel without opening a terminal.
- **Version chip** — the header now shows the running version (e.g. `v0.3.1`) fetched from `GET /api/version` on page load.
- **Re-index all button** — a ↻ button in the tree-pane header fires `POST /api/jobs/deep` for every indexed root in sequence, with a confirm prompt.
- **Full-path tooltip** — hovering a tree-row label shows the absolute path via the native `title` attribute.
- **`GET /api/version`** — returns `{ "version": "0.3.1" }`.
- **`DELETE /api/entry?path=`** — removes a path and all its children from the index (wraps `Store::delete_subtree`; returns `{ "removed": N }`). Files on disk are not deleted.

### Changed

- **Code simplification** — 138 lines removed from `crates/web/src/lib.rs` and `crates/query/src/summarize.rs`: error-response boilerplate consolidated into a helper, repeated `register_job` / `walk_for_job` patterns folded, `TreeNode → TreeNodeResponse` mapping extracted to `From` impl, `while let` loops and `let-else` throughout. All HTTP routes, SSE event shapes, and embedded UI unchanged.

## [0.3.0] — 2026-05-28

### Fixed

- **Empty tree pane** — `GET /api/tree?path=` (empty string) always returned zero rows because scanned paths use absolute parent paths. New `Store::root_paths()` query finds the implicit roots (parent dirs of scanned paths that are not themselves entries). `initTree()` now calls `GET /api/roots` first and renders each root as an expandable folder. Empty-state card shown when no roots exist yet.
- **Raw string delimiter mismatch** — closing `"##` should have been `"#`; caused compile error on fresh build.

### Added

#### Web UI — full feature parity with CLI

- **File-name search** — search box above the tree (200 ms debounce) calls `GET /api/search?q=&limit=50`. Live results replace the tree; clearing the box restores root view. Backed by new `Store::search_paths()`.
- **Add-Root modal** — `+` button opens a modal with a path input and a Jupyter-style filesystem browser (`GET /api/fs/ls?path=`). Security-clamped to `$HOME`, rejects `..` traversal (403). Index button shows terminal command for now (SSE job infra coming in v0.3.1).
- **Queue badge** — sidebar header polls `GET /api/queue` every 3 s and shows `N pending · N running · N failed` when the worker has activity.
- **Refinement Passes save** — the two spinner inputs in Settings now load their live values from `GET /api/config` on tab open, and a "Save passes" button writes them via `POST /api/config/passes` (gated by `INDEXA_WEB_ALLOW_KEY_EDIT=1`).
- **Map tab** — new Map tab surfaces `GET /api/map` as a compact Category / Files / Size table.

- **Live SSE job progress** — "Index this folder" in the Add-Root modal now triggers a real background job (`POST /api/jobs/index`) that runs scan → deep → summarize sequentially. A running-jobs panel appears at the bottom of the sidebar and updates live via `GET /api/jobs/:id/events` (Server-Sent Events). After the job completes, the tree auto-refreshes and shows the new root. In-flight jobs survive a browser refresh (reconnected on page load via `GET /api/jobs`).

#### New API endpoints

- `GET /api/roots` — implicit tree roots (parent dirs of scanned paths that are not themselves entries).
- `GET /api/search?q=&limit=` — file-name substring search.
- `GET /api/fs/ls?path=` — list subdirectories of a path (home-clamped, no dotdot).
- `GET /api/queue` — `{pending, in_flight, done, failed}` counts.
- `GET /api/queue/failed` — failed summary-queue items with error messages.
- `POST /api/queue/retry?path=` — reset a failed queue row to pending.
- `GET /api/config` — safe config subset (passes, cap, max_children).
- `POST /api/config/passes` — write passes config (gated by env var).
- `POST /api/jobs/index?path=` — start scan→deep→summarize job; returns `{job_id}`.
- `POST /api/jobs/scan?path=` / `deep?path=` / `summarize?path=` — individual-phase jobs.
- `GET /api/jobs` — list active jobs.
- `GET /api/jobs/:id/events` — SSE stream of `JobEvent` messages (replays history for late subscribers).
- `DELETE /api/jobs/:id` — cancel and remove a job.

## [0.1.0-rc1] — 2026-05-28

First release candidate. All core functionality is in place and end-to-end tested
locally. Feedback welcome via [Discussions](../../discussions).

### Added

#### New file format support
- **EPUB 2/3 parser** — reads spine order from OPF, extracts XHTML per chapter, decodes HTML entities. Closes #6.
- **Org-mode parser** — heading-aware, handles `#+BEGIN_SRC` code blocks with language tags, strips inline markup. Closes #7.
- **PDF heading-aware chunking** — detects section headings in text-layer PDFs and produces per-section chunks instead of flat word windows. Closes #8.

#### New embedding provider
- **Google Gemini embeddings** — `text-embedding-004` (768 dim, Apache-2.0). Configure with `embedding.provider = "google"` and `GOOGLE_API_KEY`. Closes #9.

#### New CLI commands
- `indexa status` — shows index size, entry/chunk counts, embedding config, last indexed time. Closes #12.
- `indexa rm [--recursive] <paths>` — removes paths from the index. Closes #13.

#### New CLI flags
- `indexa deep --dry-run` — estimates what would be indexed without writing to the DB. Closes #14.
- `indexa ask --scope <path>` — limit search results to a directory subtree. Closes #16.
- `indexa ask --sparse-only` / `--dense-only` — choose retrieval mode per-query. Closes #17.
- `indexa ask --top-k <n>` — override top-k per-query.
- `indexa watch --embed-model`, `indexa serve --embed-model --llm-model` — model flags now consistent across all commands. Closes #22.
- `--help` examples on all subcommands. Closes #25.

#### Environment variables
- `OLLAMA_HOST` — override Ollama server URL without editing config. Closes #10.
- `OPENAI_BASE_URL` — override OpenAI base URL (proxies, LM Studio, etc.). Closes #11.
- `GOOGLE_BASE_URL` — override Google API base URL.
- URL resolution: config `base_url` → env var → compiled-in default.

#### Web UI
- ⌘K / Ctrl+K keyboard shortcut focuses the search input. Closes #20.

#### Surface scan
- Linux XDG paths: `~/.cache` (Skip), `~/.config` (StructureOnly), `~/snap`, `~/.var/app` (Skip). Closes #21.
- Virtual filesystems: `/proc`, `/sys`, `/dev`, `/run`, `/tmp` — all Skip. Closes #21.
- Project manifest fingerprints: directories with `Cargo.toml`, `package.json`, or `pyproject.toml`/`setup.py` classified as `rust-project`, `js-project`, or `python-project`.

#### Retrieval
- `HybridMode::Sparse` and `HybridMode::Dense` now actually honored in `hybrid_search`. Closes #17.
- `RetrievalConfig.rrf_k` is now used (was previously shadowed by a hardcoded constant).
- `--scope` path filter uses parameterized SQL.

#### Store
- `Store::delete_entry(path)`, `delete_subtree(prefix)`. Closes #13.
- `Store::embedded_chunk_count()`, `last_indexed_at()`. Closes #12.

#### Docs
- `docs/architecture.md` — new: crate map, data flow diagrams, storage schema, adapter table. Closes #23.
- `docs/config.md` — Google provider, env var docs, updated defaults.
- `docs/quickstart.md` — `gemma2:9b` pull step, env-var section.
- `CONTRIBUTING.md` — PATH note for `~/.cargo/bin`. Closes #24.

### Changed

- **Default LLM**: `qwen2.5:14b` → `gemma2:9b` (Google, Apache-2.0). Closes #15.
- DOCX/ODT text now decodes XML entities (`&amp;` → `&`, etc.). Previously leaked raw. Closes #18.
- `dirs_home()` fixed — was returning `""`, causing `~`-prefixed surface hints to silently never match. Closes #19.

### Initial scaffolding (from pre-release)
- Initial project scaffolding: Cargo workspace, crate stubs, CI, community files.

### Known limitations

- Vector search is brute-force cosine scan — adequate for <300K chunks; no HNSW yet.
- Single-file SQLite — no concurrent write access.
- Scanned / image-only PDFs produce empty chunks (OCR is a future opt-in).
- `HybridMode::Weighted` declared but not yet implemented (returns an error; use `rrf`).

---

[Unreleased]: https://github.com/harf-promo/indexa/compare/v0.25.1...HEAD
[0.25.1]: https://github.com/harf-promo/indexa/compare/v0.25.0...v0.25.1
[0.25.0]: https://github.com/harf-promo/indexa/compare/v0.24.0...v0.25.0
[0.24.0]: https://github.com/harf-promo/indexa/compare/v0.23.0...v0.24.0
[0.23.0]: https://github.com/harf-promo/indexa/compare/v0.22.0...v0.23.0
[0.22.0]: https://github.com/harf-promo/indexa/compare/v0.21.0...v0.22.0
[0.21.0]: https://github.com/harf-promo/indexa/compare/v0.20.1...v0.21.0
[0.20.1]: https://github.com/harf-promo/indexa/compare/v0.20.0...v0.20.1
[0.20.0]: https://github.com/harf-promo/indexa/compare/v0.19.0...v0.20.0
[0.19.0]: https://github.com/harf-promo/indexa/compare/v0.18.0...v0.19.0
[0.18.0]: https://github.com/harf-promo/indexa/compare/v0.17.0...v0.18.0
[0.17.0]: https://github.com/harf-promo/indexa/compare/v0.16.0...v0.17.0
[0.16.0]: https://github.com/harf-promo/indexa/compare/v0.15.0...v0.16.0
[0.15.0]: https://github.com/harf-promo/indexa/compare/v0.14.0...v0.15.0
[0.14.0]: https://github.com/harf-promo/indexa/compare/v0.13.0...v0.14.0
[0.13.0]: https://github.com/harf-promo/indexa/compare/v0.12.3...v0.13.0
[0.12.3]: https://github.com/harf-promo/indexa/compare/v0.12.2...v0.12.3
[0.12.2]: https://github.com/harf-promo/indexa/compare/v0.12.1...v0.12.2
[0.12.1]: https://github.com/harf-promo/indexa/compare/v0.12.0...v0.12.1
[0.12.0]: https://github.com/harf-promo/indexa/compare/v0.11.0...v0.12.0
[0.11.0]: https://github.com/harf-promo/indexa/compare/v0.10.0...v0.11.0
[0.10.0]: https://github.com/harf-promo/indexa/compare/v0.9.0...v0.10.0
[0.9.0]: https://github.com/harf-promo/indexa/compare/v0.8.0...v0.9.0
[0.8.0]: https://github.com/harf-promo/indexa/compare/v0.7.0...v0.8.0
[0.7.0]: https://github.com/harf-promo/indexa/compare/v0.6.1...v0.7.0
[0.6.1]: https://github.com/harf-promo/indexa/compare/v0.6.0...v0.6.1
[0.6.0]: https://github.com/harf-promo/indexa/compare/v0.5.1...v0.6.0
[0.5.1]: https://github.com/harf-promo/indexa/compare/v0.5.0...v0.5.1
[0.5.0]: https://github.com/harf-promo/indexa/compare/v0.4.0...v0.5.0
[0.4.0]: https://github.com/harf-promo/indexa/compare/v0.3.5...v0.4.0
[0.3.5]: https://github.com/harf-promo/indexa/compare/v0.3.4...v0.3.5
[0.3.4]: https://github.com/harf-promo/indexa/compare/v0.3.3...v0.3.4
[0.3.3]: https://github.com/harf-promo/indexa/compare/v0.3.2...v0.3.3
[0.3.2]: https://github.com/harf-promo/indexa/compare/v0.3.1...v0.3.2
[0.3.1]: https://github.com/harf-promo/indexa/compare/v0.3.0...v0.3.1
[0.3.0]: https://github.com/harf-promo/indexa/compare/v0.2.3...v0.3.0
[0.1.0-rc1]: https://github.com/harf-promo/indexa/releases/tag/v0.1.0-rc1
