use crate::surface::{classify, classify_file_by_extension, DeepScanPolicy, PathHint};
use std::path::{Path, PathBuf};
use std::time::SystemTime;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EntryKind {
    File,
    Dir,
}

#[derive(Debug, Clone)]
pub struct Entry {
    pub path: PathBuf,
    pub kind: EntryKind,
    pub size: u64,
    pub modified: Option<SystemTime>,
    pub hint: Option<PathHint>,
    /// NUL-sniffed binary flag (only meaningful when [`WalkConfig::sniff_binary`] was set;
    /// always `false` otherwise). The deep phase skips files marked binary so a whole-computer
    /// scan doesn't try to parse executables/images/DB blobs. Metadata is still recorded.
    pub is_binary: bool,
}

#[derive(Debug, Clone)]
pub struct WalkConfig {
    /// Skip hidden files/dirs (dot-prefixed on Unix).
    pub skip_hidden: bool,
    /// Maximum directory depth (None = unlimited).
    pub max_depth: Option<usize>,
    /// Honor `.gitignore` files (root AND nested subdirectories) plus global gitignore
    /// and `.git/info/exclude`. Powered by the `ignore` crate — all nested ignore
    /// files are honoured, unlike the old root-only implementation.
    pub respect_gitignore: bool,
    /// Extra gitignore-style patterns to skip (from `[scan] ignore`).
    pub ignore: Vec<String>,
    /// Scan-time per-file size cap (bytes). Files larger than this are not yielded.
    /// `None` = no cap. Default: `Some(8 MiB)` — skips media blobs / VM images /
    /// large DB dumps that are never useful context.
    pub max_filesize: Option<u64>,
    /// Descend into `DeepScanPolicy::Sensitive` directories (`.ssh`, `.gnupg`, browser
    /// profiles, Keychains, etc.). Defaults to `false` — these credential/key stores are
    /// never walked unless a caller explicitly opts in.
    pub include_sensitive: bool,
    /// Sniff each file's first 8 KB for a NUL byte and set [`Entry::is_binary`] (ripgrep's
    /// heuristic). Off by default — adds one file-open per file. When on (`[scan] skip_binary`),
    /// the deep phase skips flagged binaries. Fail-open: an unreadable file is never flagged.
    pub sniff_binary: bool,
    /// Number of walker worker threads. `None` = `available_parallelism()` floored at 4 (the walk
    /// is I/O-bound — classification does `stat`/`exists` syscalls — so it scales past the core
    /// count). Set via `[scan] threads` to cap on a shared host or raise on a fast NVMe machine.
    pub threads: Option<usize>,
    /// Honor `.indexaignore` files (root AND nested, gitignore-style) as the highest-precedence
    /// ignore layer — above `.gitignore` and `.ignore`, including `!`-prefixed re-includes (e.g.
    /// `!docs/generated/` to index a gitignored-but-valuable dir without touching git behavior).
    /// Gated on `respect_gitignore` like `.ignore` — turning that off disables every ignore-file
    /// layer. Default on; a tree with no `.indexaignore` file is byte-identical to before.
    pub custom_ignore: bool,
}

type EntryFilter = dyn Fn(&Path, bool) -> bool + Send + Sync;

/// Default scan-time per-file size cap (8 MiB). Skips blobs that are almost
/// never useful context and dominate disk/index growth on a broad scan.
pub const DEFAULT_MAX_FILESIZE: u64 = 8 * 1024 * 1024;

impl Default for WalkConfig {
    fn default() -> Self {
        Self {
            skip_hidden: false,
            max_depth: None,
            // Default on: a scan respects the repo's .gitignore unless a caller opts out.
            respect_gitignore: true,
            ignore: Vec::new(),
            max_filesize: Some(DEFAULT_MAX_FILESIZE),
            include_sensitive: false,
            sniff_binary: false,
            threads: None,
            custom_ignore: true,
        }
    }
}

/// Directory names that are ALWAYS skipped, regardless of gitignore or `[scan]`
/// config — VCS internals, IDE state, and language-specific cache dirs that are
/// never useful context and can be enormous.
static ALWAYS_SKIP_DIR_NAMES: &[&str] = &[
    // Version-control internals
    ".git",
    ".svn",
    ".hg",
    ".jj",
    // Python caches / tool dirs
    ".pytest_cache",
    ".mypy_cache",
    ".ruff_cache",
    ".tox",
    "__pycache__",
    // IDE / editor state
    ".idea",
    ".vscode",
    ".eclipse",
    ".metals",
    ".bloop",
    // Dart / Flutter
    ".dart_tool",
    ".pub-cache",
    // Misc caches
    ".cache",
    ".nx",
];

/// True if `dir_path` is a directory we should never descend into — VCS
/// internals (`.git/`), language/tool caches (`.pytest_cache`, `.mypy_cache`,
/// etc.), IDE state (`.idea/`), or build artifacts (`target/`, `node_modules/`).
///
/// The first check is a fast name-based lookup for dirs that are unconditionally
/// skipped. The second delegates to `classify()` for project-structure-aware
/// recognition of build output directories (e.g. `target/` adjacent to
/// `Cargo.toml`, `Pods/` adjacent to a `Podfile`).
///
/// Centralises the skip decision so both the walker prune callback and any
/// caller can share it.
pub fn is_skip_dir(dir_path: &Path) -> bool {
    // Fast path: well-known names that are never useful context.
    if let Some(name) = dir_path.file_name().and_then(|n| n.to_str()) {
        if ALWAYS_SKIP_DIR_NAMES.contains(&name) {
            return true;
        }
    }
    // Project-structure-aware classification (target/, node_modules/, Pods/, …).
    classify(dir_path)
        .map(|h| h.deep_scan == DeepScanPolicy::Skip)
        .unwrap_or(false)
}

/// True if `dir_path` is a credential/key store (`.ssh`, `.gnupg`, browser profiles,
/// Keychains, etc.) classified `DeepScanPolicy::Sensitive`. Such directories are excluded
/// from the walk unless `WalkConfig::include_sensitive` is set.
pub fn is_sensitive_dir(dir_path: &Path) -> bool {
    classify(dir_path)
        .map(|h| h.deep_scan == DeepScanPolicy::Sensitive)
        .unwrap_or(false)
}

/// True if `path` is itself a secret-bearing file (`.env`, private keys, `.pem`/keystores,
/// credential files) classified `DeepScanPolicy::Sensitive` by [`classify_file_by_extension`] —
/// the file-level analogue of [`is_sensitive_dir`]. Such files are recorded as metadata but not
/// deep-parsed or embedded unless `include_sensitive` is set, so their contents (which redaction
/// can't reliably scrub — e.g. a raw PEM) never enter the searchable index.
pub fn is_sensitive_file(path: &Path) -> bool {
    classify_file_by_extension(path)
        .map(|h| h.deep_scan == DeepScanPolicy::Sensitive)
        .unwrap_or(false)
}

/// True if `path` is a secret file ([`is_sensitive_file`]) or lies inside a credential store
/// ([`is_sensitive_dir`]) between it and the `roots` entry that contains it — the indexer's
/// sensitive classification, for surfaces that serve file content (previews) and must keep
/// secrets out the same way the deep phase does.
pub fn is_sensitive_path(path: &Path, roots: &[PathBuf]) -> bool {
    is_sensitive_file(path)
        || crate::pathutil::ancestor_dirs_to_root(path, roots)
            .iter()
            .any(|d| is_sensitive_dir(d))
}

/// Highest-precedence per-directory ignore filename (ripgrep's `.rgignore` pattern) — lets a user
/// tune indexing without touching git behavior, including `!`-prefixed re-includes of paths
/// `.gitignore`/`.ignore` exclude. Registered with `WalkBuilder::add_custom_ignore_filename`,
/// which the `ignore` crate documents as taking precedence over `.gitignore`/`.ignore`/global
/// gitignore at every directory level.
pub const CUSTOM_IGNORE_FILENAME: &str = ".indexaignore";

