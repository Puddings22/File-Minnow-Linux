//! Run counts: how often each file was opened through File Minnow, like the
//! "Run Count" column in Everything for Windows. The counts live in a small
//! JSON file beside the settings, apart from the search index, so opening a
//! file never changes index rows. The process that owns the index owns the
//! counts too. Files opened by other applications are not counted.
use crate::{
    config::{RawPath, atomic_write},
    index::Entry,
    table::{Table, path_cmp},
};
use serde::{Deserialize, Serialize};
use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    sync::{Mutex, MutexGuard},
    time::{SystemTime, UNIX_EPOCH},
};

/// Keep at most this many files; the least recently opened go first.
const LIMIT: usize = 5_000;

/// One record of the JSON file. `RawPath` also keeps names that are not
/// valid UTF-8, which a plain path cannot be saved with.
#[derive(Clone, Debug, Serialize, Deserialize)]
struct Item {
    path: RawPath,
    count: u32,
    /// Unix seconds of the last use.
    time: u64,
}
#[derive(Clone, Copy, Debug)]
struct Runs {
    count: u32,
    time: u64,
}

fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

/// Counts by path bytes, shareable across threads (`Arc<RunCounts>`).
#[derive(Debug)]
pub struct RunCounts {
    path: PathBuf,
    entries: Mutex<HashMap<Vec<u8>, Runs>>,
    /// Held while the file is written, so an older state never replaces a
    /// newer one and searches do not wait for the disk.
    saving: Mutex<()>,
}

