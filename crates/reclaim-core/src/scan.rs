//! Parallel directory scanner.

use std::collections::HashMap;
use std::fmt;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::thread;
use std::time::Duration;

use serde::Serialize;
use windows_sys::Win32::Foundation::{
    ERROR_ACCESS_DENIED, ERROR_FILE_NOT_FOUND, ERROR_PATH_NOT_FOUND,
};

use crate::tree::{Entry, EntryId, EntryKind, FileTree, SkipReason};
use crate::win::{self, ListBuffer, RawEntry};

const PROGRESS_INTERVAL: Duration = Duration::from_millis(100);
const MAX_THREADS: usize = 8;

/// Stops a running scan from another thread.
#[derive(Debug, Clone, Default)]
pub struct CancelToken(Arc<AtomicBool>);

impl CancelToken {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn cancel(&self) {
        self.0.store(true, Ordering::Relaxed);
    }

    pub fn is_cancelled(&self) -> bool {
        self.0.load(Ordering::Relaxed)
    }
}

#[derive(Debug, Clone, Default)]
pub struct ScanOptions {
    /// Folders to leave out, including everything inside them.
    pub excluded: Vec<PathBuf>,
}

/// Running totals. Hardlinks are only resolved at the end, so `size_on_disk`
/// can be higher here than in the final result.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Progress {
    pub files: u64,
    pub directories: u64,
    pub size_on_disk: u64,
}

#[derive(Debug)]
pub struct ScanResult {
    pub tree: FileTree,
    /// Locations whose contents are missing or incomplete in `tree`.
    pub skipped: Vec<(EntryId, SkipReason)>,
}

#[derive(Debug)]
pub enum ScanError {
    Cancelled,
    /// The chosen location does not exist or cannot be opened.
    Root(io::Error),
}

impl fmt::Display for ScanError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Cancelled => write!(f, "scan cancelled"),
            Self::Root(error) => write!(f, "cannot scan this location: {error}"),
        }
    }
}

impl std::error::Error for ScanError {}

/// Scans `root` and blocks until it is done or cancelled. `on_progress` runs
/// on the calling thread, about ten times per second.
pub fn scan(
    root: &Path,
    options: &ScanOptions,
    cancel: &CancelToken,
    mut on_progress: impl FnMut(Progress),
) -> Result<ScanResult, ScanError> {
    // Also turns the path into its `\\?\` form, which has no length limit.
    let root = root.canonicalize().map_err(ScanError::Root)?;
    if !root.is_dir() {
        return Err(ScanError::Root(io::ErrorKind::NotADirectory.into()));
    }

    let scanner = Scanner::new(root, options, cancel);
    // Using every core made the UI drop frames for up to several seconds in
    // measurements. With half of them the pauses stayed well below a second.
    let threads =
        thread::available_parallelism().map_or(2, |n| (n.get() / 2).clamp(1, MAX_THREADS));
    thread::scope(|scope| {
        for _ in 0..threads {
            scope.spawn(|| scanner.work());
        }
        while !scanner.wait_until_finished(PROGRESS_INTERVAL) {
            on_progress(scanner.progress());
        }
    });
    if cancel.is_cancelled() {
        return Err(ScanError::Cancelled);
    }
    on_progress(scanner.progress());

    let Shared {
        entries, skipped, ..
    } = scanner
        .shared
        .into_inner()
        .unwrap_or_else(PoisonError::into_inner);
    let mut tree = FileTree {
        root_path: scanner.root,
        entries,
        hardlinks: HashMap::new(),
    };
    resolve_hardlinks(&mut tree);
    tree.sum_directories();
    Ok(ScanResult { tree, skipped })
}

struct Job {
    id: EntryId,
    path: PathBuf,
}

struct Shared {
    entries: Vec<Entry>,
    skipped: Vec<(EntryId, SkipReason)>,
    queue: Vec<Job>,
    /// Directories queued or being read. The scan is done when this is zero.
    pending: usize,
}

struct Scanner<'a> {
    root: PathBuf,
    excluded: Vec<PathBuf>,
    cancel: &'a CancelToken,
    shared: Mutex<Shared>,
    changed: Condvar,
    files: AtomicU64,
    directories: AtomicU64,
    size_on_disk: AtomicU64,
}

impl<'a> Scanner<'a> {
    fn new(root: PathBuf, options: &ScanOptions, cancel: &'a CancelToken) -> Self {
        let root_entry = Entry {
            name: root.as_os_str().into(),
            parent: None,
            kind: EntryKind::Directory,
            file_id: None,
            logical_size: 0,
            size_on_disk: 0,
            created: 0,
            modified: 0,
            counted_elsewhere: false,
            file_count: 0,
            first_child: 0,
            child_count: 0,
        };
        Self {
            // A folder that no longer exists has nothing to exclude.
            excluded: options
                .excluded
                .iter()
                .filter_map(|path| path.canonicalize().ok())
                .collect(),
            cancel,
            shared: Mutex::new(Shared {
                entries: vec![root_entry],
                skipped: Vec::new(),
                queue: vec![Job {
                    id: FileTree::ROOT,
                    path: root.clone(),
                }],
                pending: 1,
            }),
            root,
            changed: Condvar::new(),
            files: AtomicU64::new(0),
            directories: AtomicU64::new(0),
            size_on_disk: AtomicU64::new(0),
        }
    }

    fn lock(&self) -> MutexGuard<'_, Shared> {
        self.shared.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn progress(&self) -> Progress {
        Progress {
            files: self.files.load(Ordering::Relaxed),
            directories: self.directories.load(Ordering::Relaxed),
            size_on_disk: self.size_on_disk.load(Ordering::Relaxed),
        }
    }