/// Build a gitignore matcher for `root` combining the root `.gitignore`, the `[scan] ignore`
/// config patterns, and the root [`CUSTOM_IGNORE_FILENAME`] (when `respect_gitignore &&
/// custom_ignore`), anchored at `root`. Added last so its rules — including `!` re-includes —
/// take precedence, matching `.indexaignore`'s status as the highest-precedence layer in the
/// walker. Returns `None` when there are no rules. Shared by the walker prune callback and the
/// watchers' per-event [`should_index_file`] check, so file selection can't drift between a scan
/// and a live watch. Note: unlike the walker (which honors *nested* `.indexaignore`/`.gitignore`
/// via `ignore` crate machinery), this helper only loads the *root* file — the same documented
/// asymmetry the root `.gitignore` load already has, for standalone/non-git directories.
pub fn build_ignore_matcher(
    root: &Path,
    respect_gitignore: bool,
    ignore: &[String],
    custom_ignore: bool,
) -> Option<ignore::gitignore::Gitignore> {
    let mut gb = ignore::gitignore::GitignoreBuilder::new(root);
    let mut has_rules = false;
    if respect_gitignore {
        let root_gi = root.join(".gitignore");
        if root_gi.is_file() {
            let _ = gb.add(&root_gi); // fail-open: a bad file is silently skipped
            has_rules = true;
        }
    }
    for pat in ignore {
        let _ = gb.add_line(None, pat); // fail-open: a bad pattern is silently skipped
        has_rules = true;
    }
    if respect_gitignore && custom_ignore {
        let root_custom = root.join(CUSTOM_IGNORE_FILENAME);
        if root_custom.is_file() {
            let _ = gb.add(&root_custom); // fail-open: a bad file is silently skipped
            has_rules = true;
        }
    }
    if has_rules {
        gb.build().ok()
    } else {
        None
    }
}

/// One [`build_ignore_matcher`] per root, for the watchers (which check individual event paths, not
/// a walk). Roots with no rules are omitted.
pub fn build_scan_matchers(
    roots: &[PathBuf],
    respect_gitignore: bool,
    ignore: &[String],
    custom_ignore: bool,
) -> Vec<(PathBuf, ignore::gitignore::Gitignore)> {
    roots
        .iter()
        .filter_map(|r| {
            build_ignore_matcher(r, respect_gitignore, ignore, custom_ignore)
                .map(|gi| (r.clone(), gi))
        })
        .collect()
}

/// Whether a single file event should be indexed — mirrors the walk's prune policy for the
/// watchers, which see individual paths rather than a prunable walk. Rejects the file when it
/// exceeds `max_filesize`, when any ancestor directory (up to its `roots` entry) is a skip-dir
/// (`target/`, `node_modules/`, `.git/`, …) or a sensitive dir (`.ssh/`, `.gnupg/`, …) with
/// `include_sensitive` off, when the file *itself* is a secret ([`is_sensitive_file`]: `.env`,
/// `id_rsa`, `*.pem`, …) with `include_sensitive` off, or when a `[scan] ignore`/gitignore rule in
/// `matchers` (from [`build_scan_matchers`]) matches. Without this a live watch re-indexes exactly
/// the build artifacts / credential stores / oversized blobs the scan walker deliberately skips.
pub fn should_index_file(
    path: &Path,
    roots: &[PathBuf],
    include_sensitive: bool,
    max_filesize: Option<u64>,
    matchers: &[(PathBuf, ignore::gitignore::Gitignore)],
) -> bool {
    // A symlink escapes the root: indexing follows the link and reads the target (outside the
    // root, past the size cap and deny-list). `is_symlink()` lstat's — it does not follow.
    if path.is_symlink() {
        return false;
    }
    // Regular files only: opening a FIFO with no writer blocks the watch loop forever, and a
    // character device yields unbounded bytes. A path that has vanished (`Err`) keeps the
    // previous behaviour; the parse that follows fails on it cleanly.
    if let Ok(meta) = std::fs::symlink_metadata(path) {
        if !meta.is_file() {
            return false;
        }
    }
    if let Some(cap) = max_filesize {
        if let Ok(meta) = std::fs::metadata(path) {
            if meta.len() > cap {
                return false;
            }
        }
    }
    for dir in crate::pathutil::ancestor_dirs_to_root(path, roots) {
        if is_skip_dir(&dir) {
            return false;
        }
        if !include_sensitive && is_sensitive_dir(&dir) {
            return false;
        }
    }
    // File-level secret (a `.env`/`id_rsa`/`*.pem` outside a known sensitive dir): metadata-only
    // unless the caller opted in. Mirrors the deep-phase gate so watch and scan agree.
    if !include_sensitive && is_sensitive_file(path) {
        return false;
    }
    for (root, gi) in matchers {
        if path.starts_with(root) && gi.matched(path, false).is_ignore() {
            return false;
        }
    }
    true
}

/// Fail-open NUL sniff: read a file's first 8 KB and check for a NUL byte (via
/// [`crate::text::is_binary`]). Returns `false` on any open/read error — an unreadable file is
/// never *classified* binary (so it isn't skipped on the strength of a read failure).
fn file_is_binary(path: &Path) -> std::io::Result<bool> {
    use std::io::Read;
    let mut f = open_regular_file(path)?;
    let mut buf = [0u8; 8192];
    let n = f.read(&mut buf)?;
    Ok(crate::text::is_binary(&buf[..n]))
}

fn must_skip_after_safe_open_error(error: &std::io::Error) -> bool {
    if matches!(
        error.kind(),
        std::io::ErrorKind::InvalidInput | std::io::ErrorKind::Unsupported
    ) {
        return true;
    }
    #[cfg(target_os = "linux")]
    let nofollow_rejection = error.raw_os_error() == Some(40); // ELOOP
    #[cfg(any(
        target_os = "macos",
        target_os = "freebsd",
        target_os = "openbsd",
        target_os = "netbsd",
        target_os = "dragonfly"
    ))]
    let nofollow_rejection = error.raw_os_error() == Some(62); // ELOOP
    #[cfg(not(any(
        target_os = "linux",
        target_os = "macos",
        target_os = "freebsd",
        target_os = "openbsd",
        target_os = "netbsd",
        target_os = "dragonfly"
    )))]
    let nofollow_rejection = false;
    nofollow_rejection
}

#[cfg(any(target_os = "linux", target_os = "macos", target_os = "windows"))]
pub fn open_regular_file(path: &Path) -> std::io::Result<std::fs::File> {
    let mut options = std::fs::OpenOptions::new();
    options.read(true);
    #[cfg(target_os = "linux")]
    {
        use std::os::unix::fs::OpenOptionsExt;
        // Linux O_NOFOLLOW | O_NONBLOCK: do not follow a swapped symlink or wait on a FIFO.
        options.custom_flags(0x20000 | 0x800);
    }
    #[cfg(target_os = "macos")]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.custom_flags(0x100 | 0x4);
    }
    #[cfg(target_os = "windows")]
    {
        use std::os::windows::fs::OpenOptionsExt;
        // Open the reparse point itself so a final-component symlink swapped after the
        // metadata check is not followed. Windows has no filesystem FIFO equivalent.
        options.custom_flags(0x0020_0000); // FILE_FLAG_OPEN_REPARSE_POINT
    }
    let file = options.open(path)?;
    let metadata = file.metadata()?;
    #[cfg(target_os = "windows")]
    {
        use std::os::windows::fs::MetadataExt;
        const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x400;
        if metadata.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
            return Err(std::io::Error::new(
                std::io::ErrorKind::InvalidInput,
                "not a regular file",
            ));
        }
    }
    if !metadata.is_file() {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            "not a regular file",
        ));
    }
    Ok(file)
}

#[cfg(not(any(target_os = "linux", target_os = "macos", target_os = "windows")))]
fn open_regular_file(_path: &Path) -> std::io::Result<std::fs::File> {
    Err(std::io::Error::new(
        std::io::ErrorKind::Unsupported,
        "safe nonblocking file open is unsupported on this target",
    ))
}

/// Per-thread flush threshold for [`walk_streaming`]: a worker sends its accumulated entries as a
/// batch once it has this many, so resident memory stays bounded regardless of tree size (peak
/// buffered entries is `O(threads × STREAM_BATCH_SIZE)`, independent of total entry count). Kept
/// small (not e.g. 8192) — a large batch size makes the "streaming" bound indistinguishable from
/// the old collect-everything behavior on a machine with many worker threads.
const STREAM_BATCH_SIZE: usize = 1024;
/// Bounded channel depth for [`walk_streaming`]: at most this many batches sit between the walk
/// threads and the consumer, so the walk backpressures when the consumer (upsert) falls behind.
const STREAM_CHANNEL_BOUND: usize = 4;

