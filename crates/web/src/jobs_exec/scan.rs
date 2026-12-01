//! Web scans use a dedicated connection so filesystem work never holds the API store mutex.

use super::{finalize_failed, orphan_prune_message, scan_walk_config};
use crate::handlers::path_policy::{
    confine_walk_entries, ValidatedIndexedPath, ValidatedWalkFilter,
};
use crate::jobs::{push, JobEvent, JobHandle};
use crate::AppState;
use indexa_core::{
    decisions::detectors::expire_vanished_decisions,
    store::Store,
    walker::{walk, Entry, WalkConfig},
};
use std::{path::Path, sync::Arc};

pub(super) async fn run_scan_phase(
    state: &AppState,
    path: &str,
    handle: &Arc<JobHandle>,
    validated_path: Option<ValidatedIndexedPath>,
) -> Option<Vec<Entry>> {
    let _permit = state.walk_semaphore.acquire().await.ok()?;
    let db_path = state.db_path.clone();
    let path = std::path::PathBuf::from(path);
    let walk_cfg = scan_walk_config(&state.config.scan);
    let max_open = state.config.review.max_open;
    let job = handle.clone();
    match tokio::task::spawn_blocking(move || {
        let mut store = match Store::open(&db_path) {
            Ok(store) => store,
            Err(e) => {
                finalize_failed(&job, "scan", &e);
                return None;
            }
        };
        scan_with_walk(
            &mut store,
            &path,
            &walk_cfg,
            max_open,
            &job,
            validated_path.as_ref(),
            {
                let validator = validated_path.clone();
                move |root, cfg| match validator {
                    Some(validated) => {
                        let filter = ValidatedWalkFilter::new(validated, cfg.clone());
                        indexa_core::walker::walk_filtered(root, cfg, move |path, is_dir| {
                            filter.allows(path, is_dir)
                        })
                    }
                    None => walk(root, cfg),
                }
            },
        )
    })
    .await
    {
        Ok(entries) => entries,
        Err(e) => {
            finalize_failed(handle, "scan", &anyhow::anyhow!(e));
            None
        }
    }
}