    fn wait_until_finished(&self, timeout: Duration) -> bool {
        let (shared, _) = self
            .changed
            .wait_timeout_while(self.lock(), timeout, |s| {
                s.pending > 0 && !self.cancel.is_cancelled()
            })
            .unwrap_or_else(PoisonError::into_inner);
        shared.pending == 0 || self.cancel.is_cancelled()
    }

    fn work(&self) {
        let mut buffer = ListBuffer::new();
        while let Some(job) = self.next_job() {
            let _done = JobGuard(self);
            self.read_directory(job, &mut buffer);
        }
    }

    fn next_job(&self) -> Option<Job> {
        let mut shared = self.lock();
        loop {
            if self.cancel.is_cancelled() || shared.pending == 0 {
                return None;
            }
            if let Some(job) = shared.queue.pop() {
                return Some(job);
            }
            // The timeout is what lets idle workers notice a cancellation.
            shared = self
                .changed
                .wait_timeout(shared, PROGRESS_INTERVAL)
                .unwrap_or_else(PoisonError::into_inner)
                .0;
        }
    }

    fn read_directory(&self, job: Job, buffer: &mut ListBuffer) {
        let mut listed = Vec::new();
        let result = win::list_directory(&job.path, buffer, &mut listed, || {
            self.cancel.is_cancelled()
        });

        let mut children = Vec::with_capacity(listed.len());
        // Subdirectories to visit or report, by position in `children`.
        let mut to_visit = Vec::new();
        let mut cloud_only = Vec::new();
        let (mut files, mut bytes) = (0, 0);
        for raw in listed {
            if self.cancel.is_cancelled() {
                return;
            }
            let kind = self.classify(&job.path, &raw);
            let index = children.len() as u32;
            let mut size_on_disk = 0;
            match kind {
                EntryKind::Directory if raw.recalls_from_cloud() => cloud_only.push(index),
                EntryKind::Directory => to_visit.push((index, job.path.join(&raw.name))),
                EntryKind::File | EntryKind::CloudFile => {
                    size_on_disk = if raw.needs_size_query() {
                        win::size_on_disk(&job.path.join(&raw.name)).unwrap_or(raw.allocated)
                    } else {
                        raw.allocated
                    };
                    files += 1;
                    bytes += size_on_disk;
                }
                EntryKind::Link | EntryKind::Excluded => {}
            }
            let is_file = matches!(kind, EntryKind::File | EntryKind::CloudFile);
            children.push(Entry {
                name: raw.name.into_boxed_os_str(),
                parent: Some(job.id),
                kind,
                file_id: raw.file_id,
                logical_size: if is_file { raw.logical_size } else { 0 },
                size_on_disk,
                created: raw.created,
                modified: raw.modified,
                counted_elsewhere: false,
                file_count: 0,
                first_child: 0,
                child_count: 0,
            });
        }
        self.files.fetch_add(files, Ordering::Relaxed);
        self.size_on_disk.fetch_add(bytes, Ordering::Relaxed);
        self.directories.fetch_add(1, Ordering::Relaxed);

        let mut shared = self.lock();
        let first_child =
            EntryId::try_from(shared.entries.len()).expect("more than 4 billion entries");
        let parent = &mut shared.entries[job.id as usize];
        parent.first_child = first_child;
        parent.child_count = children.len() as u32;
        shared.entries.append(&mut children);
        if let Err(code) = result {
            shared.skipped.push((job.id, skip_reason(code)));
        }
        shared.skipped.extend(
            cloud_only
                .iter()
                .map(|index| (first_child + index, SkipReason::CloudOnly)),
        );
        shared.pending += to_visit.len();
        shared
            .queue
            .extend(to_visit.into_iter().map(|(index, path)| Job {
                id: first_child + index,
                path,
            }));
        drop(shared);
        self.changed.notify_all();
    }

    fn classify(&self, parent: &Path, raw: &RawEntry) -> EntryKind {
        if raw.is_link() {
            EntryKind::Link
        } else if !raw.is_directory() {
            if raw.recalls_from_cloud() {
                EntryKind::CloudFile
            } else {
                EntryKind::File
            }
        } else if self.is_excluded(parent, raw) {
            EntryKind::Excluded
        } else {
            EntryKind::Directory
        }
    }

    fn is_excluded(&self, parent: &Path, raw: &RawEntry) -> bool {
        !self.excluded.is_empty() && {
            let path = parent.join(&raw.name);
            self.excluded
                .iter()
                .any(|excluded| win::eq_ignore_case(excluded.as_os_str(), path.as_os_str()))
        }
    }
}

/// Marks a directory as finished even if reading it panics, so the other
/// threads never wait forever.
struct JobGuard<'a>(&'a Scanner<'a>);

impl Drop for JobGuard<'_> {
    fn drop(&mut self) {
        let mut shared = self.0.lock();
        shared.pending -= 1;
        let finished = shared.pending == 0;
        drop(shared);
        if finished {
            self.0.changed.notify_all();
        }
    }
}

fn skip_reason(code: u32) -> SkipReason {
    match code {
        ERROR_ACCESS_DENIED => SkipReason::AccessDenied,
        ERROR_FILE_NOT_FOUND | ERROR_PATH_NOT_FOUND => SkipReason::Vanished,
        code => SkipReason::Os(code),
    }
}

fn resolve_hardlinks(tree: &mut FileTree) {
    for group in tree.hardlink_groups() {
        if let Some(file_id) = tree.get(group[0]).file_id {
            tree.hardlinks.insert(file_id, group.len() as u32);
        }
        for id in &group[1..] {
            tree.entries[*id as usize].counted_elsewhere = true;
        }
    }
}
