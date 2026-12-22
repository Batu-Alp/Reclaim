//! The current scan, shared between commands.

use std::collections::HashSet;
use std::sync::{Arc, Mutex, MutexGuard, OnceLock, PoisonError};
use std::time::{SystemTime, UNIX_EPOCH};

use reclaim_core::{
    CancelToken, EntryId, KnownPaths, Protection, ProtectionMap, Query, ScanResult, Suggestion,
    suggestions,
};

#[derive(Default)]
pub struct AppState {
    running: Mutex<Option<CancelToken>>,
    current: Mutex<Option<Arc<Scan>>>,
    plan: Mutex<Option<Plan>>,
    next_id: Mutex<u32>,
}

/// Items the user is looking at in the last step before moving them. Only what
/// is in here can be moved, and only once.
pub struct Plan {
    pub id: u32,
    pub scan: Arc<Scan>,
    pub items: Vec<PlannedItem>,
}

#[derive(Clone, Copy)]
pub struct PlannedItem {
    pub id: EntryId,
    /// What emptying the bin will free.
    pub to_free: u64,
}

/// A finished scan. The id lets commands reject requests about an older scan,
/// whose entry ids would point at the wrong files.
pub struct Scan {
    pub id: u32,
    pub result: ScanResult,
    /// Same entries as `result.skipped`, for quick lookups.
    skipped: HashSet<EntryId>,
    last_query: Mutex<Option<(Query, Arc<Vec<EntryId>>)>>,
    protection: OnceLock<(KnownPaths, ProtectionMap)>,
    suggestions: OnceLock<Vec<Suggestion>>,
    /// Items moved to the Recycle Bin since the scan.
    moved: Mutex<HashSet<EntryId>>,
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
            let (known, protection) = self.protection();
            let now = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map_or(0, |time| time.as_millis() as i64);
            suggestions(tree, protection, known, now)
        })
    }

    fn protection(&self) -> &(KnownPaths, ProtectionMap) {
        self.protection.get_or_init(|| {
            let known = KnownPaths::detect();
            let map = ProtectionMap::new(&self.result.tree, &self.skipped, &known);
            (known, map)
        })
    }

    /// Why the user cannot select this entry.
    pub fn blocked(&self, id: EntryId) -> Option<Protection> {
        self.protection().1.blocks_deletion(id)
    }

    pub fn incomplete(&self) -> &HashSet<EntryId> {
        &self.skipped
    }

    pub fn mark_moved(&self, id: EntryId) {
        lock(&self.moved).insert(id);
    }

    /// True if this entry or a folder above it is in the Recycle Bin now.
    pub fn was_moved(&self, id: EntryId) -> bool {
        let moved = lock(&self.moved);
        let mut current = (!moved.is_empty()).then_some(id);
        while let Some(id) = current {
            if moved.contains(&id) {
                return true;
            }
            current = self.result.tree.get(id).parent;
        }
        false
    }

    /// True if the contents of this folder are missing or incomplete.
    pub fn is_incomplete(&self, id: EntryId) -> bool {
        self.skipped.contains(&id)
    }

    pub fn contains(&self, id: EntryId) -> bool {
        (id as usize) < self.result.tree.len()
    }
}

/// Marks a scan or a deletion as running until it is dropped.
pub struct Running<'a> {
    state: &'a AppState,
    pub cancel: CancelToken,
}

impl Drop for Running<'_> {
    fn drop(&mut self) {
        *lock(&self.state.running) = None;
    }
}

impl AppState {
    /// Returns `None` if a scan or a deletion is already running.
    pub fn begin(&self) -> Option<Running<'_>> {
        let mut running = lock(&self.running);
        if running.is_some() {
            return None;
        }
        let cancel = CancelToken::new();
        *running = Some(cancel.clone());
        Some(Running {
            state: self,
            cancel,
        })
    }

    pub fn begin_scan(&self) -> Option<Running<'_>> {
        let running = self.begin()?;
        // Two results in memory at once could take several hundred megabytes.
        *lock(&self.plan) = None;
        *lock(&self.current) = None;
        Some(running)
    }

    pub fn set_plan(&self, scan: Arc<Scan>, items: Vec<PlannedItem>) -> u32 {
        let id = self.new_id();
        *lock(&self.plan) = Some(Plan { id, scan, items });
        id
    }

    /// Hands out the plan once, and only if it is the latest one.
    pub fn take_plan(&self, id: u32) -> Option<Plan> {
        lock(&self.plan).take_if(|plan| plan.id == id)
    }

    fn new_id(&self) -> u32 {
        let mut next = lock(&self.next_id);
        *next += 1;
        *next
    }

    pub fn cancel(&self) {
        if let Some(cancel) = lock(&self.running).as_ref() {
            cancel.cancel();
        }
    }

    pub fn finish_scan(&self, result: ScanResult) -> Arc<Scan> {
        let scan = Arc::new(Scan {
            id: self.new_id(),
            skipped: result.skipped.iter().map(|(id, _)| *id).collect(),
            result,
            last_query: Mutex::default(),
            protection: OnceLock::new(),
            suggestions: OnceLock::new(),
            moved: Mutex::default(),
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
        state.cancel();
        assert!(running.cancel.is_cancelled());
        drop(running);
        assert!(!state.begin_scan().unwrap().cancel.is_cancelled());
    }

    #[test]
    fn a_plan_is_used_once_and_only_the_latest_counts() {
        let state = AppState::default();
        let scan = state.finish_scan(scan_source());
        let first = state.set_plan(Arc::clone(&scan), Vec::new());
        let second = state.set_plan(Arc::clone(&scan), Vec::new());
        assert!(state.take_plan(first).is_none());
        assert!(state.take_plan(second).is_some());
        assert!(state.take_plan(second).is_none());
        let third = state.set_plan(scan, Vec::new());
        drop(state.begin_scan().unwrap());
        assert!(state.take_plan(third).is_none());
    }

    #[test]
    fn everything_inside_a_moved_folder_counts_as_moved() {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
        let result = scan(root, &ScanOptions::default(), &CancelToken::new(), |_| {});
        let scan = AppState::default().finish_scan(result.unwrap());
        let tree = &scan.result.tree;
        let folder = tree.child(0, "src").unwrap();
        let file = tree.child(folder, "main.rs").unwrap();
        assert!(!scan.was_moved(file));
        scan.mark_moved(folder);
        assert!(scan.was_moved(folder) && scan.was_moved(file));
        assert!(!scan.was_moved(tree.child(0, "Cargo.toml").unwrap()));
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
