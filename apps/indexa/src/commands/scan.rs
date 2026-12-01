use std::path::{Path, PathBuf};

use anyhow::Result;
use indexa_core::{
    config::Config,
    store::Store,
    walker::{
        ensure_walked_root_not_emptied, ensure_walked_root_present, walk_streaming, EntryKind,
        ProtectedEmptyRoot, WalkConfig,
    },
};

use super::helpers::{check_huge_root_guard, index_db_path, resolve_target_roots};

pub(crate) async fn cmd_scan(paths: Vec<String>, all: bool, yes: bool, cfg: &Config) -> Result<()> {
    let roots = resolve_target_roots(paths, all)?;
    if !yes {
        for root in &roots {
            check_huge_root_guard(root)?;
        }
    }
    let db_path = index_db_path()?;
    let mut store = Store::open(&db_path)?;
    let mut skipped = scan_roots(&mut store, &roots, &scan_walk_config(cfg))?;

    println!("\nIndex saved to {}", db_path.display());
    println!("Run `indexa map` to see a summary.");
    println!("Run `indexa deep <path>` to parse and embed file contents.");
    if !skipped.is_empty() {
        let list: Vec<String> = skipped
            .iter()
            .map(|(r, _)| r.display().to_string())
            .collect();
        let summary = format!(
            "{} root(s) skipped because they are missing, unreadable, no longer directories, or walked empty while the index still holds entries under them (index left untouched): {}",
            skipped.len(),
            list.join(", ")
        );
        // The worker refreshes one root at a time. Never classify a mixed refusal as
        // protected-empty, since a missing or unreadable root still needs a retry.
        if let Some((_, cause)) = skipped.pop() {
            if skipped.is_empty() && cause.is::<ProtectedEmptyRoot>() {
                return Err(cause.context(summary));
            }
        }
        anyhow::bail!(summary);
    }
    Ok(())
}

fn scan_walk_config(cfg: &Config) -> WalkConfig {
    WalkConfig {
        respect_gitignore: cfg.scan.respect_gitignore,
        ignore: cfg.scan.ignore.clone(),
        include_sensitive: cfg.scan.include_sensitive,
        threads: cfg.scan.threads,
        custom_ignore: cfg.scan.custom_ignore,
        ..Default::default()
    }
}

/// Check whether it is still worth deferring a protected-empty refresh. Any walkable child
/// clears the deferral, including untracked files and changes to ignore rules outside Git's
/// fingerprint. Use the same filters as scan with a read-only, one-level walk.
pub(super) fn root_still_walks_empty(root: &Path, cfg: &Config) -> Result<bool> {
    let cfg = WalkConfig {
        max_depth: Some(1),
        threads: Some(1),
        ..scan_walk_config(cfg)
    };
    let mut count = 0;
    walk_streaming(root, &cfg, |batch| {
        count += batch.len();
        Ok(())
    })?;
    ensure_walked_root_present(root, count)?;
    Ok(count == 1 && root.is_dir())
}

