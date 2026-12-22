//! In-memory result of a scan.

use std::collections::HashMap;
use std::ffi::{OsStr, OsString};
use std::path::PathBuf;

/// Index of an entry in its [`FileTree`].
pub type EntryId = u32;

/// Why the contents of a location are not part of the results.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SkipReason {
    AccessDenied,
    /// Listing the folder would fetch its contents from the cloud provider.
    CloudOnly,
    /// The folder disappeared while the scan was running.
    Vanished,
    /// Any other Windows error code.
    Os(u32),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EntryKind {
    File,
    /// A file whose content is not fully stored on this machine.
    CloudFile,
    Directory,
    /// Junction, symlink or mount point. Never followed.
    Link,
    /// A folder the user excluded from the scan.
    Excluded,
}

#[derive(Debug, Clone)]
pub struct Entry {
    pub name: Box<OsStr>,
    /// `None` only for the scan root.
    pub parent: Option<EntryId>,
    pub kind: EntryKind,
    /// File system id, used to recognise hardlinks and replaced files.
    pub file_id: Option<u128>,
    /// Size of the content. For directories, the sum of everything inside.
    pub logical_size: u64,
    /// Space used on disk. For directories, the sum of everything inside,
    /// with hardlinked data counted once.
    pub size_on_disk: u64,
    /// Last write time as a Windows `FILETIME`.
    pub modified: i64,
    /// True if this data is already counted under another path in the scan.
    pub counted_elsewhere: bool,
    /// Number of files inside. Zero for anything but directories.
    pub file_count: u32,
    pub(crate) first_child: EntryId,
    pub(crate) child_count: u32,
}

impl Entry {
    pub fn is_file(&self) -> bool {
        matches!(self.kind, EntryKind::File | EntryKind::CloudFile)
    }

    /// What this entry adds to the totals of its parent.
    fn contribution(&self) -> (u64, u64) {
        if self.counted_elsewhere {
            (0, 0)
        } else {
            (self.logical_size, self.size_on_disk)
        }
    }
}

/// All scanned entries. Children always come after their parent, and the
/// children of one directory are stored next to each other.
#[derive(Debug)]
pub struct FileTree {
    pub(crate) root_path: PathBuf,
    pub(crate) entries: Vec<Entry>,
}

impl FileTree {
    pub const ROOT: EntryId = 0;

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    pub fn get(&self, id: EntryId) -> &Entry {
        &self.entries[id as usize]
    }

    pub fn root(&self) -> &Entry {
        self.get(Self::ROOT)
    }

    pub fn children(&self, id: EntryId) -> impl Iterator<Item = (EntryId, &Entry)> {
        let entry = self.get(id);
        (entry.first_child..entry.first_child + entry.child_count).map(|id| (id, self.get(id)))
    }

    pub fn iter(&self) -> impl Iterator<Item = (EntryId, &Entry)> {
        self.entries
            .iter()
            .enumerate()
            .map(|(i, e)| (i as EntryId, e))
    }

    pub fn path(&self, id: EntryId) -> PathBuf {
        let mut path = self.root_path.clone();
        path.extend(self.names_from_root(id));
        path
    }

    /// Files using the most disk space, largest first.
    pub fn largest_files(&self, limit: usize) -> Vec<EntryId> {
        self.largest(limit, |e| e.is_file() && !e.counted_elsewhere)
    }

    /// Directories using the most disk space, largest first, without the root.
    pub fn largest_directories(&self, limit: usize) -> Vec<EntryId> {
        self.largest(limit, |e| {
            e.kind == EntryKind::Directory && e.parent.is_some()
        })
    }

    fn largest(&self, limit: usize, keep: impl Fn(&Entry) -> bool) -> Vec<EntryId> {
        let mut ids: Vec<EntryId> = self
            .iter()
            .filter(|(_, e)| keep(e))
            .map(|(id, _)| id)
            .collect();
        let key = |id: &EntryId| (std::cmp::Reverse(self.get(*id).size_on_disk), *id);
        if limit < ids.len() {
            ids.select_nth_unstable_by_key(limit, key);
            ids.truncate(limit);
        }
        ids.sort_unstable_by_key(key);
        ids
    }

    fn names_from_root(&self, id: EntryId) -> Vec<&OsStr> {
        let mut names = Vec::new();
        let mut current = self.get(id);
        while let Some(parent) = current.parent {
            names.push(&*current.name);
            current = self.get(parent);
        }
        names.reverse();
        names
    }

    /// Groups of files that share the same data. The first path in name order
    /// leads each group, so results do not depend on thread timing.
    pub(crate) fn hardlink_groups(&self) -> Vec<Vec<EntryId>> {
        let mut first_seen: HashMap<u128, EntryId> = HashMap::with_capacity(self.len());
        let mut groups: HashMap<u128, Vec<EntryId>> = HashMap::new();
        for (id, entry) in self.iter().filter(|(_, e)| e.is_file()) {
            let Some(file_id) = entry.file_id else {
                continue;
            };
            match first_seen.get(&file_id) {
                Some(first) => groups
                    .entry(file_id)
                    .or_insert_with(|| vec![*first])
                    .push(id),
                None => {
                    first_seen.insert(file_id, id);
                }
            }
        }
        let mut groups: Vec<_> = groups.into_values().collect();
        for group in &mut groups {
            group.sort_by_cached_key(|id| -> Vec<OsString> {
                self.names_from_root(*id)
                    .into_iter()
                    .map(OsStr::to_os_string)
                    .collect()
            });
        }
        groups
    }

    /// Fills in directory totals. Must run once, after hardlinks are resolved.
    pub(crate) fn sum_directories(&mut self) {
        // Children come after their parent, so going backwards completes every
        // directory before it is added to the one above.
        for i in (1..self.entries.len()).rev() {
            let entry = &self.entries[i];
            let (logical, on_disk) = entry.contribution();
            let files = if entry.is_file() { 1 } else { entry.file_count };
            let parent = entry.parent.expect("only the root has no parent") as usize;
            let parent = &mut self.entries[parent];
            parent.logical_size += logical;
            parent.size_on_disk += on_disk;
            parent.file_count += files;
        }
    }
}