fn scan_with_walk(
    store: &mut Store,
    path: &Path,
    walk_cfg: &WalkConfig,
    max_open: usize,
    handle: &Arc<JobHandle>,
    validated_path: Option<&ValidatedIndexedPath>,
    walk: impl FnOnce(&Path, &WalkConfig) -> anyhow::Result<Vec<Entry>>,
) -> Option<Vec<Entry>> {
    // Use the same index-wide lease as CLI scans. Acquire it before allocating the
    // generation or walking, and retain it through reconciliation and hygiene below.
    let _lease = match store.scan_lease() {
        Ok(lease) => lease,
        Err(e) => {
            finalize_failed(handle, "scan", &e);
            return None;
        }
    };
    let generation = match store.next_scan_generation() {
        Ok(generation) => generation,
        Err(e) => {
            finalize_failed(handle, "scan", &e);
            return None;
        }
    };
    // Taken before the walk/upsert so this run's own rows don't count as previously indexed.
    let indexed_below = store
        .count_descendants(&path.to_string_lossy())
        .unwrap_or(0);
    // Re-check after semaphore, database, and lease work, immediately before the walk
    // resolves this pathname. This is the point where a replaced directory could escape.
    if let Some(validated_path) = validated_path {
        if let Err(e) = validated_path.revalidate() {
            finalize_failed(handle, "path-validation", &anyhow::anyhow!(e.message));
            return None;
        }
    }
    let mut safe_walk_cfg = walk_cfg.clone();
    if validated_path.is_some() {
        // Defer the walker's binary read until the opened handle passes containment.
        safe_walk_cfg.sniff_binary = false;
    }
    let entries = match walk(path, &safe_walk_cfg) {
        Ok(entries) => entries,
        Err(e) => {
            finalize_failed(handle, "walk", &e);
            return None;
        }
    };
    let entries = match validated_path {
        Some(validated) => confine_walk_entries(entries, validated, walk_cfg.sniff_binary),
        None => entries,
    };
    // The walk is fail-open, so a missing/unreadable root yields nothing — and reconciling that
    // would delete everything indexed under it. Fail the job and leave the index untouched.
    if let Err(e) =
        indexa_core::walker::ensure_walked_root_present(path, entries.len()).and_then(|()| {
            indexa_core::walker::ensure_walked_root_not_emptied(path, entries.len(), indexed_below)
        })
    {
        let e = e.context("scan skipped — this root's existing index was left untouched");
        finalize_failed(handle, "scan", &e);
        return None;
    }
    let n = entries.len() as u64;
    push(
        handle,
        JobEvent::Start {
            kind: "scan".into(),
            path: path.to_string_lossy().into_owned(),
            total: Some(n),
        },
    );

    if let Err(e) = store.upsert_entries_with_generation(&entries, Some(generation)) {
        finalize_failed(handle, "scan", &e);
        return None;
    }
    if let Err(e) = store.reconcile_by_generation(&path.to_string_lossy(), generation) {
        push(
            handle,
            JobEvent::Warning {
                stage: "scan".to_owned(),
                item_path: None,
                message: format!("{e:#}"),
                pressure: None,
            },
        );
    }
    // Self-heal: drop chunks/summaries left orphaned (no entry row) — e.g. build artifacts
    // indexed by an older version. `reconcile_by_generation` only cleans ghost *entries*, not
    // orphans, so without this the index can carry stale junk until a manual `indexa prune`.
    match store.prune_orphans() {
        Ok(orphans) if !orphans.is_empty() => push(
            handle,
            JobEvent::Warning {
                stage: "scan".to_owned(),
                item_path: None,
                message: orphan_prune_message(&orphans),
                pressure: None,
            },
        ),
        Ok(_) => {}
        Err(e) => push(
            handle,
            JobEvent::Warning {
                stage: "scan".to_owned(),
                item_path: None,
                message: format!("orphan prune skipped: {e:#}"),
                pressure: None,
            },
        ),
    }
    // H1: expire open Review questions whose subject left the index. Only the CLI's
    // `indexa index`/`indexa review` ran this (via run_detectors) — a web-only "Build
    // context" workflow, or a subject later excluded by a `[scan] ignore` edit, could
    // leave a stale question in the inbox forever. Runs alongside prune_orphans above:
    // same "index hygiene after a scan" concern, same natural cadence.
    match expire_vanished_decisions(store, max_open) {
        Ok(n) if n > 0 => push(
            handle,
            JobEvent::Warning {
                stage: "scan".to_owned(),
                item_path: None,
                message: format!("expired {n} Review question(s) whose subject left the index"),
                pressure: None,
            },
        ),
        Ok(_) => {}
        Err(e) => push(
            handle,
            JobEvent::Warning {
                stage: "scan".to_owned(),
                item_path: None,
                message: format!("decision-expiry sweep skipped: {e:#}"),
                pressure: None,
            },
        ),
    }

    push(
        handle,
        JobEvent::Progress {
            current: n,
            total: n,
            note: Some(format!("{n} entries scanned")),
            current_path: None,
            items_per_sec: None,
            eta_secs: None,
        },
    );
    Some(entries)
}

#[cfg(test)]
mod tests {
    use super::*;
    use indexa_core::walker::walk_streaming;
    use std::sync::{mpsc, Barrier};

