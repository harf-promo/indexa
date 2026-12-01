use anyhow::Result;
use indexa_core::{
    config::{parse_reindex_interval, Config},
    store::Store,
    walker::ProtectedEmptyRoot,
};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use super::cmd_index;
use super::helpers::{now_unix, require_index_db, select_summary_models};
use super::scan::root_still_walks_empty;

/// Default re-index interval when `--auto-reindex` is passed but `[scan] auto_reindex`
/// is `off`/unset — a week is a sane "keep it fresh" cadence without being aggressive.
const DEFAULT_REINDEX_SECS: u64 = 7 * 86_400;

/// `[scan] auto_reindex` value that activates 3.3's continuous git-poll mode.
const GIT_POLL_MODE: &str = "git-poll";

/// Indexed roots whose newest deep-indexed content is older than `interval_secs`.
/// Roots that have never been deep-indexed (no chunks) are skipped — auto-reindex
/// refreshes existing context, it doesn't deep-index something the user never did.
fn stale_roots(store: &Store, interval_secs: u64, now: i64) -> Result<Vec<String>> {
    let cutoff = now - interval_secs as i64;
    let mut stale = Vec::new();
    for root in store.root_paths()? {
        if let Some(ts) = store.last_indexed_at_for_root(&root)? {
            if ts < cutoff {
                stale.push(root);
            }
        }
    }
    Ok(stale)
}

/// Re-index every stale root (incremental scan→deep→summarize) before the worker
/// starts draining. Runs to completion synchronously; per-root failures only warn.
async fn run_auto_reindex(db_path: &std::path::Path, cfg: &Config) -> Result<()> {
    let interval = parse_reindex_interval(&cfg.scan.auto_reindex).unwrap_or_else(|| {
        println!(
            "auto-reindex: [scan] auto_reindex is \"{}\"; using the default 7d interval.",
            cfg.scan.auto_reindex
        );
        DEFAULT_REINDEX_SECS
    });
    let stale = {
        let store = Store::open(db_path)?;
        stale_roots(&store, interval, now_unix())?
    };
    if stale.is_empty() {
        println!("auto-reindex: all indexed roots are current (interval {interval}s). Nothing to refresh.");
        return Ok(());
    }
    println!(
        "auto-reindex: {} root(s) older than {interval}s — refreshing:",
        stale.len()
    );
    for root in &stale {
        println!("  ↻ {root}");
    }
    for root in stale {
        // Reuse the one-shot pipeline; it's incremental (deep skips unchanged files,
        // summarize refreshes stale summaries). A failure on one root must not abort
        // the others or the worker.
        if let Err(e) = cmd_index(
            vec![root.clone()],
            None,
            None, // defer to [describer] mode, same as every other auto-reindex trigger
            None,
            false,
            false, // contextual_prefix off here; config [describer] contextual_prefix still applies
            true,  // yes: worker already resolved the root; skip the huge-root guard
            cfg,
        )
        .await
        {
            eprintln!("auto-reindex: failed to refresh {root}: {e:#}");
        }
    }
    Ok(())
}

/// 5s + 1s per 500 indexed entries, capped at 60s (3.3) — the bigger the index, the more
/// expensive a false-positive reindex trigger, so poll a bit less eagerly at scale.
fn git_poll_interval_secs(entry_count: u64) -> u64 {
    (5 + entry_count / 500).min(60)
}

