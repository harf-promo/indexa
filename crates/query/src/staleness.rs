//! Per-citation staleness attestation (1.2): are a cited file's chunks current for its
//! on-disk content and the configured embedding model? The per-answer flags indicate when
//! a cited file's chunks need refreshing.
//!
//! Annotation-only: never changes retrieval scores or which chunks are cited, so it needs no
//! `indexa eval` gate. Fail-open — any I/O error (file moved/deleted/permission) reports "not
//! stale" rather than raising an error, since staleness here is advisory, not authoritative.

use indexa_core::store::Store;
use std::collections::HashSet;
use std::time::UNIX_EPOCH;

/// Check citation freshness without comparing embedding model identities.
pub fn is_stale(store: &Store, path: &str) -> bool {
    is_stale_for_model(store, path, None)
}

fn is_stale_for_model(store: &Store, path: &str, embed_model: Option<&str>) -> bool {
    let Ok(meta) = std::fs::metadata(path) else {
        return false;
    };
    let Ok(modified) = meta.modified() else {
        return false;
    };
    let mtime_secs = modified
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0);
    let current = match embed_model {
        Some(model) => store.chunks_current_for_mtime_and_model(path, mtime_secs, model),
        None => store.chunks_current_for_mtime(path, mtime_secs),
    };
    !current.unwrap_or(true)
}

/// Staleness for a batch of cited paths (deduplicated): the set of stale paths (for a fast
/// per-citation membership check) plus `(stale_count, total_count)` for a footer summary.
pub fn stale_paths<'a>(
    store: &Store,
    paths: impl IntoIterator<Item = &'a str>,
) -> (HashSet<String>, usize, usize) {
    stale_paths_for_model(store, paths, None)
}

/// Like [`stale_paths`], and a nonblank `embed_model` also checks the recorded model
/// identity using [`Store::chunks_current_for_mtime_and_model`].
pub fn stale_paths_for_model<'a>(
    store: &Store,
    paths: impl IntoIterator<Item = &'a str>,
    embed_model: Option<&str>,
) -> (HashSet<String>, usize, usize) {
    let embed_model = embed_model.filter(|model| !model.trim().is_empty());
    let mut seen: HashSet<String> = HashSet::new();
    let mut stale: HashSet<String> = HashSet::new();
    for p in paths {
        if !seen.insert(p.to_owned()) {
            continue;
        }
        if is_stale_for_model(store, p, embed_model) {
            stale.insert(p.to_owned());
        }
    }
    let total = seen.len();
    let stale_count = stale.len();
    (stale, stale_count, total)
}

#[cfg(test)]
mod tests {
    use super::*;
    use indexa_core::store::ChunkRecord;

    fn dummy_chunk_embedded(path: &str, with_embedding: bool) -> ChunkRecord {
        ChunkRecord {
            entry_path: path.to_owned(),
            seq: 0,
            heading: String::new(),
            text: "hello world".to_owned(),
            language: None,
            embedding: with_embedding.then(|| vec![0.1, 0.2, 0.3]),
            embed_model: with_embedding.then(|| "test".to_owned()),
            content_hash: None,
        }
    }

    /// `upsert_chunks` stamps `indexed_at` from the DB's own `unixepoch()` at insert time —
    /// there is no writer-controlled field for it. Override it directly so tests can place a
    /// chunk's indexed_at clearly before/after a real file's disk mtime without a flaky
    /// same-second race or a new `filetime` test dependency.
    fn set_indexed_at(store: &Store, path: &str, at: i64) {
        store
            .db_connection()
            .execute(
                "UPDATE chunks SET indexed_at = ?1 WHERE entry_path = ?2",
                rusqlite::params![at, path],
            )
            .unwrap();
    }

    #[test]
    fn is_stale_false_for_missing_file() {
        // Fail-open: a moved/deleted cited file is never flagged stale (nothing to compare).
        let store = Store::open_in_memory().unwrap();
        assert!(!is_stale(&store, "/does/not/exist.rs"));
    }

    #[test]
    fn is_stale_true_when_disk_mtime_newer_than_indexed_at() {
        let dir = tempfile::tempdir().unwrap();
        let mut store = Store::open_in_memory().unwrap();
        let file = dir.path().join("a.rs");
        std::fs::write(&file, "fn main() {}").unwrap();
        let path = file.to_str().unwrap();

        // Indexed "long ago" (indexed_at = 1); disk mtime is now (>> 1) — stale.
        store
            .upsert_chunks(&[dummy_chunk_embedded(path, true)])
            .unwrap();
        set_indexed_at(&store, path, 1);
        assert!(is_stale(&store, path));

        // Indexed with a far-future timestamp — never stale relative to disk.
        set_indexed_at(&store, path, i64::MAX / 2);
        assert!(!is_stale(&store, path));
    }

    #[test]
    fn is_stale_true_when_embedding_missing() {
        // A chunk stored without an embedding never counts as current, even with a fresh
        // indexed_at — mirrors chunks_current_for_mtime's own contract.
        let dir = tempfile::tempdir().unwrap();
        let mut store = Store::open_in_memory().unwrap();
        let file = dir.path().join("a.rs");
        std::fs::write(&file, "fn main() {}").unwrap();
        let path = file.to_str().unwrap();
        store
            .upsert_chunks(&[dummy_chunk_embedded(path, false)])
            .unwrap();
        set_indexed_at(&store, path, i64::MAX / 2);
        assert!(is_stale(&store, path));
    }

    #[test]
    fn stale_paths_dedupes_and_summarizes() {
        let dir = tempfile::tempdir().unwrap();
        let mut store = Store::open_in_memory().unwrap();
        let fresh = dir.path().join("fresh.rs");
        let old = dir.path().join("old.rs");
        std::fs::write(&fresh, "fresh").unwrap();
        std::fs::write(&old, "old").unwrap();
        let fresh_s = fresh.to_str().unwrap();
        let old_s = old.to_str().unwrap();
        store
            .upsert_chunks(&[
                dummy_chunk_embedded(fresh_s, true),
                dummy_chunk_embedded(old_s, true),
            ])
            .unwrap();
        set_indexed_at(&store, fresh_s, i64::MAX / 2);
        set_indexed_at(&store, old_s, 1);

        let (stale, stale_count, total) = stale_paths(&store, [fresh_s, old_s, old_s /* dup */]);
        assert_eq!(total, 2, "duplicate path counted once");
        assert_eq!(stale_count, 1);
        assert!(stale.contains(old_s));
        assert!(!stale.contains(fresh_s));

        let paths = [fresh_s, old_s, old_s];
        for model in [None, Some(""), Some("test")] {
            assert_eq!(
                stale_paths_for_model(&store, paths, model),
                (stale.clone(), stale_count, total)
            );
        }
        assert_eq!(
            stale_paths_for_model(&store, paths, Some("other-model")),
            (HashSet::from([fresh_s.to_owned(), old_s.to_owned()]), 2, 2),
            "a model switch also flags the unchanged cited file"
        );
    }
}