    #[cfg(unix)]
    #[test]
    fn rejects_subdirectory_swap_after_listing_before_open_and_index() {
        use crate::handlers::path_policy::ValidatedIndexedPath;
        use std::os::unix::fs::symlink;
        use std::sync::atomic::{AtomicBool, Ordering};

        let _recorder_test_lock =
            crate::handlers::path_policy::lock_opened_validated_path_recording();
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().join("indexed");
        let target = root.join("replace-me");
        let outside = temp.path().join("outside");
        std::fs::create_dir_all(&target).unwrap();
        std::fs::create_dir(&outside).unwrap();
        std::fs::write(target.join("secret.txt"), "inside-before-swap").unwrap();
        std::fs::write(outside.join("secret.txt"), "outside-sentinel").unwrap();
        let control = root.join("ok.txt");
        std::fs::write(&control, "ordinary-control").unwrap();
        let canonical_control = std::fs::canonicalize(&control).unwrap();
        let canonical_outside_secret = std::fs::canonicalize(outside.join("secret.txt")).unwrap();
        let validated = ValidatedIndexedPath::capture(root.clone()).unwrap();

        crate::handlers::path_policy::begin_opened_validated_path_recording();

        let db = temp.path().join("index.db");
        let mut store = Store::open(&db).unwrap();
        let handle = Arc::new(JobHandle::new("scan", root.to_string_lossy()));
        let swapped = std::sync::Arc::new(AtomicBool::new(false));
        let swapped_in_closure = swapped.clone();
        let target_for_swap = target.clone();
        let outside_for_swap = outside.clone();
        let root_for_swap = root.clone();
        let validated_for_walk = validated.clone();
        let result = scan_with_walk(
            &mut store,
            &root,
            &WalkConfig::default(),
            50,
            &handle,
            Some(&validated),
            move |path, cfg| {
                let filter = ValidatedWalkFilter::new(validated_for_walk, cfg.clone());
                let entries =
                    indexa_core::walker::walk_filtered(path, cfg, move |path, is_dir| {
                        // filter_entry runs after the parent lists this name and before the
                        // walker queues it for read_dir. Replace it here to exercise that race.
                        if path == target_for_swap
                            && !swapped_in_closure.swap(true, Ordering::Relaxed)
                        {
                            std::fs::rename(&target_for_swap, root_for_swap.join("moved")).unwrap();
                            symlink(&outside_for_swap, &target_for_swap).unwrap();
                        }
                        filter.allows(path, is_dir)
                    })?;
                Ok(entries)
            },
        );
        assert!(result.is_some());
        assert!(
            swapped.load(Ordering::Relaxed),
            "walk should list the directory before the test swaps it"
        );
        assert_eq!(handle.status(), crate::jobs::JobStatus::Running);
        assert_eq!(store.count_descendants(&root.to_string_lossy()).unwrap(), 1);
        let opened_paths = crate::handlers::path_policy::take_opened_validated_paths();
        assert!(
            opened_paths.iter().any(|path| path == &canonical_control),
            "scan did not record opening the in-root control file {canonical_control:?}: {opened_paths:?}"
        );
        assert!(
            !opened_paths
                .iter()
                .any(|path| path == &canonical_outside_secret),
            "outside sentinel was opened for reading: {opened_paths:?}"
        );
    }

    // The CLI's production protocol: one lease/generation before walking, retained through
    // streaming writes, reconciliation and orphan cleanup. No CLI environment/global DB paths.
    fn cli_scan(store: &mut Store, root: &Path) {
        let _lease = store.scan_lease().unwrap();
        let generation = store.next_scan_generation().unwrap();
        walk_streaming(root, &WalkConfig::default(), |batch| {
            store.upsert_entries_with_generation(&batch, Some(generation))
        })
        .unwrap();
        store
            .reconcile_by_generation(&root.to_string_lossy(), generation)
            .unwrap();
        store.prune_orphans().unwrap();
    }

    #[test]
    fn web_scan_refuses_empty_or_replaced_root_and_keeps_indexed_descendants() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("root");
        std::fs::create_dir(&root).unwrap();
        let file = root.join("kept.md");
        std::fs::write(&file, "kept").unwrap();
        let mut store = Store::open_in_memory().unwrap();
        cli_scan(&mut store, &root);
        std::fs::remove_file(file).unwrap();