impl RunCounts {
    /// The file for the settings file's directory (`run_counts.json`).
    pub fn path_for(settings: &Path) -> PathBuf {
        settings.with_file_name("run_counts.json")
    }
    pub fn load(path: PathBuf) -> Self {
        let items: Vec<Item> = std::fs::read(&path)
            .ok()
            .filter(|bytes| bytes.len() < 64 << 20)
            .and_then(|bytes| serde_json::from_slice(&bytes).ok())
            .unwrap_or_default();
        let entries = items
            .into_iter()
            .map(|Item { path, count, time }| (path.0, Runs { count, time }))
            .collect();
        Self {
            path,
            entries: Mutex::new(entries),
            saving: Mutex::new(()),
        }
    }
    fn entries(&self) -> MutexGuard<'_, HashMap<Vec<u8>, Runs>> {
        self.entries.lock().unwrap_or_else(|e| e.into_inner())
    }
    /// Counts one more use of each path and saves the file once.
    pub fn record(&self, paths: &[RawPath]) {
        if paths.is_empty() {
            return;
        }
        let mut entries = self.entries();
        let time = now();
        for path in paths {
            let runs = entries
                .entry(path.0.clone())
                .or_insert(Runs { count: 0, time });
            runs.count = runs.count.saturating_add(1);
            runs.time = time;
        }
        if entries.len() > LIMIT {
            let mut by_time: Vec<(u64, Vec<u8>)> = entries
                .iter()
                .map(|(path, runs)| (runs.time, path.clone()))
                .collect();
            by_time.sort_unstable();
            for (_, path) in &by_time[..entries.len() - LIMIT] {
                entries.remove(path);
            }
        }
        drop(entries);
        self.save();
    }
    /// The count for `path`, zero when never opened.
    pub fn count(&self, path: &[u8]) -> u32 {
        self.entries().get(path).map_or(0, |runs| runs.count)
    }
    /// The counts of `page`, in its order; empty while nothing is counted.
    pub fn of(&self, page: &[Entry]) -> Vec<u32> {
        let entries = self.entries();
        if entries.is_empty() {
            return Vec::new();
        }
        page.iter()
            .map(|e| entries.get(&*e.path).map_or(0, |runs| runs.count))
            .collect()
    }
    /// The counted files that are in `table`, as (row, count) in row order.
    /// Rows are in path order, so each is found by bisection instead of
    /// building the path of every row.
    pub fn rows(&self, table: &Table) -> Vec<(u32, u32)> {
        let mut counted: Vec<(Vec<u8>, u32)> = self
            .entries()
            .iter()
            .map(|(path, runs)| (path.clone(), runs.count))
            .collect();
        counted.sort_unstable_by(|a, b| path_cmp(&a.0, &b.0));
        let mut found = Vec::new();
        counted
            .into_iter()
            .filter_map(|(path, count)| {
                let row = table.lower_bound(&path);
                if row >= table.len() {
                    return None;
                }
                table.write_path(row, &mut found);
                (found == path).then_some((row as u32, count))
            })
            .collect()
    }
    pub fn len(&self) -> usize {
        self.entries().len()
    }
    pub fn is_empty(&self) -> bool {
        self.entries().is_empty()
    }
    pub fn clear(&self) {
        self.entries().clear();
        self.save();
    }
    /// A failed write is ignored, like the search history's.
    fn save(&self) {
        let _saving = self.saving.lock().unwrap_or_else(|e| e.into_inner());
        let mut items: Vec<Item> = self
            .entries()
            .iter()
            .map(|(path, runs)| Item {
                path: RawPath(path.clone()),
                count: runs.count,
                time: runs.time,
            })
            .collect();
        items.sort_unstable_by(|a, b| a.path.0.cmp(&b.path.0));
        if let Ok(json) = serde_json::to_vec(&items) {
            let _ = atomic_write(&self.path, &json);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::index::Kind;

    fn raw(path: &[u8]) -> RawPath {
        RawPath(path.to_vec())
    }
    #[test]
    fn counts_persist_for_any_file_name() {
        let temp = tempfile::tempdir().unwrap();
        let path = RunCounts::path_for(&temp.path().join("settings.json"));
        assert_eq!(path, temp.path().join("run_counts.json"));
        let counts = RunCounts::load(path.clone());
        assert!(counts.is_empty());
        // The second name is not valid UTF-8; it must not stop later saves.
        counts.record(&[raw(b"/home/u/before.txt")]);
        counts.record(&[raw(b"/home/u/caf\xe9.txt"), raw(b"/home/u/before.txt")]);
        counts.record(&[raw(b"/home/u/after.txt")]);
        let reloaded = RunCounts::load(path.clone());
        assert_eq!(reloaded.len(), 3);
        assert_eq!(reloaded.count(b"/home/u/before.txt"), 2);
        assert_eq!(reloaded.count(b"/home/u/caf\xe9.txt"), 1);
        assert_eq!(reloaded.count(b"/home/u/after.txt"), 1);
        assert_eq!(reloaded.count(b"/home/u/never.txt"), 0);
        reloaded.clear();
        assert!(RunCounts::load(path).is_empty());
    }
    #[test]
    fn the_least_recently_opened_go_first() {
        let temp = tempfile::tempdir().unwrap();
        let counts = RunCounts::load(temp.path().join("run_counts.json"));
        {
            let mut entries = counts.entries();
            for i in 0..LIMIT as u64 {
                let path = format!("/old/{i:05}").into_bytes();
                entries.insert(path, Runs { count: 9, time: i });
            }
        }
        counts.record(&[raw(b"/new/a"), raw(b"/new/b")]);
        assert_eq!(counts.len(), LIMIT);
        assert_eq!(counts.count(b"/old/00000"), 0);
        assert_eq!(counts.count(b"/old/00001"), 0);
        assert_eq!(counts.count(b"/old/00002"), 9);
        assert_eq!(counts.count(b"/new/b"), 1);
    }
    #[test]
    fn finds_counted_files_in_the_index() {
        let temp = tempfile::tempdir().unwrap();
        let counts = RunCounts::load(temp.path().join("run_counts.json"));
        let table = Table::from_entries(
            [&b"/d"[..], b"/d/a", b"/d/a/x", b"/d/a.b", b"/d/z"]
                .iter()
                .map(|p| Entry::new(p.to_vec(), Kind::File, 0, 0))
                .collect(),
        );
        // Deleted files stay counted but are in no row.
        counts.record(&[raw(b"/d/z"), raw(b"/d/a.b"), raw(b"/d/gone"), raw(b"/zz")]);
        counts.record(&[raw(b"/d/a.b")]);
        let found: Vec<(Vec<u8>, u32)> = counts
            .rows(&table)
            .into_iter()
            .map(|(row, count)| (table.path(row as usize), count))
            .collect();
        assert_eq!(found, [(b"/d/a.b".to_vec(), 2), (b"/d/z".to_vec(), 1)]);
    }
}