/// Scan each root into `store` and prune the rows the walk didn't re-see. Returns the roots that
/// were skipped, along with the prune refusal that kept each root's existing index rows.
fn scan_roots(
    store: &mut Store,
    roots: &[PathBuf],
    walk_cfg: &WalkConfig,
) -> Result<Vec<(PathBuf, anyhow::Error)>> {
    // Serialize all roots, including parent/child overlaps, across CLI processes. The lease
    // must precede generation allocation and outlive the final prune (including orphans).
    let _lease = store.scan_lease()?;
    // One generation per `indexa scan` run, stamped on every upserted row so the post-scan prune
    // (reconcile_by_generation) can drop rows this run didn't re-see — removed from disk, or stale
    // from an interrupted prior scan — without ever holding a full live-path set in memory.
    let generation = store.next_scan_generation()?;
    let mut skipped = Vec::new();
    for root in roots {
        let display_root = super::helpers::index_display_path(root);
        println!("Scanning {}", root.display());
        // Stream the walk so a whole-computer scan stays bounded-memory: upsert each batch
        // (stamped with this run's generation) as it arrives, instead of collecting every entry
        // into one Vec before writing anything.
        let mut count = 0usize;
        // Taken before the walk so this run's own upserts don't count as "previously indexed".
        let indexed_below = store.count_descendants(&display_root.to_string_lossy())?;
        walk_streaming(root, walk_cfg, |mut batch| {
            count += batch.len();
            for entry in &mut batch {
                entry.path = super::helpers::index_display_path(&entry.path);
            }
            // A file walk of a previously indexed directory has only the root entry.
            // Preserve its directory row so the worker can find and retry it later.
            if indexed_below > 0
                && batch
                    .iter()
                    .any(|entry| entry.path == display_root && entry.kind == EntryKind::File)
            {
                return Ok(());
            }
            store.upsert_entries_with_generation(&batch, Some(generation))
        })?;

        // The walk is fail-open, so a missing/unreadable root yields nothing — and pruning on
        // that would delete everything indexed under it. Skip the prune for this root instead.
        if let Err(e) = ensure_walked_root_present(root, count)
            .and_then(|()| ensure_walked_root_not_emptied(root, count, indexed_below))
        {
            eprintln!("  skipped: {e:#}");
            eprintln!(
                "  its existing index was left untouched — remount it or fix permissions and \
                 re-run `indexa scan`, or `indexa rm -r {}` to drop it",
                root.display()
            );
            skipped.push((root.clone(), e));
            continue;
        }

        // Ghost-row cleanup: prune entries this scan did NOT re-stamp (removed from disk, or a
        // stale generation left by an interrupted prior scan) — a cheap SQL sweep, no live-path
        // set held.
        let root_str = display_root.to_string_lossy().into_owned();
        let removed = store.reconcile_by_generation(&root_str, generation)?;
        if removed > 0 {
            println!("  {count} entries, removed {removed} ghost rows");
        } else {
            println!("  {count} entries");
        }
        // Self-heal: drop chunks/summaries left orphaned (no entry row) — e.g. build
        // artifacts indexed by an older version, or rows stranded by a partial delete.
        // `reconcile_by_generation` only cleans *ghost entries*, never orphans with no entry.
        let orphans = store.prune_orphans()?;
        if !orphans.is_empty() {
            println!(
                "  pruned {} orphaned chunk(s){}",
                orphans.chunks,
                if orphans.summaries > 0 {
                    format!(" and {} summary(ies)", orphans.summaries)
                } else {
                    String::new()
                }
            );
        }
    }
    Ok(skipped)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entries_under(store: &Store, root: &std::path::Path) -> i64 {
        store
            .db_connection()
            .query_row(
                // Prefix match without LIKE: tempdir names can hold `_`, and Windows uses `\\`.
                "SELECT COUNT(*) FROM entries WHERE substr(path, 1, length(?1)) = ?1",
                [root.to_string_lossy()],
                |r| r.get(0),
            )
            .unwrap()
    }

    #[test]
    fn missing_root_is_skipped_and_keeps_its_index_while_others_still_prune() {
        // Regression: a bare `indexa scan` while a stored root's drive was unmounted reported
        // "0 entries, removed N ghost rows" and wiped the root's whole index, exiting 0.
        let dir = tempfile::tempdir().unwrap();
        let base = dir.path();
        let drive = base.join("drive");
        let home = base.join("home");
        for root in [&drive, &home] {
            std::fs::create_dir(root).unwrap();
            std::fs::write(root.join("a.md"), "# a").unwrap();
            std::fs::write(root.join("b.md"), "# b").unwrap();
        }
        let cfg = WalkConfig::default();
        let roots = vec![drive.clone(), home.clone()];
        let mut store = Store::open_in_memory().unwrap();

        assert!(scan_roots(&mut store, &roots, &cfg).unwrap().is_empty());
        let drive_rows = entries_under(&store, &drive);
        assert_eq!(drive_rows, 3, "root dir + 2 files");

        // Unmount the drive; delete a file from the other root.
        std::fs::rename(&drive, base.join("drive.unmounted")).unwrap();
        std::fs::remove_file(home.join("b.md")).unwrap();

        let skipped = scan_roots(&mut store, &roots, &cfg).unwrap();
        assert_eq!(skipped.len(), 1);
        assert_eq!(skipped[0].0, drive);
        assert!(!skipped[0].1.is::<ProtectedEmptyRoot>());
        assert_eq!(
            entries_under(&store, &drive),
            drive_rows,
            "the missing root's index must survive"
        );
        assert_eq!(
            entries_under(&store, &home),
            2,
            "a present root still prunes its own ghosts"
        );
    }

    #[test]
    fn file_replacing_protected_directory_keeps_index_until_directory_is_restored() {
        use indexa_core::store::ChunkRecord;

        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("drive");
        let child = root.join("kept.md");
        std::fs::create_dir(&root).unwrap();
        std::fs::write(&child, "# Keep this context").unwrap();
        let roots = std::slice::from_ref(&root);
        let cfg = WalkConfig::default();
        let mut store = Store::open_in_memory().unwrap();
        assert!(scan_roots(&mut store, roots, &cfg).unwrap().is_empty());

        let child_path = child.to_str().unwrap();
        let root_path = root.to_str().unwrap();
        store
            .upsert_chunks(&[ChunkRecord {
                entry_path: child_path.into(),
                seq: 0,
                heading: String::new(),
                text: "kept chunk".into(),
                language: None,
                embedding: None,
                embed_model: None,
                content_hash: None,
            }])
            .unwrap();
        store
            .db_connection()
            .execute(
                "INSERT INTO summaries (path, kind, parent_path, depth, summary)
                 VALUES (?1, 'file', ?2, 1, 'kept summary')",
                [child_path, root_path],
            )
            .unwrap();

        let moved = dir.path().join("moved-drive");
        std::fs::rename(&root, &moved).unwrap();
        std::fs::create_dir(&root).unwrap();
        let skipped = scan_roots(&mut store, roots, &cfg).unwrap();
        assert!(skipped[0].1.is::<ProtectedEmptyRoot>());
        std::fs::remove_dir(&root).unwrap();
        std::fs::write(&root, "replacement file").unwrap();
        let skipped = scan_roots(&mut store, roots, &cfg).unwrap();
        let root_kind = store.entry_by_path(root_path).unwrap().unwrap().kind;
        assert_eq!(
            (
                root_kind.as_str(),
                entries_under(&store, &root),
                store.chunk_count().unwrap(),
                store.summary_by_path(child_path).unwrap().is_some()
            ),
            ("dir", 2, 1, true),
            "the replacement must preserve the indexed root, child, chunk and summary"
        );
        assert_eq!(skipped.len(), 1);

        std::fs::remove_file(&root).unwrap();
        std::fs::rename(&moved, &root).unwrap();
        let recovered = root.join("recovered.md");
        std::fs::write(&recovered, "# New context").unwrap();
        assert!(scan_roots(&mut store, roots, &cfg).unwrap().is_empty());
        assert!(store.entry_exists(recovered.to_str().unwrap()).unwrap());
        assert_eq!(store.chunk_count().unwrap(), 1);
        assert!(store.summary_by_path(child_path).unwrap().is_some());
    }
}