/// Walk `root`, emitting entries to `on_batch` in bounded batches *as they are discovered* instead
/// of collecting them all into one `Vec` — so a whole-computer scan stays bounded-memory (peak
/// buffered entries ≈ `(threads + STREAM_CHANNEL_BOUND) × STREAM_BATCH_SIZE`, flat regardless of
/// tree size) rather than holding one entry per file in memory at once. The parallel walk runs on
/// its own thread; batches arrive on the calling thread (which typically owns the store),
/// backpressured by a small bounded channel. `on_batch` returning `Err` stops the walk promptly
/// and propagates the error out of this function.
///
/// Uses `ignore::WalkBuilder` (ripgrep's parallel walker) so that **nested**
/// `.gitignore` files are honoured automatically — the old `jwalk` implementation
/// only loaded the root-level `.gitignore`, which caused build artifacts, `.git`
/// objects, and `node_modules` trees to leak into the index when projects had
/// per-subdirectory gitignore files.
///
/// Build-artifact / VCS / cache directories (`target/`, `node_modules/`, `.git/`,
/// `__pycache__`, `.idea`, …) are pruned by name via `is_skip_dir` even when no
/// `.gitignore` is present. In the parallel walk, `WalkState::Skip` prevents both
/// yielding the entry AND descending into its subtree.
///
/// [`walk`] is a thin collector over this — the single implementation of the walk/prune/classify
/// logic, so a scan and a batch-collecting caller can never drift in what they see.
pub fn walk_streaming(
    root: &Path,
    cfg: &WalkConfig,
    on_batch: impl FnMut(Vec<Entry>) -> anyhow::Result<()>,
) -> anyhow::Result<()> {
    walk_streaming_internal(root, cfg, std::sync::Arc::new(|_, _| true), true, on_batch)
}

/// Like [`walk_streaming`], with a predicate run for each non-symlink entry before a directory
/// is descended into or a file is yielded. A rejected directory is pruned recursively.
fn walk_streaming_filtered(
    root: &Path,
    cfg: &WalkConfig,
    entry_filter: std::sync::Arc<EntryFilter>,
    on_batch: impl FnMut(Vec<Entry>) -> anyhow::Result<()>,
) -> anyhow::Result<()> {
    walk_streaming_internal(root, cfg, entry_filter, false, on_batch)
}

fn walk_streaming_internal(
    root: &Path,
    cfg: &WalkConfig,
    entry_filter: std::sync::Arc<EntryFilter>,
    load_ignore_files: bool,
    mut on_batch: impl FnMut(Vec<Entry>) -> anyhow::Result<()>,
) -> anyhow::Result<()> {
    use ignore::{WalkBuilder, WalkState};
    use std::sync::mpsc::sync_channel;
    use std::sync::Arc;

    // Default to all cores (floored at 4) — the walk is I/O/syscall-bound (classification does
    // `stat`/`exists` calls) so it scales past the core count. A caller can cap or raise it via
    // `[scan] threads`. The old hard `min(4)` cap left 8–16-core machines idle on a broad scan.
    let threads = cfg.threads.unwrap_or_else(|| {
        std::thread::available_parallelism()
            .map(|n| n.get().max(4))
            .unwrap_or(4)
    });

    // Capture the fields we need in the `'static` parallel closure.
    let skip_hidden = cfg.skip_hidden;
    let include_sensitive = cfg.include_sensitive;
    let sniff_binary = cfg.sniff_binary;
    let entry_filter = entry_filter.clone();

    // Build a callback-side gitignore matcher.
    //
    // This serves two purposes:
    //
    // (1) Root .gitignore — WalkBuilder's `git_ignore(true)` only reads .gitignore
    //     files when the walked directory is inside a git repository (it detects
    //     a `.git` dir in an ancestor). Test fixtures and standalone project
    //     directories created outside any git repo are silently bypassed. Loading
    //     the root .gitignore explicitly via GitignoreBuilder ensures the patterns
    //     are always honoured, regardless of whether a `.git` ancestor exists.
    //     In a real git repo the patterns are applied twice (once by WalkBuilder,
    //     once by this matcher) — gitignore matching is idempotent, so this is safe.
    //
    // (2) `[scan] ignore` config patterns — extra gitignore-style globs from the
    //     user's config, anchored at root.
    // Root `.gitignore` + `[scan] ignore` patterns, anchored at root — shared with the watchers'
    // per-event `should_index_file` so a scan and a live watch select the same files.
    let combined_matcher: Option<Arc<ignore::gitignore::Gitignore>> = if load_ignore_files {
        build_ignore_matcher(root, cfg.respect_gitignore, &cfg.ignore, cfg.custom_ignore)
            .map(Arc::new)
    } else {
        None
    };

    let mut b = WalkBuilder::new(root);
    b.threads(threads)
        .follow_links(false)
        // Honor .gitignore files found during the walk (root AND nested) plus global
        // gitignore and .git/info/exclude. All gated on respect_gitignore.
        // For non-git directories, the root .gitignore is handled by combined_matcher.
        .git_ignore(load_ignore_files && cfg.respect_gitignore)
        .git_global(load_ignore_files && cfg.respect_gitignore)
        .git_exclude(load_ignore_files && cfg.respect_gitignore)
        .parents(load_ignore_files && cfg.respect_gitignore)
        // Also honor .ignore files (gitignore-style, not git-specific).
        .ignore(load_ignore_files && cfg.respect_gitignore)
        // This runs after a parent lists a child but before that child is queued for read_dir.
        // Confined walks validate the opened identity here so swapped directories are pruned.
        .filter_entry({
            let entry_filter = entry_filter.clone();
            move |entry| {
                let kind = entry.file_type();
                let is_symlink =
                    entry.path_is_symlink() || kind.is_some_and(|kind| kind.is_symlink());
                let is_dir = kind.is_some_and(|kind| kind.is_dir());
                !is_symlink && entry_filter(entry.path(), is_dir)
            }
        })
        // WalkBuilder.hidden(true) skips dot-prefixed files/dirs natively.
        .hidden(cfg.skip_hidden)
        // Scan-time size cap: files above this are not yielded by the walker.
        .max_filesize(cfg.max_filesize);

    // `.indexaignore` — highest-precedence ignore layer, nested per directory (see
    // CUSTOM_IGNORE_FILENAME doc comment). Gated on respect_gitignore, matching `.ignore`.
    if load_ignore_files && cfg.respect_gitignore && cfg.custom_ignore {
        b.add_custom_ignore_filename(CUSTOM_IGNORE_FILENAME);
    }

    if let Some(d) = cfg.max_depth {
        b.max_depth(Some(d));
    }

    // Each worker accumulates into its OWN Vec and flushes a batch to the channel every
    // STREAM_BATCH_SIZE entries (and once more on Drop, for whatever's left). `flush` returns
    // `false` once the receiver is gone (the consumer errored/stopped), letting the visitor Quit
    // the whole walk instead of blocking forever on a full, abandoned channel.
    struct StreamSink {
        local: Vec<Entry>,
        tx: std::sync::mpsc::SyncSender<Vec<Entry>>,
    }
    impl StreamSink {
        fn flush(&mut self) -> bool {
            if self.local.is_empty() {
                return true;
            }
            self.tx.send(std::mem::take(&mut self.local)).is_ok()
        }
    }
    impl Drop for StreamSink {
        fn drop(&mut self) {
            let _ = self.flush();
        }
    }

    let (tx, rx) = sync_channel::<Vec<Entry>>(STREAM_CHANNEL_BOUND);
    // `build_parallel()` returns an owned `WalkParallel` (no borrow of `b`), so it can move onto a
    // dedicated thread while we drain batches on the calling thread below.
    let parallel = b.build_parallel();
    let walk_thread = std::thread::spawn(move || {
        parallel.run({
            let combined_matcher = combined_matcher.clone();
            let tx = tx.clone();
            move || {
                let combined_matcher = combined_matcher.clone();
                let entry_filter = entry_filter.clone();
                let mut sink = StreamSink {
                    local: Vec::new(),
                    tx: tx.clone(),
                };
                Box::new(
                    move |result: std::result::Result<ignore::DirEntry, ignore::Error>| {
                        let de = match result {
                            Ok(d) => d,
                            // fail-open: skip unreadable. A missing/unreadable ROOT therefore
                            // yields nothing — callers that prune must gate on
                            // `ensure_walked_root_present`.
                            Err(_) => return WalkState::Continue,
                        };
                        let path = de.path();
                        let is_dir = de.file_type().map(|t| t.is_dir()).unwrap_or(false);

                        // Skip symlinks entirely. With follow_links(false) the walker lstat's a
                        // symlink as a size-0 File entry, but the deep phase OPENs the path —
                        // following the link — indexing content OUTSIDE the root (e.g. a
                        // `notes.txt` link to ~/.ssh/id_rsa) past both the size cap (0 bytes never
                        // trips it) and the sensitive deny-list (which keys on the link's own
                        // name, not its target). Guard on is_symlink(), NOT the name — an
                        // innocuously-named link would otherwise slip through.
                        if de.file_type().map(|t| t.is_symlink()).unwrap_or(false) {
                            return WalkState::Continue; // don't record; keep walking siblings
                        }

                        // Recheck a directory after the walker has opened/listed it and before
                        // it queues any children. This closes a swap between filter_entry and
                        // run_one's path-based read_dir from producing descendant work items.
                        if is_dir && !entry_filter(path, true) {
                            return WalkState::Skip;
                        }

                        // Belt-and-suspenders hidden check: WalkBuilder.hidden(true) handles
                        // this, but guard in the callback too for robustness. Depth > 0 so we
                        // never accidentally prune the walk root itself.
                        if skip_hidden
                            && de.depth() > 0
                            && path
                                .file_name()
                                .and_then(|n| n.to_str())
                                .is_some_and(|n| n.starts_with('.'))
                        {
                            return if is_dir {
                                WalkState::Skip
                            } else {
                                WalkState::Continue
                            };
                        }

                        // Classify directories ONCE here for the prune AND hint decisions below —
                        // previously three separate classify() calls per directory (is_skip_dir,
                        // is_sensitive_dir, and the hint), each issuing stat/exists syscalls.
                        // Files are classified after the ignore/size filters, so a filtered-out
                        // file still pays nothing — same ordering as before.
                        let dir_hint = if is_dir { classify(path) } else { None };

                        // Prune build-artifact / VCS / cache directories: a fast name check
                        // (VCS/cache dirs), else a structure-aware `DeepScanPolicy::Skip` (target/
                        // next to Cargo.toml, Pods/, …). WalkState::Skip stops both recording AND
                        // descending; depth > 0 protects the walk root itself.
                        if is_dir && de.depth() > 0 {
                            let name_skip = path
                                .file_name()
                                .and_then(|n| n.to_str())
                                .is_some_and(|n| ALWAYS_SKIP_DIR_NAMES.contains(&n));
                            if name_skip
                                || dir_hint
                                    .as_ref()
                                    .is_some_and(|h| h.deep_scan == DeepScanPolicy::Skip)
                            {
                                return WalkState::Skip;
                            }
                            // Privacy: prune credential/key stores (.ssh, .gnupg, Keychains,
                            // browser profiles) unless the caller explicitly opted in via
                            // `include_sensitive`.
                            if !include_sensitive
                                && dir_hint
                                    .as_ref()
                                    .is_some_and(|h| h.deep_scan == DeepScanPolicy::Sensitive)
                            {
                                return WalkState::Skip;
                            }
                        }

                        // Apply the combined gitignore matcher: root .gitignore patterns +
                        // [scan] ignore config patterns. Both are anchored at root.
                        if let Some(m) = &combined_matcher {
                            if m.matched(path, is_dir).is_ignore() {
                                // Skip dirs (prunes subtree); for files just don't record —
                                // continue so the walker keeps processing siblings.
                                if is_dir {
                                    return WalkState::Skip;
                                } else {
                                    return WalkState::Continue; // don't push; move on
                                }
                            }
                        }

                        // Fetch metadata for size / mtime; skip entries we can't read.
                        let meta = match de.metadata() {
                            Ok(m) => m,
                            Err(_) => return WalkState::Continue,
                        };

                        // Regular files and directories only. A FIFO, socket or device node
                        // would otherwise be recorded as a size-0 `File` (so the size cap never
                        // trips) and the deep phase would `open()` it: a FIFO with no writer
                        // blocks forever, a device yields unbounded bytes. (Symlinks were
                        // already skipped above.)
                        let kind = if meta.is_dir() {
                            EntryKind::Dir
                        } else if meta.is_file() {
                            EntryKind::File
                        } else {
                            return WalkState::Continue;
                        };

                        // Reuse the directory classification computed above; classify files here
                        // (once, with the extension fallback) now that they've passed the
                        // ignore/size filters.
                        let hint = if is_dir {
                            dir_hint
                        } else {
                            classify(path).or_else(|| {
                                if meta.is_file() {
                                    classify_file_by_extension(path)
                                } else {
                                    None
                                }
                            })
                        };

                        // When opted in, NUL-sniff files so the deep phase can skip binaries.
                        // Ordinary read/permission failures remain fail-open. A safe-open refusal
                        // (non-regular file, symlink race, or unsupported platform) skips this
                        // entry so the deep phase cannot later block opening the rejected path.
                        let is_binary = if sniff_binary && meta.is_file() {
                            match file_is_binary(path) {
                                Ok(is_binary) => is_binary,
                                Err(e) if must_skip_after_safe_open_error(&e) => {
                                    return WalkState::Continue;
                                }
                                Err(_) => false,
                            }
                        } else {
                            false
                        };

                        sink.local.push(Entry {
                            path: path.to_path_buf(),
                            kind,
                            size: if meta.is_file() { meta.len() } else { 0 },
                            modified: meta.modified().ok(),
                            hint,
                            is_binary,
                        });
                        if sink.local.len() >= STREAM_BATCH_SIZE && !sink.flush() {
                            // Consumer is gone (on_batch errored/stopped) — stop the whole walk.
                            return WalkState::Quit;
                        }
                        WalkState::Continue
                    },
                )
            }
        });
        // All per-worker `tx` clones (and this outer one) drop here → the receiver disconnects
        // once the calling thread has drained everything already sent.
    });

    // Drain batches on the calling thread, which is free to touch non-Send state (e.g. a
    // `rusqlite::Connection`) that could never cross into the parallel walk's closures. On an
    // `on_batch` error, stop draining and drop `rx` so the walk threads' blocked `send`s fail and
    // the visitor Quits — no leaked or permanently-blocked worker thread.
    let mut result = Ok(());
    while let Ok(batch) = rx.recv() {
        if let Err(e) = on_batch(batch) {
            result = Err(e);
            break;
        }
    }
    drop(rx);
    walk_thread
        .join()
        .map_err(|_| anyhow::anyhow!("scan walk thread panicked"))?;
    result
}