/// `git rev-parse HEAD` + `git status --porcelain --untracked-files=no`, concatenated — a
/// state fingerprint that changes whenever HEAD moves (commit/checkout/merge) or the tracked
/// working tree gets dirty. Shells out (no git2 dependency), mirroring
/// `indexa_core::gitdiff`/`cochange`. `None` when `root` isn't inside a git work tree
/// (missing `git`, not a repo, or the command fails) — the caller falls back to interval-based
/// staleness for that root. Uses `git`'s own resolution rather than assuming a plain
/// `<root>/.git/HEAD` layout, since `root` may be a worktree, a submodule, or a subdirectory
/// of the repo — the same class of path-relativity trap as `cochange.rs`'s
/// `--name-only` (see [[feedback-git-log-path-scoping]] in project memory).
fn git_state_hash(root: &Path) -> Option<String> {
    let root_str = root.to_str()?;
    let run = |args: &[&str]| -> Option<String> {
        let out = indexa_core::gitcmd::git_command()
            .arg("-C")
            .arg(root_str)
            .args(args)
            .output()
            .ok()?;
        if !out.status.success() {
            return None;
        }
        Some(String::from_utf8_lossy(&out.stdout).trim().to_owned())
    };
    // rev-parse HEAD both gives the commit fingerprint and confirms `root` is actually
    // inside a git work tree with at least one commit — fails cleanly otherwise.
    let head = run(&["rev-parse", "HEAD"])?;
    let dirty = run(&["status", "--porcelain", "--untracked-files=no"]).unwrap_or_default();
    // The status text alone is identical for a second edit to an already-dirty file (` M a.txt`
    // before and after), which would hide it indefinitely: fold each dirty file's size + mtime in.
    let top = run(&["rev-parse", "--show-toplevel"]).unwrap_or_default();
    let raw = indexa_core::gitcmd::git_command()
        .arg("-C")
        .arg(root_str)
        .args([
            "status",
            "--porcelain",
            "-z",
            "--untracked-files=no",
            "--",
            ".",
        ])
        .output()
        .ok()
        .filter(|o| o.status.success())
        .map(|o| String::from_utf8_lossy(&o.stdout).into_owned())
        .unwrap_or_default();
    let content = dirty_content_fingerprint(Path::new(&top), &raw);
    Some(format!("{head}:{dirty}:{content}"))
}

/// Size + mtime of every path named by `git status --porcelain -z` output, relative to the repo
/// top-level `top`. A rename/copy entry is followed by its source path, which is skipped. A
/// missing file (deleted) contributes just its name.
fn dirty_content_fingerprint(top: &Path, porcelain_z: &str) -> String {
    let mut out = String::new();
    let mut fields = porcelain_z.split('\0').filter(|f| !f.is_empty());
    while let Some(field) = fields.next() {
        let (status, path) = field.split_at(field.len().min(3));
        if status.starts_with(['R', 'C']) || status[..status.len().min(2)].ends_with(['R', 'C']) {
            fields.next(); // original path of the rename/copy
        }
        out.push_str(path);
        if let Ok(meta) = std::fs::metadata(top.join(path)) {
            let mtime = meta
                .modified()
                .ok()
                .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                .map_or(0, |d| d.as_nanos());
            out.push_str(&format!("@{}:{mtime}", meta.len()));
        }
        out.push(';');
    }
    out
}

/// Whether `root`'s indexed content hasn't been refreshed within the default staleness
/// window (`stale_roots`, which also skips roots that were never deep-indexed). Used both
/// by the non-git interval fallback below, and by `run_git_poll` to decide whether a git
/// root's FIRST-seen-this-run baseline needs an initial reindex.
fn root_is_stale(db_path: &Path, root: &str) -> bool {
    Store::open(db_path)
        .and_then(|store| stale_roots(&store, DEFAULT_REINDEX_SECS, now_unix()))
        .map(|stale| stale.iter().any(|r| r == root))
        .unwrap_or(false)
}

#[derive(Default)]
enum PollBaseline {
    #[default]
    Unseen,
    Indexed(String),
    ProtectedEmpty(Option<String>),
    // The change that ended a deferral must still be retried if the refresh fails.
    RetryAfterProtection(Option<String>),
    // A fallback refresh after protection did not have a Git fingerprint to compare.
    AwaitingGit,
}

