//! The current scan, shared between commands.

use std::collections::HashSet;
use std::sync::{Arc, Mutex, MutexGuard, OnceLock, PoisonError};
use std::time::{SystemTime, UNIX_EPOCH};

use reclaim_core::{
    CancelToken, EntryId, KnownPaths, ProtectionMap, Query, ScanResult, Suggestion, suggestions,
};

#[derive(Default)]
pub struct AppState {
    running: Mutex<Option<CancelToken>>,
    current: Mutex<Option<Arc<Scan>>>,
    next_id: Mutex<u32>,
}

/// A finished scan. The id lets commands reject requests about an older scan,
/// whose entry ids would point at the wrong files.
pub struct Scan {
    pub id: u32,
    pub result: ScanResult,
    /// Same entries as `result.skipped`, for quick lookups.
    skipped: HashSet<EntryId>,
    last_query: Mutex<Option<(Query, Arc<Vec<EntryId>>)>>,
    suggestions: OnceLock<Vec<Suggestion>>,
}

impl Scan {
    /// Runs a query, or reuses the last result while the user pages through it.
    pub fn query(&self, query: Query) -> Arc<Vec<EntryId>> {
        let mut last = lock(&self.last_query);
        if let Some((_, ids)) = last.as_ref().filter(|(q, _)| *q == query) {
            return Arc::clone(ids);
        }
        let ids = Arc::new(self.result.tree.query(&query));
        *last = Some((query, Arc::clone(&ids)));
        ids
    }

    /// Worked out on first use, because it takes a moment on large scans.
    pub fn suggestions(&self) -> &[Suggestion] {
        self.suggestions.get_or_init(|| {
            let tree = &self.result.tree;
            let known = KnownPaths::detect();
            let protection = ProtectionMap::new(tree, &self.skipped, &known);
            let now = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map_or(0, |time| time.as_millis() as i64);
            suggestions(tree, &protection, &known, now)
        })
    }

    /// True if the contents of this folder are missing or incomplete.
    pub fn is_incomplete(&self, id: EntryId) -> bool {
        self.skipped.contains(&id)
    }

    pub fn contains(&self, id: EntryId) -> bool {
        (id as usize) < self.result.tree.len()
    }
}

/// Marks a scan as running until it is dropped.
pub struct RunningScan<'a> {
    state: &'a AppState,
    pub cancel: CancelToken,
}

impl Drop for RunningScan<'_> {
    fn drop(&mut self) {
        *lock(&self.state.running) = None;
    }
}

impl AppState {
    /// Returns `None` if a scan is already running.
    pub fn begin_scan(&self) -> Option<RunningScan<'_>> {
        let mut running = lock(&self.running);
        if running.is_some() {
            return None;
        }
        let cancel = CancelToken::new();
        *running = Some(cancel.clone());
        // Two results in memory at once could take several hundred megabytes.
        *lock(&self.current) = None;
        Some(RunningScan {
            state: self,
            cancel,
        })
    }

    pub fn cancel_scan(&self) {
        if let Some(cancel) = lock(&self.running).as_ref() {
            cancel.cancel();
        }
    }

    pub fn finish_scan(&self, result: ScanResult) -> Arc<Scan> {
        let id = {
            let mut next = lock(&self.next_id);
            *next += 1;
            *next
        };
        let scan = Arc::new(Scan {
            id,
            skipped: result.skipped.iter().map(|(id, _)| *id).collect(),
            result,
            last_query: Mutex::default(),
            suggestions: OnceLock::new(),
        });
        *lock(&self.current) = Some(Arc::clone(&scan));
        scan
    }

    pub fn scan(&self, id: u32) -> Option<Arc<Scan>> {
        lock(&self.current)
            .as_ref()
            .filter(|scan| scan.id == id)
            .map(Arc::clone)
    }
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

#[cfg(test)]
mod tests {
    use super::*;
    use reclaim_core::{ScanOptions, View, scan};

    fn scan_source() -> ScanResult {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
        scan(&root, &ScanOptions::default(), &CancelToken::new(), |_| {}).unwrap()
    }

    #[test]
    fn only_one_scan_runs_at_a_time() {
        let state = AppState::default();
        let running = state.begin_scan().unwrap();
        assert!(state.begin_scan().is_none());
        state.cancel_scan();
        assert!(running.cancel.is_cancelled());
        drop(running);
        assert!(!state.begin_scan().unwrap().cancel.is_cancelled());
    }

    #[test]
    fn results_of_an_older_scan_are_rejected() {
        let state = AppState::default();
        let first = state.finish_scan(scan_source()).id;
        assert!(state.scan(first).is_some());
        let second = state.finish_scan(scan_source()).id;
        assert!(state.scan(first).is_none());
        assert!(state.scan(second).is_some());
    }

    #[test]
    fn a_new_query_replaces_the_cached_one() {
        let scan = AppState::default().finish_scan(scan_source());
        let files = scan.query(Query::new(View::Files));
        assert!(Arc::ptr_eq(&files, &scan.query(Query::new(View::Files))));
        assert!(scan.query(Query::new(View::Folders)).len() < files.len());
    }
}
