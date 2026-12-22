//! In-memory result of a scan.

use std::collections::HashMap;
use std::ffi::{OsStr, OsString};
use std::path::{Path, PathBuf};

use serde::Serialize;

use crate::protection::{path_parts, starts_with};

/// Index of an entry in its [`FileTree`].
pub type EntryId = u32;

/// Why the contents of a location are not part of the results.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase", tag = "kind", content = "code")]
pub enum SkipReason {
    AccessDenied,
    /// Listing the folder would fetch its contents from the cloud provider.
    CloudOnly,
    /// The folder disappeared while the scan was running.
    Vanished,
    /// Any other Windows error code.
    Os(u32),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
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
    /// When the entry got its place on this drive, as a Windows `FILETIME`.
    pub(crate) created: i64,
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

    /// Last write time in milliseconds since 1970.
    pub fn modified_unix_ms(&self) -> i64 {
        (self.modified - UNIX_EPOCH_AS_FILETIME) / 10_000
    }

    /// What this entry adds to the totals of its parent.
    pub(crate) fn contribution(&self) -> (u64, u64) {
        if self.counted_elsewhere {
            (0, 0)
        } else {
            (self.logical_size, self.size_on_disk)
        }
    }
}

const UNIX_EPOCH_AS_FILETIME: i64 = 116_444_736_000_000_000;

pub(crate) fn unix_ms_to_filetime(unix_ms: i64) -> i64 {
    unix_ms * 10_000 + UNIX_EPOCH_AS_FILETIME
}

/// The path as users know it, without the `\\\\?\\` prefix used internally.
pub fn display_path(path: &Path) -> String {
    let path = path.display().to_string();
    match path.strip_prefix(r"\\?\UNC\") {
        Some(share) => format!(r"\\{share}"),
        None => path.strip_prefix(r"\\?\").unwrap_or(&path).to_owned(),
    }
}

/// All scanned entries. Children always come after their parent, and the
/// children of one directory are stored next to each other.
#[derive(Debug)]
pub struct FileTree {
    pub(crate) root_path: PathBuf,
    pub(crate) entries: Vec<Entry>,
    /// How many names each file with several names has in this scan.
    pub(crate) hardlinks: HashMap<u128, u32>,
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

    /// Newest time that an entry or anything inside it was created or written.
    /// Copied and extracted files are new here even if their write time is old.
    pub(crate) fn last_change_inside(&self, id: EntryId) -> i64 {
        let mut newest = 0;
        let mut stack = vec![id];
        while let Some(id) = stack.pop() {
            let entry = self.get(id);
            newest = newest.max(entry.modified).max(entry.created);
            stack.extend(self.children(id).map(|(id, _)| id));
        }
        newest
    }

    /// The direct child with this name, compared like Windows does for ASCII.
    pub fn child(&self, id: EntryId, name: &str) -> Option<EntryId> {
        self.children(id)
            .find(|(_, e)| e.name.eq_ignore_ascii_case(name))
            .map(|(id, _)| id)
    }

    /// The entry at a full path, if it was scanned.
    pub fn find(&self, path: &Path) -> Option<EntryId> {
        if !starts_with(path, &self.root_path) {
            return None;
        }
        let below_root = path_parts(path).split_off(path_parts(&self.root_path).len());
        below_root.iter().try_fold(Self::ROOT, |id, name| {
            self.children(id)
                .find(|(_, e)| e.name.to_string_lossy().to_lowercase() == *name)
                .map(|(id, _)| id)
        })
    }

    pub fn path(&self, id: EntryId) -> PathBuf {
        let mut path = self.root_path.clone();
        path.extend(self.names_from_root(id));
        path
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

/// Trees built from a list of paths, for tests that must not touch real files.
#[cfg(test)]
pub(crate) mod fake {
    use std::collections::VecDeque;

    use super::*;

    /// `files` holds full paths and sizes on disk. Folders are created as needed.
    pub fn fake_tree(root: &str, files: &[(&str, u64)]) -> FileTree {
        let root_path = PathBuf::from(root);
        let files: Vec<(Vec<String>, u64)> = files
            .iter()
            .map(|(path, size)| {
                let relative = display_path(Path::new(path));
                let relative = relative
                    .strip_prefix(&display_path(&root_path))
                    .unwrap_or_else(|| panic!("{path} is not inside {root}"));
                let parts = relative.split('\\').filter(|part| !part.is_empty());
                (parts.map(str::to_owned).collect(), *size)
            })
            .collect();

        let mut tree = FileTree {
            entries: vec![entry(root, None, EntryKind::Directory, 0)],
            root_path,
            hardlinks: HashMap::new(),
        };
        let mut queue = VecDeque::from([(FileTree::ROOT, files)]);
        while let Some((parent, files)) = queue.pop_front() {
            let first = tree.entries.len() as EntryId;
            let mut names: Vec<String> = Vec::new();
            for (parts, _) in &files {
                if !names.contains(&parts[0]) {
                    names.push(parts[0].clone());
                }
            }
            for name in &names {
                let mut below = Vec::new();
                let mut size = None;
                for (parts, bytes) in files.iter().filter(|(parts, _)| parts[0] == *name) {
                    match &parts[1..] {
                        [] => size = Some(*bytes),
                        rest => below.push((rest.to_vec(), *bytes)),
                    }
                }
                let kind = if below.is_empty() {
                    EntryKind::File
                } else {
                    EntryKind::Directory
                };
                let id = tree.entries.len() as EntryId;
                tree.entries
                    .push(entry(name, Some(parent), kind, size.unwrap_or(0)));
                if !below.is_empty() {
                    queue.push_back((id, below));
                }
            }
            tree.entries[parent as usize].first_child = first;
            tree.entries[parent as usize].child_count = names.len() as u32;
        }
        tree.sum_directories();
        tree
    }

    fn entry(name: &str, parent: Option<EntryId>, kind: EntryKind, size: u64) -> Entry {
        Entry {
            name: OsStr::new(name).into(),
            parent,
            kind,
            file_id: None,
            logical_size: size,
            size_on_disk: size,
            created: 0,
            modified: 0,
            counted_elsewhere: false,
            file_count: 0,
            first_child: 0,
            child_count: 0,
        }
    }
}