async fn poll_root(
    db_path: &Path,
    root: &str,
    baseline: &mut PollBaseline,
    cfg: &Config,
    refresh: impl std::future::Future<Output = Result<()>>,
) {
    let path = Path::new(root);
    let hash = git_state_hash(path);
    let reason = match (&*baseline, &hash) {
        (PollBaseline::ProtectedEmpty(previous), _)
            if *previous == hash && root_still_walks_empty(path, cfg).unwrap_or(false) =>
        {
            return;
        }
        (PollBaseline::ProtectedEmpty(_), _) => "changed after a protected scan",
        (PollBaseline::RetryAfterProtection(_), _) => "retrying after a protected scan",
        (PollBaseline::AwaitingGit, Some(_)) => "Git became available after a fallback refresh",
        (PollBaseline::Indexed(previous), Some(current)) if previous != current => {
            "changed (HEAD moved or tree dirty)"
        }
        (PollBaseline::Indexed(_), Some(_)) => return,
        // A stale root can have changed while the worker was down. Refresh it before
        // adopting the first git observation as the baseline.
        (PollBaseline::Unseen, Some(_)) if root_is_stale(db_path, root) => {
            "stale on worker start (before establishing a baseline)"
        }
        (PollBaseline::Unseen, Some(current)) => {
            *baseline = PollBaseline::Indexed(current.clone());
            return;
        }
        (_, None) if root_is_stale(db_path, root) => "stale (interval fallback)",
        (_, None) => return,
    };

    println!("git-poll: {root} {reason} — refreshing.");
    match refresh.await {
        Ok(()) => match (hash, &mut *baseline) {
            (Some(hash), _) => *baseline = PollBaseline::Indexed(hash),
            (
                None,
                PollBaseline::ProtectedEmpty(previous)
                | PollBaseline::RetryAfterProtection(previous),
            ) => {
                *baseline = previous
                    .take()
                    .map_or(PollBaseline::AwaitingGit, PollBaseline::Indexed);
            }
            (None, _) => {}
        },
        Err(e) if e.is::<ProtectedEmptyRoot>() => {
            eprintln!("git-poll: deferred refresh for {root}: {e:#}");
            *baseline = PollBaseline::ProtectedEmpty(hash);
        }
        Err(e) => {
            eprintln!("git-poll: failed to refresh {root}: {e:#}");
            if let PollBaseline::ProtectedEmpty(previous) = baseline {
                *baseline = PollBaseline::RetryAfterProtection(previous.take());
            }
            // Keep the previous baseline so a real failure is retried on the next poll.
        }
    }
}

/// Watch indexed git roots at an adaptive interval. Non-git roots use the staleness check.
/// A protected-empty refusal defers only that observation, leaving other errors retryable.
async fn run_git_poll(db_path: PathBuf, cfg: Config) {
    let mut baselines = HashMap::new();
    loop {
        let snapshot = Store::open(&db_path).and_then(|store| {
            let roots = store.root_paths()?;
            let entry_count = store.entry_count()?;
            Ok((roots, entry_count))
        });
        let (roots, entry_count) = match snapshot {
            Ok(v) => v,
            Err(e) => {
                eprintln!("git-poll: could not read the index ({e:#}); retrying in 30s.");
                tokio::time::sleep(std::time::Duration::from_secs(30)).await;
                continue;
            }
        };

        let mut current = HashMap::with_capacity(roots.len());
        for root in roots {
            let mut baseline = baselines.remove(&root).unwrap_or_default();
            poll_root(
                &db_path,
                &root,
                &mut baseline,
                &cfg,
                cmd_index(
                    vec![root.clone()],
                    None,
                    None, // defer to [describer] mode
                    None,
                    false,
                    false,
                    true,
                    &cfg,
                ),
            )
            .await;
            current.insert(root, baseline);
        }
        // Forget roots removed from the index. A later addition is a new observation.
        baselines = current;

        let interval = git_poll_interval_secs(entry_count);
        tokio::time::sleep(std::time::Duration::from_secs(interval)).await;
    }
}