        for (replace_with_file, expected_error) in
            [(false, "walked empty"), (true, "no longer a directory")]
        {
            if replace_with_file {
                std::fs::remove_dir(&root).unwrap();
                std::fs::write(&root, "replacement file").unwrap();
            }
            let handle = Arc::new(JobHandle::new("index", root.to_string_lossy()));
            let result = scan_with_walk(
                &mut store,
                &root,
                &WalkConfig::default(),
                50,
                &handle,
                None,
                walk,
            );
            assert!(result.is_none());
            assert_eq!(handle.status(), crate::jobs::JobStatus::Failed);
            assert!(matches!(
                &handle.history.lock().unwrap()[..],
                [JobEvent::Failed { stage: Some(stage), error, .. }]
                    if stage == "scan" && error.contains(expected_error)
            ));
            assert_eq!(store.count_descendants(&root.to_string_lossy()).unwrap(), 1);
        }
    }

    fn interleaved_scan(newer_is_web: bool) {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("root");
        std::fs::create_dir(&root).unwrap();
        std::fs::write(root.join("kept.md"), "kept").unwrap();
        let ghost = root.join("ghost.md");
        std::fs::write(&ghost, "removed before the next scan").unwrap();
        let db = dir.path().join("index.db");
        let mut seed = Store::open(&db).unwrap();
        cli_scan(&mut seed, &root);
        std::fs::remove_file(&ghost).unwrap();

        let snapshot_ready = Arc::new(Barrier::new(2));
        let finish_older = Arc::new(Barrier::new(2));
        let start_newer = Arc::new(Barrier::new(2));
        let (probe_tx, probe_rx) = mpsc::channel();
        let older = {
            let db = db.clone();
            let root = root.clone();
            let snapshot_ready = snapshot_ready.clone();
            let finish_older = finish_older.clone();
            std::thread::spawn(move || {
                let mut store = Store::open(&db).unwrap();
                let handle = Arc::new(JobHandle::new("scan", root.to_string_lossy()));
                assert!(scan_with_walk(
                    &mut store,
                    &root,
                    &WalkConfig::default(),
                    50,
                    &handle,
                    None,
                    |root, cfg| {
                        let entries = walk(root, cfg)?;
                        snapshot_ready.wait();
                        finish_older.wait();
                        Ok(entries)
                    },
                )
                .is_some());
            })
        };
        snapshot_ready.wait();
        // The older web scan has already collected its snapshot, which omits this new file.
        let newest = root.join("newest.md");
        std::fs::write(&newest, "written after the older walk").unwrap();
        let newer = {
            let db = db.clone();
            let root = root.clone();
            let start_newer = start_newer.clone();
            std::thread::spawn(move || {
                let mut store = Store::open(&db).unwrap();
                let mut lock_path = std::fs::canonicalize(&db).unwrap().into_os_string();
                lock_path.push(".scan-lock");
                let probe =
                    rusqlite::Connection::open(std::path::PathBuf::from(lock_path)).unwrap();
                probe.busy_timeout(std::time::Duration::ZERO).unwrap();
                let busy = match probe.execute_batch("BEGIN IMMEDIATE") {
                    Err(rusqlite::Error::SqliteFailure(err, _))
                        if err.code == rusqlite::ErrorCode::DatabaseBusy =>
                    {
                        true
                    }
                    Ok(()) => false,
                    result => panic!("unexpected scan lease probe: {result:?}"),
                };
                drop(probe);
                probe_tx.send(busy).unwrap();
                if busy {
                    // Let the older scan reconcile first; this avoids timing/timeout assertions.
                    start_newer.wait();
                }
                if newer_is_web {
                    let handle = Arc::new(JobHandle::new("scan", root.to_string_lossy()));
                    assert!(scan_with_walk(
                        &mut store,
                        &root,
                        &WalkConfig::default(),
                        50,
                        &handle,
                        None,
                        walk,
                    )
                    .is_some());
                } else {
                    cli_scan(&mut store, &root);
                }
            })
        };
        let lease_was_held = probe_rx.recv().unwrap();
        if lease_was_held {
            finish_older.wait();
            older.join().unwrap();
            start_newer.wait();
            newer.join().unwrap();
        } else {
            // Reproduce the original race deterministically: the newer scan commits before
            // releasing the older snapshot to reconcile. No scheduling assumptions or sleeps.
            newer.join().unwrap();
            finish_older.wait();
            older.join().unwrap();
        }
        let store = Store::open(&db).unwrap();
        assert!(
            store
                .entry_by_path(&newest.to_string_lossy())
                .unwrap()
                .is_some(),
            "older web snapshot pruned a row written by the newer scan"
        );
        assert!(
            lease_was_held,
            "web must hold the CLI scan lease before walking"
        );
        assert!(store
            .entry_by_path(&ghost.to_string_lossy())
            .unwrap()
            .is_none());
        let generation: i64 = store
            .db_connection()
            .query_row(
                "SELECT scan_generation FROM entries WHERE path = ?1",
                [newest.to_string_lossy()],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(generation, 3, "both scans must allocate under the lease");
    }

    #[test]
    fn web_scan_interleaving_with_cli_preserves_newer_rows() {
        interleaved_scan(false);
    }

    #[test]
    fn web_scan_interleaving_with_web_preserves_newer_rows() {
        interleaved_scan(true);
    }
}