/// Walk `root` and return all entries. A thin collector over [`walk_streaming`] — see it for the
/// (identical) gitignore / skip-dir / sensitive / symlink / classify-once semantics and the
/// bounded-memory streaming variant.
pub fn walk(root: &Path, cfg: &WalkConfig) -> anyhow::Result<Vec<Entry>> {
    let mut all = Vec::new();
    walk_streaming(root, cfg, |batch| {
        all.extend(batch);
        Ok(())
    })?;
    Ok(all)
}

/// Collect a walk while applying an entry predicate before directory descent and file yield.
pub fn walk_filtered(
    root: &Path,
    cfg: &WalkConfig,
    entry_filter: impl Fn(&Path, bool) -> bool + Send + Sync + 'static,
) -> anyhow::Result<Vec<Entry>> {
    let mut all = Vec::new();
    walk_streaming_filtered(root, cfg, std::sync::Arc::new(entry_filter), |batch| {
        all.extend(batch);
        Ok(())
    })?;
    Ok(all)
}

/// `entry` with its size/mtime re-read from disk. The deep phase takes this snapshot just before
/// it parses a file, so [`entry_changed_since_walk`] only flags edits made *during* that file's
/// own parse/embed, not edits made between the walk and the file's turn (those are parsed fresh).
pub fn refresh_entry(entry: &Entry) -> Entry {
    let mut fresh = entry.clone();
    if let Ok(meta) = std::fs::metadata(&entry.path) {
        fresh.size = meta.len();
        fresh.modified = meta.modified().ok();
    }
    fresh
}

/// True when the file behind `entry` no longer matches the size/mtime the walk recorded (or has
/// vanished). The deep phase parses and embeds a file long after the walk saw it; persisting that
/// result stamps chunks with the *persist* time, which would read as newer than an edit made
/// meanwhile and hide it from every later freshness check. Callers skip the write instead, so the
/// old rows stay older than the new mtime and the next pass re-indexes the file.
pub fn entry_changed_since_walk(entry: &Entry) -> bool {
    match std::fs::metadata(&entry.path) {
        Ok(meta) => meta.len() != entry.size || meta.modified().ok() != entry.modified,
        Err(_) => true,
    }
}

/// Check that a finished walk of `root` can be trusted as the complete live set under it, before
/// a caller prunes the index rows the walk didn't re-see.
///
/// [`walk_streaming`] is fail-open: a missing or unreadable root yields zero entries and `Ok`
/// (pack refresh relies on that to hand vanished files to `deep`). Pruning on such a walk would
/// delete the root's whole index — entries, chunks, summaries, edges — when its drive is merely
/// unmounted or a permission error is transient. Callers that prune (`indexa scan`, the web scan
/// phase) call this after the walk and skip the prune on `Err`.
///
/// `Err` when `root` can't be stat'ed, is a directory that can't be listed, or the walk saw
/// nothing at all: an existing root is always yielded as its own depth-0 entry, so
/// `entries_seen == 0` means it was unreadable while the walk ran, even if it is back by now.
pub fn ensure_walked_root_present(root: &Path, entries_seen: usize) -> anyhow::Result<()> {
    use anyhow::Context;
    let meta = std::fs::metadata(root)
        .with_context(|| format!("{} is missing or unreadable", root.display()))?;
    if meta.is_dir() {
        std::fs::read_dir(root).with_context(|| format!("{} can't be listed", root.display()))?;
    }
    if entries_seen == 0 {
        anyhow::bail!(
            "walking {} yielded nothing, not even the root itself — it was unreadable during the walk",
            root.display()
        );
    }
    Ok(())
}