pub(crate) async fn cmd_worker(concurrency: usize, auto_reindex: bool, cfg: &Config) -> Result<()> {
    let Some(db_path) = require_index_db()? else {
        return Ok(());
    };

    // Auto-reindex: refresh stale roots before draining (opt-in via the flag so an
    // expensive rebuild never starts implicitly). `"git-poll"` instead spawns a persistent
    // background task (3.3) that continuously watches git state, superseding the one-shot
    // interval check for the lifetime of this worker.
    if auto_reindex {
        if cfg.scan.auto_reindex == GIT_POLL_MODE {
            println!(
                "auto-reindex: git-poll mode — continuously watching indexed git roots for changes."
            );
            tokio::spawn(run_git_poll(db_path.clone(), cfg.clone()));
        } else if let Err(e) = run_auto_reindex(&db_path, cfg).await {
            eprintln!("auto-reindex: skipped ({e:#})");
        }
    }

    // Pre-flight: for local Ollama, downgrade the dir roll-up model to one that fits
    // the budget (non-interactive CLI "ask me first"). For claude-code the models run
    // on the user's subscription (no local RAM to fit), so use them as configured.
    let (file_model, dir_model) = if cfg.describer.provider == "claude-code" {
        (
            cfg.describer.file_model.clone(),
            cfg.describer.dir_model.clone(),
        )
    } else {
        select_summary_models(cfg)
    };
    // Route through the factory so `provider = "claude-code"` is honored, not just Ollama.
    let describer: Arc<dyn indexa_llm::Describer + Send + Sync> =
        Arc::from(indexa_llm::describer_from_config(
            &cfg.describer.provider,
            &file_model,
            &dir_model,
            &cfg.describer.base_url,
            cfg.describer.num_ctx,
            &cfg.describer.claude_bin,
        )?);
    // Provider-aware (openai/google/llamacpp too), not a hardcoded Ollama client.
    let embedder: Arc<dyn indexa_embed::Embedder + Send + Sync> =
        Arc::from(super::helpers::build_embedder(cfg, None)?);

    let store = Arc::new(tokio::sync::Mutex::new(Store::open(&db_path)?));

    // Startup sweep before any worker claims: reset items left `in_flight` by a prior
    // crash/kill back to `pending` (failing those past the attempt cap), so they aren't
    // stranded. Must run before the worker tasks spawn.
    match store.lock().await.requeue_stale_in_flight(3) {
        Ok((requeued, failed)) if requeued > 0 || failed > 0 => println!(
            "Requeued {requeued} stale in-flight item(s) from a previous run ({failed} failed over the attempt cap)."
        ),
        Ok(_) => {}
        Err(e) => eprintln!("Warning: could not sweep stale in-flight items: {e}"),
    }
    match store.lock().await.unowned_in_flight() {
        Ok(items) if !items.is_empty() => {
            tracing::warn!(count = items.len(), "legacy summary queue claims have no owner; run `indexa queue recover-stuck` to inspect");
            eprintln!("Warning: {} legacy in-flight queue item(s) have no recorded owner; run `indexa queue recover-stuck` to inspect.", items.len());
        }
        Err(e) => tracing::warn!("could not inspect ownerless queue claims: {e}"),
        _ => {}
    }

    let stats = store.lock().await.queue_stats()?;
    println!(
        "Summary worker starting ({concurrency} concurrent). Queue: {} pending, {} done, {} failed.",
        stats.pending, stats.done, stats.failed
    );
    println!("Press Ctrl-C to stop.");

    let mut summary_cfg = cfg.describer.clone();
    // Keep the cfg models truthful under auto-downgrade: summary rows record
    // cfg.file_model/dir_model as their `model`, and provenance marks the substitution.
    summary_cfg.model_fallback =
        file_model != cfg.describer.file_model || dir_model != cfg.describer.dir_model;
    summary_cfg.file_model = file_model.clone();
    summary_cfg.dir_model = dir_model.clone();
    let headroom = cfg.resource.effective_headroom_bytes();
    let mut handles = Vec::new();
    for _ in 0..concurrency {
        let s = Arc::clone(&store);
        let d = Arc::clone(&describer);
        let e = Arc::clone(&embedder);
        let c = summary_cfg.clone();
        handles.push(tokio::spawn(indexa_query::run_worker(s, d, e, c, headroom)));
    }

    // Wait for all (runs forever until Ctrl-C)
    for h in handles {
        let _ = h.await;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn git_poll_interval_scales_with_entry_count_and_caps_at_60() {
        assert_eq!(git_poll_interval_secs(0), 5);
        assert_eq!(git_poll_interval_secs(500), 6);
        assert_eq!(git_poll_interval_secs(2_500), 10);
        assert_eq!(git_poll_interval_secs(1_000_000), 60);
    }

    fn run(root: &Path, args: &[&str]) {
        let status = std::process::Command::new("git")
            .arg("-C")
            .arg(root)
            .args(args)
            .status()
            .unwrap();
        assert!(status.success(), "git {args:?} failed");
    }

    #[test]
    fn git_state_hash_is_none_for_a_non_repo_dir() {
        let tmp = tempfile::tempdir().unwrap();
        assert!(git_state_hash(tmp.path()).is_none());
    }

    /// H1 (second pass): the git-poll loop runs `git status` on every indexed root. A repo's own
    /// `.git/config` must not be able to make that run a program (`core.fsmonitor`).
    #[cfg(unix)]
    #[test]
    fn git_state_hash_does_not_run_a_repo_configured_fsmonitor_program() {
        use std::os::unix::fs::PermissionsExt;
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().join("repo");
        std::fs::create_dir(&root).unwrap();
        run(&root, &["init", "-q"]);
        run(&root, &["config", "user.email", "t@example.com"]);
        run(&root, &["config", "user.name", "t"]);
        run(&root, &["config", "commit.gpgsign", "false"]);
        std::fs::write(root.join("a.txt"), "1").unwrap();
        run(&root, &["add", "a.txt"]);
        run(&root, &["commit", "-q", "-m", "init"]);

        let marker = tmp.path().join("fsmonitor-ran");
        let script = tmp.path().join("fsmonitor.sh");
        std::fs::write(
            &script,
            format!("#!/bin/sh\ntouch '{}'\n", marker.display()),
        )
        .unwrap();
        std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();
        run(
            &root,
            &["config", "core.fsmonitor", script.to_str().unwrap()],
        );
        std::fs::write(root.join("a.txt"), "2").unwrap();

        // Control: a bare `git status` in this fixture does execute the configured program.
        run(&root, &["status", "--porcelain", "--untracked-files=no"]);
        assert!(
            marker.exists(),
            "fixture invalid: plain git did not run core.fsmonitor"
        );
        std::fs::remove_file(&marker).unwrap();

        assert!(git_state_hash(&root).is_some());
        assert!(
            !marker.exists(),
            "git_state_hash ran the repo's core.fsmonitor program"
        );
    }

    #[test]
    fn git_state_hash_changes_on_new_commit_and_on_dirty_tree() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        run(root, &["init", "-q"]);
        run(root, &["config", "user.email", "t@example.com"]);
        run(root, &["config", "user.name", "t"]);
        run(root, &["config", "commit.gpgsign", "false"]);
        std::fs::write(root.join("a.txt"), "1").unwrap();
        run(root, &["add", "a.txt"]);
        run(root, &["commit", "-q", "-m", "init"]);

        let after_init = git_state_hash(root).unwrap();

        // Dirtying a tracked file changes the hash (status output differs) without a commit.
        std::fs::write(root.join("a.txt"), "2").unwrap();
        let dirty = git_state_hash(root).unwrap();
        assert_ne!(
            after_init, dirty,
            "a dirty tracked file must change the state hash"
        );

        // Committing changes HEAD, also changing the hash.
        run(root, &["add", "a.txt"]);
        run(root, &["commit", "-q", "-m", "second"]);
        let after_second = git_state_hash(root).unwrap();
        assert_ne!(
            dirty, after_second,
            "a new commit must change the state hash"
        );

        // A clean tree at a stable commit is deterministic across repeated calls.
        assert_eq!(git_state_hash(root).unwrap(), after_second);
    }

    #[test]
    fn git_state_hash_changes_on_a_second_edit_to_an_already_dirty_file() {
        // INDEXA1-8: ` M a.txt` is identical before and after the second edit, so the hash
        // (HEAD + status text) never changed and the second edit was never reindexed.
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        run(root, &["init", "-q"]);
        run(root, &["config", "user.email", "t@example.com"]);
        run(root, &["config", "user.name", "t"]);
        run(root, &["config", "commit.gpgsign", "false"]);
        std::fs::write(root.join("a.txt"), "1").unwrap();
        run(root, &["add", "a.txt"]);
        run(root, &["commit", "-q", "-m", "init"]);

        std::fs::write(root.join("a.txt"), "two").unwrap();
        let first_dirty = git_state_hash(root).unwrap();
        assert_eq!(
            git_state_hash(root).unwrap(),
            first_dirty,
            "stable if untouched"
        );
        std::fs::write(root.join("a.txt"), "three!").unwrap();
        assert_ne!(
            first_dirty,
            git_state_hash(root).unwrap(),
            "a further edit to the same dirty file must change the hash"
        );
    }

    #[test]
    fn git_state_hash_ignores_untracked_files() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        run(root, &["init", "-q"]);
        run(root, &["config", "user.email", "t@example.com"]);
        run(root, &["config", "user.name", "t"]);
        run(root, &["config", "commit.gpgsign", "false"]);
        std::fs::write(root.join("a.txt"), "1").unwrap();
        run(root, &["add", "a.txt"]);
        run(root, &["commit", "-q", "-m", "init"]);

        let before = git_state_hash(root).unwrap();
        std::fs::write(root.join("untracked.txt"), "noise").unwrap();
        let after = git_state_hash(root).unwrap();
        assert_eq!(
            before, after,
            "an untracked file must not trigger a poll cycle (--untracked-files=no)"
        );
    }

    #[tokio::test]
    async fn protected_poll_defers_until_revision_or_root_visibility_changes() {
        use indexa_core::walker::ensure_walked_root_not_emptied;

        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().join("repo");
        std::fs::create_dir(&root).unwrap();
        run(&root, &["init", "-q"]);
        run(&root, &["config", "user.email", "t@example.com"]);
        run(&root, &["config", "user.name", "t"]);
        run(&root, &["config", "commit.gpgsign", "false"]);
        std::fs::write(root.join("a.rs"), "fn main() {}").unwrap();
        run(&root, &["add", "a.rs"]);
        run(&root, &["commit", "-qm", "init"]);
        let ignore = root.join(".indexaignore");
        std::fs::write(&ignore, "/a.rs\n/.indexaignore\n").unwrap();
        let cfg = Config::default();
        let db_path = tmp.path().join("index.db");
        let root_str = root.to_str().unwrap();
        seed_root_with_indexed_at(&db_path, &root, 1);
        assert!(root_is_stale(&db_path, root_str));
        let mut baseline = PollBaseline::default();
        let mut attempts = 0;

        for (poll, expected) in [1, 1, 1, 2, 2].into_iter().enumerate() {
            if poll == 3 {
                run(&root, &["commit", "-qm", "revision only", "--allow-empty"]);
            }
            poll_root(&db_path, root_str, &mut baseline, &cfg, async {
                attempts += 1;
                ensure_walked_root_not_emptied(&root, 1, 1)
            })
            .await;
            assert_eq!(attempts, expected);
        }

        let hash = git_state_hash(&root);
        std::fs::write(ignore, "/.indexaignore\n").unwrap();
        assert_eq!(git_state_hash(&root), hash, "only the ignore rule changed");
        // A genuine failure during recovery must keep retrying on the same revision.
        for expected in [3, 4] {
            poll_root(&db_path, root_str, &mut baseline, &cfg, async {
                attempts += 1;
                anyhow::bail!("transient scan write failure")
            })
            .await;
            assert_eq!(attempts, expected);
        }
        poll_root(&db_path, root_str, &mut baseline, &cfg, async { Ok(()) }).await;
        poll_root(&db_path, root_str, &mut baseline, &cfg, async {
            panic!("a successful refresh should establish the baseline");
        })
        .await;
    }

    #[tokio::test]
    async fn non_git_poll_retries_missing_root_after_protection() {
        use indexa_core::walker::{ensure_walked_root_not_emptied, ensure_walked_root_present};

        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().join("empty");
        std::fs::create_dir(&root).unwrap();
        let cfg = Config::default();
        let db_path = tmp.path().join("index.db");
        let root_str = root.to_str().unwrap();
        seed_root_with_indexed_at(&db_path, &root, 1);
        assert!(root_is_stale(&db_path, root_str));
        let mut baseline = PollBaseline::default();
        poll_root(&db_path, root_str, &mut baseline, &cfg, async {
            ensure_walked_root_not_emptied(&root, 1, 1)
        })
        .await;
        poll_root(&db_path, root_str, &mut baseline, &cfg, async {
            panic!("an unchanged empty directory should defer another refresh");
        })
        .await;

        std::fs::remove_dir(&root).unwrap();
        let mut attempts = 0;
        for expected in [1, 2] {
            poll_root(&db_path, root_str, &mut baseline, &cfg, async {
                attempts += 1;
                ensure_walked_root_present(&root, 0)
            })
            .await;
            assert_eq!(attempts, expected);
        }
    }

    #[tokio::test]
    async fn successful_fallback_remembers_git_observation_after_protection() {
        use indexa_core::walker::ensure_walked_root_not_emptied;

        for change_head in [true, false] {
            let tmp = tempfile::tempdir().unwrap();
            let root = tmp.path().join("repo");
            std::fs::create_dir(&root).unwrap();
            run(&root, &["init", "-q"]);
            run(&root, &["config", "user.email", "t@example.com"]);
            run(&root, &["config", "user.name", "t"]);
            run(&root, &["config", "commit.gpgsign", "false"]);
            run(&root, &["commit", "-qm", "init", "--allow-empty"]);
            let cfg = Config::default();
            let db_path = tmp.path().join("index.db");
            let root_str = root.to_str().unwrap();
            seed_root_with_indexed_at(&db_path, &root, 1);
            let mut baseline = PollBaseline::default();
            let mut attempts = 0;
            let first_git = git_state_hash(&root).unwrap();
            poll_root(&db_path, root_str, &mut baseline, &cfg, async {
                attempts += 1;
                ensure_walked_root_not_emptied(&root, 1, 1)
            })
            .await;
            poll_root(&db_path, root_str, &mut baseline, &cfg, async {
                panic!("the unchanged empty root should defer");
            })
            .await;
            assert_eq!(attempts, 1);

            let git_dir = root.join(".git");
            let moved_git = tmp.path().join("saved-git");
            std::fs::rename(&git_dir, &moved_git).unwrap();
            std::fs::write(root.join("a.rs"), "fn main() {}").unwrap();
            assert!(git_state_hash(&root).is_none());
            poll_root(&db_path, root_str, &mut baseline, &cfg, async {
                attempts += 1;
                seed_root_with_indexed_at(&db_path, &root, now_unix());
                Ok(())
            })
            .await;
            assert_eq!(attempts, 2);
            assert!(!root_is_stale(&db_path, root_str));
            poll_root(&db_path, root_str, &mut baseline, &cfg, async {
                panic!("the successful interval fallback should leave a fresh index");
            })
            .await;

            std::fs::rename(&moved_git, &git_dir).unwrap();
            if change_head {
                run(&root, &["add", "a.rs"]);
                run(&root, &["commit", "-qm", "changed revision"]);
            }
            assert_eq!(git_state_hash(&root).unwrap() != first_git, change_head);
            for _ in 0..2 {
                poll_root(&db_path, root_str, &mut baseline, &cfg, async {
                    attempts += 1;
                    Ok(())
                })
                .await;
            }
            assert_eq!(
                attempts,
                2 + usize::from(change_head),
                "changed HEAD after fallback: {change_head}"
            );
        }
    }

    /// Seed a root dir entry + one chunk under it, then backdate the chunk's
    /// `indexed_at` via a raw connection to the same file — `ChunkRecord`/`Store`
    /// don't expose that column, it's always DB-defaulted to `unixepoch()` at
    /// insert time, so a fresh `Store::open` + `upsert_chunks` can only produce
    /// "just indexed", never "stale".
    fn seed_root_with_indexed_at(db_path: &Path, root: &Path, indexed_at: i64) {
        {
            let mut store = Store::open(db_path).unwrap();
            store
                .upsert_entries(&[indexa_core::walker::Entry {
                    path: root.to_path_buf(),
                    kind: indexa_core::walker::EntryKind::Dir,
                    size: 0,
                    modified: None,
                    hint: None,
                    is_binary: false,
                }])
                .unwrap();
            store
                .upsert_chunks(&[indexa_core::store::ChunkRecord {
                    entry_path: root.join("a.rs").to_string_lossy().into_owned(),
                    seq: 0,
                    heading: String::new(),
                    text: "fn main() {}".into(),
                    language: None,
                    embedding: None,
                    embed_model: None,
                    content_hash: None,
                }])
                .unwrap();
        }
        let conn = rusqlite::Connection::open(db_path).unwrap();
        conn.execute(
            "UPDATE chunks SET indexed_at = ?1",
            rusqlite::params![indexed_at],
        )
        .unwrap();
    }

    #[test]
    fn root_is_stale_true_when_last_indexed_past_the_default_window() {
        let dir = tempfile::tempdir().unwrap();
        let db_path = dir.path().join("idx.db");
        let root = dir.path().join("proj");
        let old = now_unix() - DEFAULT_REINDEX_SECS as i64 - 100;
        seed_root_with_indexed_at(&db_path, &root, old);
        assert!(
            root_is_stale(&db_path, root.to_str().unwrap()),
            "content indexed well past DEFAULT_REINDEX_SECS ago must count as stale"
        );
    }

    #[test]
    fn root_is_stale_false_when_recently_indexed() {
        let dir = tempfile::tempdir().unwrap();
        let db_path = dir.path().join("idx.db");
        let root = dir.path().join("proj");
        seed_root_with_indexed_at(&db_path, &root, now_unix());
        assert!(
            !root_is_stale(&db_path, root.to_str().unwrap()),
            "content indexed just now must not count as stale"
        );
    }

    #[test]
    fn root_is_stale_false_for_a_root_that_was_never_deep_indexed() {
        // An entry with no chunks under it — matches stale_roots' documented
        // "never deep-indexed roots are skipped" semantics, which root_is_stale
        // inherits: a git-poll root that's only ever been surface-scanned must
        // seed its baseline silently on first sight, not force a reindex.
        let dir = tempfile::tempdir().unwrap();
        let db_path = dir.path().join("idx.db");
        {
            let mut store = Store::open(&db_path).unwrap();
            store
                .upsert_entries(&[indexa_core::walker::Entry {
                    path: std::path::PathBuf::from("/proj"),
                    kind: indexa_core::walker::EntryKind::Dir,
                    size: 0,
                    modified: None,
                    hint: None,
                    is_binary: false,
                }])
                .unwrap();
        }
        assert!(
            !root_is_stale(&db_path, "/proj"),
            "a root with no chunks (never deep-indexed) must not count as stale"
        );
    }
}