/// The walk saw an empty directory where the index still has descendants.
#[derive(Debug, thiserror::Error)]
#[error(
    "{root} walked empty but the index holds {indexed_descendants} entries under it — \
         it may be an unmounted drive's empty mount point"
)]
pub struct ProtectedEmptyRoot {
    root: PathBuf,
    indexed_descendants: usize,
}

/// Second prune guard, for a root that exists and lists fine but walked (almost) empty while the
/// index holds rows beneath it — e.g. an unmounted drive whose empty mount-point directory is
/// still there. [`ensure_walked_root_present`] passes that case (the root itself is yielded), so
/// pruning would wipe the whole subtree. `indexed_descendants` is
/// `Store::count_descendants(root)` taken before the prune.
///
/// Returns [`ProtectedEmptyRoot`] when `root` is a directory, the walk saw only the root itself
/// (`entries_seen <= 1`), and the index still has rows below it. A genuinely emptied directory
/// is refused too: drop it explicitly with `indexa rm -r`.
/// A non-directory is also refused when the index holds descendants, since a replacement file
/// cannot establish what happened to the indexed directory.
pub fn ensure_walked_root_not_emptied(
    root: &Path,
    entries_seen: usize,
    indexed_descendants: usize,
) -> anyhow::Result<()> {
    if indexed_descendants == 0 {
        return Ok(());
    }
    if !root.is_dir() {
        anyhow::bail!(
            "{} is no longer a directory but the index still holds {indexed_descendants} entries under it",
            root.display()
        );
    }
    if entries_seen <= 1 {
        return Err(ProtectedEmptyRoot {
            root: root.to_path_buf(),
            indexed_descendants,
        }
        .into());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(target_os = "linux")]
    #[test]
    fn binary_sniff_does_not_block_on_fifo_replaced_after_metadata_check() {
        let dir = tempfile::tempdir().unwrap();
        let fifo = dir.path().join("race.fifo");
        let status = std::process::Command::new("mkfifo")
            .arg(&fifo)
            .status()
            .unwrap();
        assert!(status.success());
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let _ = tx.send(file_is_binary(&fifo));
        });
        let result = rx
            .recv_timeout(std::time::Duration::from_secs(1))
            .expect("FIFO open/read blocked instead of rejecting the opened non-regular fd");
        assert!(matches!(result, Err(e) if e.kind() == std::io::ErrorKind::InvalidInput));
        let binary = dir.path().join("binary.dat");
        std::fs::write(&binary, [0u8, 1, 2]).unwrap();
        let symlink = dir.path().join("swapped-link");
        std::os::unix::fs::symlink(&binary, &symlink).unwrap();
        assert!(
            file_is_binary(&symlink).is_err(),
            "binary sniff followed a final-component symlink"
        );
    }

    #[test]
    fn unsafe_safe_open_errors_skip_walk_entries_but_read_errors_remain_fail_open() {
        assert!(must_skip_after_safe_open_error(&std::io::Error::from(
            std::io::ErrorKind::InvalidInput
        )));
        assert!(must_skip_after_safe_open_error(&std::io::Error::from(
            std::io::ErrorKind::Unsupported
        )));
        assert!(!must_skip_after_safe_open_error(&std::io::Error::from(
            std::io::ErrorKind::PermissionDenied
        )));
        assert!(!must_skip_after_safe_open_error(&std::io::Error::from(
            std::io::ErrorKind::NotFound
        )));
        #[cfg(target_os = "linux")]
        assert!(must_skip_after_safe_open_error(
            &std::io::Error::from_raw_os_error(40)
        ));
    }

    #[test]
    fn walks_temp_dir() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("a.txt"), "hello").unwrap();
        std::fs::write(dir.path().join("b.txt"), "world").unwrap();
        std::fs::create_dir(dir.path().join("sub")).unwrap();
        std::fs::write(dir.path().join("sub").join("c.txt"), "!").unwrap();

        let entries = walk(dir.path(), &WalkConfig::default()).unwrap();
        let files: Vec<_> = entries
            .iter()
            .filter(|e| e.kind == EntryKind::File)
            .collect();
        assert_eq!(files.len(), 3);
    }

    #[test]
    fn prunes_node_modules() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("real.txt"), "keep me").unwrap();
        let nm = dir.path().join("node_modules");
        std::fs::create_dir(&nm).unwrap();
        std::fs::write(nm.join("dep.js"), "generated").unwrap();
        std::fs::create_dir(nm.join("nested")).unwrap();
        std::fs::write(nm.join("nested").join("more.js"), "more").unwrap();

        let entries = walk(dir.path(), &WalkConfig::default()).unwrap();
        // node_modules/ and its contents are pruned by WalkState::Skip + is_skip_dir.
        let has_dep = entries.iter().any(|e| e.path.ends_with("dep.js"));
        let has_nested = entries.iter().any(|e| e.path.ends_with("more.js"));
        let has_real = entries.iter().any(|e| e.path.ends_with("real.txt"));
        assert!(!has_dep, "node_modules contents must not be indexed");
        assert!(
            !has_nested,
            "nested node_modules contents must not be indexed"
        );
        assert!(has_real, "real files must still be indexed");
    }

    #[test]
    fn prunes_cargo_target_without_cachedir_tag() {
        // A Cargo `target/` whose `CACHEDIR.TAG` is absent (test fixtures, partial builds, copied
        // trees) must still be pruned — recognized by a sibling `Cargo.toml`. Regression for the
        // bug where 100k+ `.o`/`.bin` build artifacts were indexed and queued for summarization.
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("Cargo.toml"), "[package]\nname=\"x\"").unwrap();
        std::fs::write(dir.path().join("lib.rs"), "fn main() {}").unwrap();
        let tgt = dir.path().join("target").join("debug");
        std::fs::create_dir_all(&tgt).unwrap();
        std::fs::write(tgt.join("foo.o"), "binary").unwrap();
        std::fs::write(tgt.join("app.bin"), "binary").unwrap();
        // No CACHEDIR.TAG is written.

        let entries = walk(dir.path(), &WalkConfig::default()).unwrap();
        assert!(
            !entries.iter().any(|e| e.path.ends_with("foo.o")),
            "target/ build artifacts must not be indexed (no CACHEDIR.TAG, sibling Cargo.toml)"
        );
        assert!(
            !entries.iter().any(|e| e.path.ends_with("app.bin")),
            "target/ build artifacts must not be indexed"
        );
        assert!(
            entries.iter().any(|e| e.path.ends_with("lib.rs")),
            "real source files must still be indexed"
        );
    }

    #[test]
    fn prunes_vcs_cache_and_artifact_dirs() {
        // Nested `.gitignore` files are now honoured (nested per-dir, not just root),
        // AND build/VCS/cache directories are pruned by name via is_skip_dir so they
        // are excluded even without a .gitignore.
        let dir = tempfile::tempdir().unwrap();
        // Manifests that mark a recognized project, so the guarded build-dir rules
        // (Pods next to a Podfile, vendor next to go.mod, build next to a Makefile) fire.
        std::fs::write(dir.path().join("Cargo.toml"), "[package]\nname=\"x\"").unwrap();
        std::fs::write(dir.path().join("Podfile"), "platform :ios").unwrap();
        std::fs::write(dir.path().join("go.mod"), "module x").unwrap();
        std::fs::write(dir.path().join("Makefile"), "all:").unwrap();
        std::fs::write(dir.path().join("main.rs"), "fn main() {}").unwrap();

        let junk = [
            ".git",
            ".svn",
            ".hg",
            "node_modules",
            "target",
            "__pycache__",
            ".pytest_cache",
            ".mypy_cache",
            ".ruff_cache",
            ".tox",
            ".idea",
            ".dart_tool",
            "Pods",
            "vendor",
            "build",
        ];
        for j in junk {
            let d = dir.path().join(j).join("nested");
            std::fs::create_dir_all(&d).unwrap();
            std::fs::write(dir.path().join(j).join("junk.txt"), "artifact").unwrap();
            std::fs::write(d.join("deep.txt"), "deep artifact").unwrap();
        }

        let entries = walk(dir.path(), &WalkConfig::default()).unwrap();
        let leaked: Vec<&str> = junk
            .iter()
            .copied()
            .filter(|j| {
                let needle = format!("/{j}/");
                entries
                    .iter()
                    .any(|e| e.path.to_string_lossy().contains(&needle))
            })
            .collect();
        assert!(
            leaked.is_empty(),
            "these dirs leaked into the index: {leaked:?}"
        );
        assert!(
            entries.iter().any(|e| e.path.ends_with("main.rs")),
            "real source must still be indexed"
        );
    }

    #[test]
    fn respects_max_depth() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir(dir.path().join("sub")).unwrap();
        std::fs::write(dir.path().join("sub").join("deep.txt"), "deep").unwrap();

        let cfg = WalkConfig {
            max_depth: Some(1),
            ..Default::default()
        };
        let entries = walk(dir.path(), &cfg).unwrap();
        // depth=1 means only root + immediate children; deep.txt is at depth 2
        let has_deep = entries.iter().any(|e| e.path.ends_with("deep.txt"));
        assert!(!has_deep);
    }

    #[test]
    fn sniff_binary_flags_nul_files_only_when_enabled() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("code.rs"), "fn main() {}\n").unwrap();
        std::fs::write(dir.path().join("blob.bin"), [0u8, 1, 2, 0, 255]).unwrap();

        // Default (off): nothing is flagged — the walk stays metadata-only.
        let off = walk(dir.path(), &WalkConfig::default()).unwrap();
        assert!(
            off.iter().all(|e| !e.is_binary),
            "no file should be flagged when sniff_binary is off"
        );
        // The binary is still RECORDED (metadata preserved), just not flagged.
        assert!(off.iter().any(|e| e.path.ends_with("blob.bin")));

        // On: the NUL blob is flagged; the text file is not.
        let cfg = WalkConfig {
            sniff_binary: true,
            ..Default::default()
        };
        let on = walk(dir.path(), &cfg).unwrap();
        let bin = on.iter().find(|e| e.path.ends_with("blob.bin")).unwrap();
        let code = on.iter().find(|e| e.path.ends_with("code.rs")).unwrap();
        assert!(bin.is_binary, "NUL file must be flagged binary");
        assert!(!code.is_binary, "text file must not be flagged");
    }

    #[test]
    fn should_index_file_applies_scan_policy() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().to_path_buf();
        let roots = vec![root.clone()];
        let matchers = build_scan_matchers(&roots, true, &["*.log".to_string()], true);

        let write = |p: &Path| {
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(p, "x").unwrap();
        };
        let cap = Some(DEFAULT_MAX_FILESIZE);

        // A normal source file is indexed.
        let ok = root.join("src/main.rs");
        write(&ok);
        assert!(should_index_file(&ok, &roots, false, cap, &matchers));

        // Build artifacts / VCS internals are skipped (name fast-path + classify path).
        let git = root.join(".git/objects/ab");
        write(&git);
        assert!(!should_index_file(&git, &roots, false, cap, &matchers));
        let nm = root.join("node_modules/pkg/index.js");
        write(&nm);
        assert!(!should_index_file(&nm, &roots, false, cap, &matchers));

        // A `[scan] ignore` / gitignore match is skipped.
        let log = root.join("app.log");
        write(&log);
        assert!(!should_index_file(&log, &roots, false, cap, &matchers));

        // Oversized files are skipped.
        assert!(!should_index_file(&ok, &roots, false, Some(0), &matchers));

        // Secret files (`.env`, `id_rsa`, `*.pem`) are metadata-only by default, but indexed
        // when the caller opts into sensitive content.
        let env = root.join("service/.env");
        write(&env);
        assert!(!should_index_file(&env, &roots, false, cap, &matchers));
        assert!(should_index_file(&env, &roots, true, cap, &matchers));
        let key = root.join("deploy/id_rsa");
        write(&key);
        assert!(!should_index_file(&key, &roots, false, cap, &matchers));
        // A Keynote deck (`.key`) is NOT a secret and stays indexable.
        let deck = root.join("talks/deck.key");
        write(&deck);
        assert!(should_index_file(&deck, &roots, false, cap, &matchers));
    }

    #[test]
    fn is_sensitive_file_flags_secrets_not_keynote() {
        assert!(is_sensitive_file(Path::new("/p/.env")));
        assert!(is_sensitive_file(Path::new("/p/.env.production")));
        assert!(is_sensitive_file(Path::new("/p/deploy.pem")));
        assert!(is_sensitive_file(Path::new("/p/id_ed25519")));
        assert!(!is_sensitive_file(Path::new("/p/deck.key")));
        assert!(!is_sensitive_file(Path::new("/p/src/main.rs")));
    }

    #[cfg(unix)]
    #[test]
    fn walk_skips_symlinks_that_escape_the_root() {
        use std::os::unix::fs::symlink;
        // An out-of-root secret, reachable only via a link.
        let outside = tempfile::tempdir().unwrap();
        let secret = outside.path().join("id_rsa");
        std::fs::write(&secret, "-----BEGIN OPENSSH PRIVATE KEY-----\n").unwrap();

        let root = tempfile::tempdir().unwrap();
        std::fs::write(root.path().join("real.rs"), "fn main() {}").unwrap();
        // Innocuously named so the name-based deny-list can't catch it — only is_symlink() can.
        symlink(&secret, root.path().join("notes.rs")).unwrap();

        let entries = walk(root.path(), &WalkConfig::default()).unwrap();
        assert!(
            entries.iter().any(|e| e.path.ends_with("real.rs")),
            "the real file must be indexed"
        );
        assert!(
            !entries.iter().any(|e| e.path.ends_with("notes.rs")),
            "the escaping symlink must NOT be indexed"
        );
    }

    #[cfg(unix)]
    #[test]
    fn should_index_file_rejects_symlinks() {
        use std::os::unix::fs::symlink;
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().to_path_buf();
        let target = root.join("target.rs");
        std::fs::write(&target, "x").unwrap();
        let link = root.join("link.rs");
        symlink(&target, &link).unwrap();
        let roots = vec![root.clone()];
        let matchers = build_scan_matchers(&roots, false, &[], true);
        let cap = Some(DEFAULT_MAX_FILESIZE);
        assert!(should_index_file(&target, &roots, false, cap, &matchers));
        assert!(!should_index_file(&link, &roots, false, cap, &matchers));
    }

    #[test]
    fn respects_gitignore() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join(".gitignore"), "secret.txt\nbuild/\n").unwrap();
        std::fs::write(dir.path().join("keep.rs"), "kept").unwrap();
        std::fs::write(dir.path().join("secret.txt"), "ignored").unwrap();
        let build = dir.path().join("build");
        std::fs::create_dir(&build).unwrap();
        std::fs::write(build.join("out.o"), "artifact").unwrap();

        let entries = walk(dir.path(), &WalkConfig::default()).unwrap();
        assert!(
            entries.iter().any(|e| e.path.ends_with("keep.rs")),
            "non-ignored files are still indexed"
        );
        assert!(
            !entries.iter().any(|e| e.path.ends_with("secret.txt")),
            ".gitignore'd file must be skipped"
        );
        assert!(
            !entries.iter().any(|e| e.path.ends_with("out.o")),
            ".gitignore'd directory's contents must be skipped"
        );

        // With respect_gitignore off, the ignored entries reappear.
        let cfg = WalkConfig {
            respect_gitignore: false,
            ..Default::default()
        };
        let entries = walk(dir.path(), &cfg).unwrap();
        assert!(entries.iter().any(|e| e.path.ends_with("secret.txt")));
    }

    #[test]
    fn respects_config_ignore_patterns() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("app.rs"), "code").unwrap();
        std::fs::write(dir.path().join("debug.log"), "noise").unwrap();
        let vendor = dir.path().join("vendor");
        std::fs::create_dir(&vendor).unwrap();
        std::fs::write(vendor.join("lib.rs"), "third party").unwrap();

        let cfg = WalkConfig {
            respect_gitignore: false,
            ignore: vec!["*.log".into(), "vendor/".into()],
            ..Default::default()
        };
        let entries = walk(dir.path(), &cfg).unwrap();
        assert!(entries.iter().any(|e| e.path.ends_with("app.rs")));
        assert!(
            !entries.iter().any(|e| e.path.ends_with("debug.log")),
            "config `ignore` glob must skip *.log"
        );
        assert!(
            !entries.iter().any(|e| e.path.ends_with("lib.rs")),
            "config `ignore` must skip vendor/ contents"
        );
    }

    #[test]
    fn max_filesize_skips_large_files() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("small.txt"), "tiny").unwrap();
        // Write a file just above the 5-byte cap.
        std::fs::write(dir.path().join("big.bin"), "123456").unwrap();

        let cfg = WalkConfig {
            max_filesize: Some(5),
            ..Default::default()
        };
        let entries = walk(dir.path(), &cfg).unwrap();
        assert!(entries.iter().any(|e| e.path.ends_with("small.txt")));
        assert!(
            !entries.iter().any(|e| e.path.ends_with("big.bin")),
            "files above max_filesize must be skipped"
        );
    }

    #[test]
    fn is_sensitive_dir_recognizes_credential_stores() {
        use std::path::PathBuf;
        // Classified DeepScanPolicy::Sensitive by surface::classify (path-contains predicates,
        // independent of the real home dir) — pruned from the walk unless include_sensitive.
        assert!(is_sensitive_dir(&PathBuf::from(
            "/Users/x/Library/Keychains"
        )));
        assert!(is_sensitive_dir(&PathBuf::from(
            "/Users/x/Library/Application Support/Google/Chrome"
        )));
        assert!(is_sensitive_dir(&PathBuf::from(
            "/Users/x/Library/Application Support/Firefox"
        )));
        // A normal code dir is not sensitive.
        assert!(!is_sensitive_dir(&PathBuf::from("/Users/x/projects/myapp")));
    }

    #[test]
    fn indexaignore_excludes_matched_paths() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("keep.txt"), "keep").unwrap();
        std::fs::write(dir.path().join("noisy.txt"), "noise").unwrap();
        std::fs::write(dir.path().join(CUSTOM_IGNORE_FILENAME), "noisy.txt\n").unwrap();

        let entries = walk(dir.path(), &WalkConfig::default()).unwrap();
        assert!(entries.iter().any(|e| e.path.ends_with("keep.txt")));
        assert!(
            !entries.iter().any(|e| e.path.ends_with("noisy.txt")),
            ".indexaignore patterns must exclude matched files"
        );
    }

    #[test]
    fn indexaignore_reincludes_gitignored_path() {
        // The killer use case: `!` re-include a path .gitignore excludes, without touching git
        // behavior. .indexaignore is added last (highest precedence) so its `!` line wins.
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join(".gitignore"), "generated/\n").unwrap();
        let gen_dir = dir.path().join("generated");
        std::fs::create_dir(&gen_dir).unwrap();
        std::fs::write(gen_dir.join("docs.md"), "generated docs").unwrap();
        std::fs::write(
            dir.path().join(CUSTOM_IGNORE_FILENAME),
            "!generated/\n!generated/docs.md\n",
        )
        .unwrap();

        let entries = walk(dir.path(), &WalkConfig::default()).unwrap();
        assert!(
            entries.iter().any(|e| e.path.ends_with("docs.md")),
            ".indexaignore `!` re-include must beat .gitignore's exclusion"
        );
    }

    #[test]
    fn indexaignore_never_reincludes_an_always_skip_dir() {
        // is_skip_dir (ALWAYS_SKIP_DIR_NAMES) is a separate, unconditional gate in the walk
        // callback, checked BEFORE the combined ignore matcher — a `.indexaignore` re-include
        // must NOT resurrect it. The real `is_sensitive_dir` credential-store predicates
        // (`.ssh`/`.gnupg`: home_subdir, real-home-only; Keychains/browser profiles:
        // path_contains with a forward-slash fragment, not portable to a Windows path
        // separator) aren't independently testable under a tempdir on every CI OS — but they
        // sit at the exact same unconditional pre-ignore-matcher gate this test exercises via
        // is_skip_dir, so the property (some prunes can't be defeated by .indexaignore) is
        // covered either way.
        let dir = tempfile::tempdir().unwrap();
        let nm = dir.path().join("node_modules");
        std::fs::create_dir(&nm).unwrap();
        std::fs::write(nm.join("dep.js"), "generated").unwrap();
        std::fs::write(dir.path().join(CUSTOM_IGNORE_FILENAME), "!node_modules/\n").unwrap();

        let entries = walk(dir.path(), &WalkConfig::default()).unwrap();
        assert!(
            !entries.iter().any(|e| e.path.ends_with("dep.js")),
            ".indexaignore must not be able to re-include an always-skip dir"
        );
    }

    #[test]
    fn indexaignore_disabled_by_custom_ignore_false() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("noisy.txt"), "noise").unwrap();
        std::fs::write(dir.path().join(CUSTOM_IGNORE_FILENAME), "noisy.txt\n").unwrap();

        let cfg = WalkConfig {
            custom_ignore: false,
            ..Default::default()
        };
        let entries = walk(dir.path(), &cfg).unwrap();
        assert!(
            entries.iter().any(|e| e.path.ends_with("noisy.txt")),
            "custom_ignore = false must disable .indexaignore entirely"
        );
    }

    #[test]
    fn walk_is_thread_count_invariant_and_still_prunes() {
        // D6: per-thread accumulators + classify-once must not change the walk output. The set of
        // entries is identical at any thread count, and build-artifact/VCS dirs are still pruned.
        let dir = tempfile::tempdir().unwrap();
        // Spread files across nested dirs so multiple workers have real, overlapping work.
        for i in 0..40 {
            let sub = dir.path().join(format!("pkg{}", i % 8));
            std::fs::create_dir_all(&sub).unwrap();
            std::fs::write(sub.join(format!("f{i}.rs")), "fn x() {}").unwrap();
        }
        // A build-artifact dir (target/ next to Cargo.toml → classified Skip) + a VCS dir (name
        // fast-path). Both must be pruned by the single classify.
        std::fs::write(dir.path().join("Cargo.toml"), "[package]\nname=\"x\"").unwrap();
        let tgt = dir.path().join("target").join("debug");
        std::fs::create_dir_all(&tgt).unwrap();
        std::fs::write(tgt.join("app.o"), "obj").unwrap();
        let git = dir.path().join(".git");
        std::fs::create_dir_all(&git).unwrap();
        std::fs::write(git.join("HEAD"), "ref: x").unwrap();

        let sorted_paths = |threads: Option<usize>| -> Vec<String> {
            let cfg = WalkConfig {
                threads,
                ..WalkConfig::default()
            };
            let mut v: Vec<String> = walk(dir.path(), &cfg)
                .unwrap()
                .into_iter()
                .map(|e| e.path.to_string_lossy().into_owned())
                .collect();
            v.sort();
            v
        };

        let one = sorted_paths(Some(1));
        let many = sorted_paths(Some(8));
        assert_eq!(
            one, many,
            "walk output must be independent of thread count (no dropped/duplicated entries)"
        );
        assert!(
            !one.iter()
                .any(|p| p.contains("/target") || p.contains("/.git")),
            "build-artifact + VCS dirs and their contents are pruned by the single classify"
        );
        assert!(
            one.iter().filter(|p| p.ends_with(".rs")).count() == 40,
            "all 40 real source files kept"
        );
    }

    #[test]
    fn walk_streaming_matches_walk_and_propagates_error() {
        // D5: the streaming walk must yield the same entry SET as the collecting `walk()` (which
        // now delegates to it), invoke the callback at least once, and propagate a callback error
        // out (stopping the walk cleanly — no hang, no panic, no leaked thread).
        let dir = tempfile::tempdir().unwrap();
        for i in 0..30 {
            std::fs::write(dir.path().join(format!("f{i}.rs")), "fn x() {}").unwrap();
        }
        let cfg = WalkConfig::default();

        let mut streamed: Vec<String> = Vec::new();
        let mut batches = 0usize;
        walk_streaming(dir.path(), &cfg, |batch| {
            batches += 1;
            streamed.extend(
                batch
                    .into_iter()
                    .map(|e| e.path.to_string_lossy().into_owned()),
            );
            Ok(())
        })
        .unwrap();
        streamed.sort();

        let mut collected: Vec<String> = walk(dir.path(), &cfg)
            .unwrap()
            .into_iter()
            .map(|e| e.path.to_string_lossy().into_owned())
            .collect();
        collected.sort();

        assert_eq!(
            streamed, collected,
            "walk_streaming yields the same entry set as walk()"
        );
        assert!(batches >= 1, "the callback received at least one batch");

        // A callback error stops the walk and propagates (the blocked walk threads unwind cleanly).
        let err = walk_streaming(dir.path(), &cfg, |_batch| {
            Err(anyhow::anyhow!("consumer stopped"))
        });
        assert!(
            err.is_err(),
            "an on_batch error must propagate out of walk_streaming"
        );
    }

    #[test]
    fn walk_streaming_flushes_batches_smaller_than_stream_batch_size() {
        // The tree has far fewer entries than STREAM_BATCH_SIZE — this only exercises the Drop
        // flush path (never the len() >= STREAM_BATCH_SIZE mid-walk flush), so it pins that a
        // small tree still fully arrives via on_batch instead of being silently dropped.
        let dir = tempfile::tempdir().unwrap();
        for i in 0..5 {
            std::fs::write(dir.path().join(format!("f{i}.rs")), "fn x() {}").unwrap();
        }
        let mut count = 0usize;
        walk_streaming(dir.path(), &WalkConfig::default(), |batch| {
            // Count files only — the walk also yields the root directory itself as one entry.
            count += batch.iter().filter(|e| e.kind == EntryKind::File).count();
            Ok(())
        })
        .unwrap();
        assert_eq!(count, 5, "every entry must arrive despite no full batch");
    }

    #[test]
    fn walk_streaming_flushes_mid_walk_past_stream_batch_size() {
        // The load-bearing case the two tests above don't reach: with MORE than
        // STREAM_BATCH_SIZE entries, a worker must flush a full batch to `on_batch` mid-walk (the
        // `sink.local.len() >= STREAM_BATCH_SIZE` branch), not just once via Drop at the end — that
        // branch is the entire point of the streaming/bounded-memory change. `threads: Some(1)`
        // makes this deterministic (a single worker accumulates in one Vec, so it must cross the
        // threshold and flush at least once before the walk finishes).
        let dir = tempfile::tempdir().unwrap();
        let n = STREAM_BATCH_SIZE + 100;
        for i in 0..n {
            std::fs::write(dir.path().join(format!("f{i}.rs")), "fn x() {}").unwrap();
        }
        let cfg = WalkConfig {
            threads: Some(1),
            ..WalkConfig::default()
        };

        let mut total = 0usize;
        let mut batches = 0usize;
        walk_streaming(dir.path(), &cfg, |batch| {
            // Count files only — the walk also yields the root directory itself as one entry.
            total += batch.iter().filter(|e| e.kind == EntryKind::File).count();
            batches += 1;
            Ok(())
        })
        .unwrap();

        assert_eq!(total, n, "every entry must arrive, split across batches");
        assert!(
            batches >= 2,
            "more than STREAM_BATCH_SIZE entries with one worker must flush mid-walk, not just \
             once via Drop at the end (got {batches} batch(es))"
        );
    }

    #[test]
    fn missing_root_walks_empty_and_fails_the_prune_guard() {
        // The walk stays fail-open (pack refresh hands vanished paths to `deep`), so the guard is
        // what stops a scan from pruning an unmounted root's whole index.
        let dir = tempfile::tempdir().unwrap();
        let gone = dir.path().join("unmounted-drive");
        let entries = walk(&gone, &WalkConfig::default()).unwrap();
        assert!(entries.is_empty());
        let err = ensure_walked_root_present(&gone, entries.len()).unwrap_err();
        assert!(
            format!("{err:#}").contains("missing or unreadable"),
            "{err:#}"
        );
    }

    #[test]
    fn prune_guard_accepts_walked_dir_and_file_roots() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("a.txt");
        std::fs::write(&file, "hello").unwrap();

        let entries = walk(dir.path(), &WalkConfig::default()).unwrap();
        ensure_walked_root_present(dir.path(), entries.len()).unwrap();
        let entries = walk(&file, &WalkConfig::default()).unwrap();
        ensure_walked_root_present(&file, entries.len()).unwrap();
    }

    #[test]
    fn entry_changed_since_walk_detects_edits_and_removal() {
        let dir = tempfile::tempdir().unwrap();
        let f = dir.path().join("a.txt");
        std::fs::write(&f, "one").unwrap();
        let entry = walk(&f, &WalkConfig::default()).unwrap().remove(0);
        assert!(!entry_changed_since_walk(&entry));
        std::fs::write(&f, "longer content").unwrap();
        assert!(entry_changed_since_walk(&entry), "size changed");
        let entry = walk(&f, &WalkConfig::default()).unwrap().remove(0);
        // Same size, later mtime.
        std::fs::write(&f, "LONGER CONTENT").unwrap();
        let later = std::time::SystemTime::now() + std::time::Duration::from_secs(5);
        std::fs::File::options()
            .write(true)
            .open(&f)
            .unwrap()
            .set_modified(later)
            .unwrap();
        assert!(entry_changed_since_walk(&entry), "mtime changed");
        std::fs::remove_file(&f).unwrap();
        assert!(entry_changed_since_walk(&entry), "removed");
    }

    #[test]
    fn emptied_guard_rejects_empty_walk_over_non_empty_index() {
        let dir = tempfile::tempdir().unwrap();
        let err = ensure_walked_root_not_emptied(dir.path(), 1, 5).unwrap_err();
        assert!(format!("{err:#}").contains("walked empty"), "{err:#}");
        // Nothing indexed below, or a real walk: fine.
        ensure_walked_root_not_emptied(dir.path(), 1, 0).unwrap();
        ensure_walked_root_not_emptied(dir.path(), 4, 5).unwrap();
        // A file root is safe only when it has no indexed descendants to lose.
        let file = dir.path().join("a.txt");
        std::fs::write(&file, "x").unwrap();
        ensure_walked_root_not_emptied(&file, 1, 0).unwrap();
        let err = ensure_walked_root_not_emptied(&file, 1, 5).unwrap_err();
        assert!(err.to_string().contains("no longer a directory"));
        assert!(!err.is::<ProtectedEmptyRoot>());
    }

    #[test]
    fn prune_guard_rejects_an_empty_walk_even_if_the_root_is_back() {
        // A drive that was unmounted during the walk and remounted before the check: the walk saw
        // nothing, so its result is not the live set even though the root exists now.
        let dir = tempfile::tempdir().unwrap();
        let err = ensure_walked_root_present(dir.path(), 0).unwrap_err();
        assert!(format!("{err:#}").contains("yielded nothing"), "{err:#}");
    }

    #[cfg(unix)]
    #[test]
    fn prune_guard_rejects_an_unlistable_root() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("locked");
        std::fs::create_dir(&root).unwrap();
        std::fs::write(root.join("a.txt"), "hello").unwrap();
        std::fs::set_permissions(&root, std::fs::Permissions::from_mode(0o000)).unwrap();
        // Running as root ignores the mode bits — nothing to test then.
        let listable = std::fs::read_dir(&root).is_ok();
        let entries = walk(&root, &WalkConfig::default()).unwrap();
        let guard = ensure_walked_root_present(&root, entries.len());
        std::fs::set_permissions(&root, std::fs::Permissions::from_mode(0o755)).unwrap();
        if listable {
            return;
        }
        let err = guard.unwrap_err();
        assert!(format!("{err:#}").contains("can't be listed"), "{err:#}");
    }

    #[test]
    fn is_sensitive_path_flags_secret_files_and_credential_dirs_below_root() {
        let roots = vec![PathBuf::from("/home/u/proj"), PathBuf::from("/Users/u")];
        assert!(is_sensitive_path(Path::new("/home/u/proj/.env"), &roots));
        assert!(is_sensitive_path(
            Path::new("/home/u/proj/deploy.pem"),
            &roots
        ));
        // A credential store between the file and its root (a path-based rule; the `~/.ssh`-style
        // rules key on the live home dir, so they aren't portable in a test).
        assert!(is_sensitive_path(
            Path::new("/Users/u/Library/Keychains/login.keychain-db"),
            &roots
        ));
        assert!(!is_sensitive_path(
            Path::new("/home/u/proj/src/main.rs"),
            &roots
        ));
        assert!(!is_sensitive_path(
            Path::new("/home/u/proj/talks/deck.key"),
            &roots
        ));
    }

    /// M1 (second pass): a FIFO in an indexed tree must be skipped, not recorded as a size-0
    /// `File` that the deep phase would later `open()` (blocking forever without a writer). The
    /// walk runs on a thread with a timeout so a regression fails rather than hangs.
    #[cfg(unix)]
    #[test]
    fn walk_and_should_index_file_skip_fifos() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().to_path_buf();
        let real = root.join("real.txt");
        std::fs::write(&real, "hello").unwrap();
        let fifo = root.join("pipe.txt");
        let st = std::process::Command::new("mkfifo")
            .arg(&fifo)
            .status()
            .expect("mkfifo is available on unix");
        assert!(st.success());

        for sniff_binary in [false, true] {
            let cfg = WalkConfig {
                sniff_binary,
                ..WalkConfig::default()
            };
            let (tx, rx) = std::sync::mpsc::channel();
            let walk_root = root.clone();
            std::thread::spawn(move || {
                let _ = tx.send(walk(&walk_root, &cfg));
            });
            let entries = rx
                .recv_timeout(std::time::Duration::from_secs(10))
                .expect("walk hung on a FIFO")
                .unwrap();
            assert!(
                entries.iter().any(|e| e.path == real),
                "the regular file must still be walked"
            );
            assert!(
                !entries.iter().any(|e| e.path == fifo),
                "a FIFO must not be recorded as a file entry (sniff_binary={sniff_binary})"
            );
        }

        let roots = vec![root.clone()];
        let matchers = build_scan_matchers(&roots, false, &[], true);
        let cap = Some(DEFAULT_MAX_FILESIZE);
        assert!(should_index_file(&real, &roots, false, cap, &matchers));
        assert!(
            !should_index_file(&fifo, &roots, false, cap, &matchers),
            "a watcher event on a FIFO must not be indexed"
        );
        // A path that vanished keeps the previous (permissive) answer; the parse fails cleanly.
        assert!(should_index_file(
            &root.join("gone.txt"),
            &roots,
            false,
            cap,
            &matchers
        ));
    }
}
