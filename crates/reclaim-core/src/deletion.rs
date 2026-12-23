//! Checks an item one last time and moves it to the Recycle Bin.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use windows_sys::Win32::Foundation::{
    ERROR_ACCESS_DENIED, ERROR_FILE_NOT_FOUND, ERROR_LOCK_VIOLATION, ERROR_PATH_NOT_FOUND,
    ERROR_SHARING_VIOLATION,
};

use crate::protection::{KnownPaths, ProtectionMap};
use crate::recycle::Bin;
use crate::scan::CancelToken;
use crate::suggestions::freed_bytes;
use crate::tree::{Entry, EntryId, EntryKind, FileTree, display_path};
use crate::win::{self, ItemInfo, ListBuffer, RawEntry};

/// Longer paths cannot be restored from the Recycle Bin reliably.
const MAX_PATH: usize = 259;

/// Why an item was left where it is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", tag = "kind", content = "code")]
pub enum LeftReason {
    Protected,
    /// Something in it is different from what was scanned.
    Changed,
    Missing,
    InUse,
    AccessDenied,
    /// The drive has no Recycle Bin, or it is turned off.
    NoBin,
    /// Too large, or the bin is so full that Windows would delete older items.
    BinFull,
    /// The path is too long or has a name that Windows cannot restore.
    UnsupportedPath,
    Cancelled,
    /// The history could not be written, so nothing would show where it went.
    NoHistory,
    /// Any other Windows error code.
    Os(u32),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Moved {
    /// Where the item is in the Recycle Bin.
    pub recycled: PathBuf,
    /// Tells a restored item from a new one with the same name.
    pub file_id: Option<u128>,
}

/// Leaves out duplicates and everything inside another selected folder.
pub fn without_nested(tree: &FileTree, ids: &[EntryId]) -> Vec<EntryId> {
    let selected: HashSet<EntryId> = ids.iter().copied().collect();
    let mut seen = HashSet::new();
    ids.iter()
        .copied()
        .filter(|id| {
            let mut above = tree.get(*id).parent;
            while let Some(parent) = above {
                if selected.contains(&parent) {
                    return false;
                }
                above = tree.get(parent).parent;
            }
            seen.insert(*id)
        })
        .collect()
}

/// Space that emptying the bin would free, for each item and for all together.
/// The total can be higher, when the items share hardlinked data.
pub fn space_to_free(tree: &FileTree, ids: &[EntryId]) -> (Vec<u64>, u64) {
    let mut link_counts = HashMap::new();
    let mut link_count = |tree: &FileTree, id: EntryId| {
        *link_counts
            .entry(id)
            .or_insert_with(|| win::link_count(&tree.path(id)))
    };
    let each = ids
        .iter()
        .map(|id| freed_bytes(tree, &[*id], &mut link_count))
        .collect();
    (each, freed_bytes(tree, ids, &mut link_count))
}

/// True if this very item, not just one with the same name, is at `path`.
pub fn is_same_item(path: &Path, file_id: Option<u128>) -> bool {
    win::open_item(path, false)
        .ok()
        .and_then(|item| win::info(&item))
        .is_some_and(|info| file_id.is_some() && info.file_id == file_id)
}

pub fn file_id(path: &Path) -> Option<u128> {
    win::info(&win::open_item(path, false).ok()?)?.file_id
}

/// Whether the item is anywhere on the drive that `near` is on, even with a new
/// name. `None` if that cannot be said for sure.
pub fn is_on_drive(near: &Path, file_id: u128) -> Option<bool> {
    win::id_exists(&win::open_item(near, false).ok()?, file_id)
}

/// Moves items of one scan. Works out the protection again when it is created,
/// so it never relies on what the UI believes.
pub struct Mover<'a> {
    tree: &'a FileTree,
    protection: ProtectionMap,
    buffer: ListBuffer,
}

impl<'a> Mover<'a> {
    pub fn new(tree: &'a FileTree, incomplete: &HashSet<EntryId>, known: &KnownPaths) -> Self {
        Self {
            tree,
            protection: ProtectionMap::new(tree, incomplete, known),
            buffer: ListBuffer::new(),
        }
    }

    pub fn move_to_bin(&mut self, id: EntryId, cancel: &CancelToken) -> Result<Moved, LeftReason> {
        if self.protection.blocks_deletion(id).is_some() {
            return Err(LeftReason::Protected);
        }
        let entry = self.tree.get(id);
        let path = self.tree.path(id);
        if !is_supported(&path) {
            return Err(LeftReason::UnsupportedPath);
        }

        // Everything from here on refers to this open item. Replacing it or a
        // folder above it does not redirect the move to something else.
        let item = win::open_item(&path, true).map_err(to_reason)?;
        let before = win::info(&item).ok_or(LeftReason::Changed)?;
        if !is_unchanged(entry, &before)
            || !win::eq_ignore_case(before.path.as_ref(), path.as_ref())
        {
            return Err(LeftReason::Changed);
        }
        let size = if entry.kind == EntryKind::Directory {
            self.check_contents(id, &path, cancel)?
        } else {
            entry.logical_size.max(entry.size_on_disk)
        };

        let bin = Bin::of(&path).ok_or(LeftReason::NoBin)?;
        if !bin.has_room_for(size) {
            return Err(LeftReason::BinFull);
        }
        if cancel.is_cancelled() {
            return Err(LeftReason::Cancelled);
        }
        // Looking through a large folder takes a while.
        if win::info(&item).as_ref() != Some(&before) {
            return Err(LeftReason::Changed);
        }
        let recycled = bin
            .take(&item, &path, size)
            .map_err(|code| match to_reason(code) {
                // We were allowed to open it, so an open file inside stops it.
                LeftReason::AccessDenied if before.is_directory() => LeftReason::InUse,
                reason => reason,
            })?;
        Ok(Moved {
            recycled,
            file_id: before.file_id,
        })
    }

    /// Lists a folder again and compares it with the scan. Returns the size of
    /// everything inside, counting every name of hardlinked files.
    fn check_contents(
        &mut self,
        id: EntryId,
        path: &Path,
        cancel: &CancelToken,
    ) -> Result<u64, LeftReason> {
        let mut size = 0u64;
        let mut folders = vec![(id, path.to_owned())];
        while let Some((id, path)) = folders.pop() {
            let mut listed = Vec::new();
            win::list_directory(&path, &mut self.buffer, &mut listed, || {
                cancel.is_cancelled()
            })
            .map_err(to_reason)?;
            if cancel.is_cancelled() {
                return Err(LeftReason::Cancelled);
            }
            let now: HashMap<_, _> = listed
                .iter()
                .map(|raw| (raw.name.as_os_str(), raw))
                .collect();
            if listed.len() != self.tree.children(id).count() {
                return Err(LeftReason::Changed);
            }
            for (child, entry) in self.tree.children(id) {
                if !now.get(&*entry.name).is_some_and(|raw| is_same(entry, raw)) {
                    return Err(LeftReason::Changed);
                }
                if entry.kind == EntryKind::Directory {
                    folders.push((child, path.join(&*entry.name)));
                } else {
                    size = size.saturating_add(entry.logical_size.max(entry.size_on_disk));
                }
            }
        }
        Ok(size)
    }
}

/// Windows turns some names into others when a program does not use the `\\?\`
/// form, for example "a." into "a". Restoring would then go to the wrong place.
fn is_supported(path: &Path) -> bool {
    let shown = display_path(path);
    shown.encode_utf16().count() <= MAX_PATH
        && shown.as_bytes().get(1) == Some(&b':')
        && std::path::absolute(&shown).is_ok_and(|same| same.as_os_str() == shown.as_str())
        && Path::new(&shown).to_str() == path.to_str().and_then(|p| p.strip_prefix(r"\\?\"))
}

fn is_unchanged(entry: &Entry, now: &ItemInfo) -> bool {
    let kind = match entry.kind {
        EntryKind::File => !now.is_directory(),
        EntryKind::Directory => now.is_directory(),
        _ => false,
    };
    kind && !now.is_link()
        && !now.recalls_from_cloud()
        && (entry.file_id.is_none() || entry.file_id == now.file_id)
        && entry.created == now.created
        && (now.is_directory()
            || (entry.logical_size, entry.modified) == (now.logical_size, now.modified))
}

fn is_same(entry: &Entry, now: &RawEntry) -> bool {
    let kind = match entry.kind {
        EntryKind::File => !now.is_directory() && !now.is_link() && !now.recalls_from_cloud(),
        EntryKind::Directory => now.is_directory() && !now.is_link() && !now.recalls_from_cloud(),
        EntryKind::Link => now.is_link(),
        EntryKind::CloudFile | EntryKind::Excluded => false,
    };
    // Folder dates change with their contents, which are compared one by one.
    kind && entry.file_id == now.file_id
        && entry.created == now.created
        && (entry.kind != EntryKind::File
            || (entry.logical_size, entry.modified) == (now.logical_size, now.modified))
}

fn to_reason(code: u32) -> LeftReason {
    match code {
        ERROR_FILE_NOT_FOUND | ERROR_PATH_NOT_FOUND => LeftReason::Missing,
        ERROR_SHARING_VIOLATION | ERROR_LOCK_VIOLATION => LeftReason::InUse,
        ERROR_ACCESS_DENIED => LeftReason::AccessDenied,
        code => LeftReason::Os(code),
    }
}

/// Only files in a folder made for the test are moved, see `recycle::tests`.
#[cfg(test)]
mod tests {
    use super::*;
    use crate::recycle::tests::{remove_from_bin, test_folder};
    use crate::scan::{ScanOptions, ScanResult, scan};
    use crate::tree::fake::fake_tree;
    use std::fs;
    use std::process::Command;

    fn scan_folder(path: &Path) -> ScanResult {
        scan(path, &ScanOptions::default(), &CancelToken::new(), |_| {}).unwrap()
    }

    /// Moves one item of an earlier scan. Removes it from the bin on success.
    fn move_item(scan: &ScanResult, path: &Path, known: &KnownPaths) -> Result<(), LeftReason> {
        let incomplete = scan.skipped.iter().map(|(id, _)| *id).collect();
        let id = scan.tree.find(path).unwrap();
        let moved =
            Mover::new(&scan.tree, &incomplete, known).move_to_bin(id, &CancelToken::new())?;
        assert!(!path.exists());
        assert!(is_same_item(&moved.recycled, moved.file_id));
        remove_from_bin(&moved.recycled);
        Ok(())
    }

    /// Two writes within one step of the Windows clock, up to 16 ms, get the same
    /// date. Users are never that fast, but tests are.
    fn wait_for_clock() {
        std::thread::sleep(std::time::Duration::from_millis(40));
    }

    fn write(path: &Path, content: &str) {
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, content).unwrap();
    }

    #[test]
    fn unchanged_items_are_moved() {
        let dir = test_folder();
        write(&dir.path().join("a.txt"), "a");
        write(&dir.path().join(r"folder\sub\b.txt"), "b");
        write(&dir.path().join("keep.txt"), "keep");
        let scan = scan_folder(dir.path());
        let known = KnownPaths::default();
        assert_eq!(move_item(&scan, &dir.path().join("a.txt"), &known), Ok(()));
        assert_eq!(move_item(&scan, &dir.path().join("folder"), &known), Ok(()));
        assert!(dir.path().join("keep.txt").exists());
    }

    #[test]
    fn anything_that_changed_since_the_scan_stays() {
        type Change = fn(&Path);
        let changes: [(&str, Change); 7] = [
            ("content", |p| fs::write(p.join("a.txt"), "longer").unwrap()),
            ("same size", |p| fs::write(p.join("a.txt"), "2").unwrap()),
            ("nested", |p| fs::write(p.join(r"sub\b.txt"), "xx").unwrap()),
            ("added", |p| fs::write(p.join(r"sub\new.txt"), "").unwrap()),
            ("removed", |p| fs::remove_file(p.join("a.txt")).unwrap()),
            ("renamed", |p| {
                fs::rename(p.join("a.txt"), p.join("c.txt")).unwrap()
            }),
            ("replaced", |p| {
                let copy = p.with_extension("copy");
                write(&copy.join("a.txt"), "1");
                write(&copy.join(r"sub\b.txt"), "b");
                fs::remove_dir_all(p).unwrap();
                fs::rename(copy, p).unwrap();
            }),
        ];
        for (name, change) in changes {
            let dir = test_folder();
            let folder = dir.path().join("folder");
            write(&folder.join("a.txt"), "1");
            write(&folder.join(r"sub\b.txt"), "b");
            let scan = scan_folder(dir.path());
            wait_for_clock();
            change(&folder);
            let result = move_item(&scan, &folder, &KnownPaths::default());
            assert_eq!(result, Err(LeftReason::Changed), "{name}");
            assert!(folder.exists(), "{name}");
        }
    }

    #[test]
    fn single_files_are_checked_too() {
        let dir = test_folder();
        let (changed, gone) = (dir.path().join("a.txt"), dir.path().join("b.txt"));
        write(&changed, "1");
        write(&gone, "1");
        let scan = scan_folder(dir.path());
        wait_for_clock();
        fs::write(&changed, "2").unwrap();
        fs::remove_file(&gone).unwrap();
        let known = KnownPaths::default();
        assert_eq!(move_item(&scan, &changed, &known), Err(LeftReason::Changed));
        assert_eq!(move_item(&scan, &gone, &known), Err(LeftReason::Missing));
        assert_eq!(fs::read(&changed).unwrap(), b"2");
    }

    #[test]
    fn protected_items_and_the_scan_root_stay() {
        let dir = test_folder();
        let paths = [
            r"Program Files\app.exe",
            r"outer\Program Files\app.exe",
            r"vm\ext4.vhdx",
            r"tool\file.txt",
        ];
        for path in paths {
            write(&dir.path().join(path), "x");
        }
        let scan = scan_folder(dir.path());
        let known = KnownPaths {
            programs: vec![dir.path().join("tool")],
            ..KnownPaths::default()
        };
        for path in paths.iter().chain(&["outer", "vm", "tool", ""]) {
            let path = dir.path().join(path);
            let result = move_item(&scan, &path, &known);
            assert_eq!(result, Err(LeftReason::Protected), "{path:?}");
            assert!(path.exists());
        }
    }

    #[test]
    fn folders_around_an_excluded_folder_stay() {
        let dir = test_folder();
        write(&dir.path().join(r"parent\sub\skip\unseen.txt"), "unseen");
        write(&dir.path().join(r"parent\other\a.txt"), "a");
        let skip = dir.path().join(r"parent\sub\skip");
        let options = ScanOptions {
            excluded: vec![skip.clone()],
        };
        let scan = scan(dir.path(), &options, &CancelToken::new(), |_| {}).unwrap();
        let known = KnownPaths::default();
        let protection = ProtectionMap::new(&scan.tree, &HashSet::new(), &known);
        for path in [r"parent\sub\skip", r"parent\sub", "parent"] {
            let path = dir.path().join(path);
            let id = scan.tree.find(&path).unwrap();
            assert!(protection.blocks_deletion(id).is_some(), "{path:?}");
            let result = move_item(&scan, &path, &known);
            assert_eq!(result, Err(LeftReason::Protected), "{path:?}");
        }
        assert!(skip.join("unseen.txt").exists());
        let other = scan.tree.find(&dir.path().join(r"parent\other")).unwrap();
        assert_eq!(protection.blocks_deletion(other), None);
    }

    #[test]
    fn a_folder_replaced_by_a_link_is_not_followed() {
        let dir = test_folder();
        let (real, other) = (dir.path().join("real"), dir.path().join("other"));
        write(&real.join(r"cache\a.txt"), "1");
        let scan = scan_folder(dir.path());
        fs::rename(&real, &other).unwrap();
        let made = Command::new("cmd")
            .args(["/c", "mklink", "/J"])
            .args([&real, &other])
            .output()
            .unwrap();
        assert!(made.status.success());
        let known = KnownPaths::default();
        for path in [real.join("cache"), real.clone()] {
            let result = move_item(&scan, &path, &known);
            assert_eq!(result, Err(LeftReason::Changed), "{path:?}");
        }
        assert!(other.join(r"cache\a.txt").exists());

        // A link inside a folder moves with it. What it points to stays.
        write(&dir.path().join(r"holder\b.txt"), "b");
        let inner = dir.path().join(r"holder\link");
        fs::rename(&real, &inner).unwrap();
        let scan = scan_folder(dir.path());
        assert_eq!(
            move_item(&scan, &inner, &known),
            Err(LeftReason::Protected),
            "links themselves are not offered"
        );
        let id = scan.tree.find(&dir.path().join("holder")).unwrap();
        let moved = Mover::new(&scan.tree, &HashSet::new(), &known)
            .move_to_bin(id, &CancelToken::new())
            .unwrap();
        assert!(other.join(r"cache\a.txt").exists());
        // Only the link, so that the clean-up cannot follow it.
        fs::remove_dir(moved.recycled.join("link")).unwrap();
        remove_from_bin(&moved.recycled);
    }

    #[test]
    fn items_in_use_stay_whole() {
        let dir = test_folder();
        let folder = dir.path().join("folder");
        write(&folder.join("a.txt"), "a");
        write(&folder.join("open.txt"), "b");
        let scan = scan_folder(dir.path());
        let open = fs::File::open(folder.join("open.txt")).unwrap();
        let known = KnownPaths::default();
        assert_eq!(move_item(&scan, &folder, &known), Err(LeftReason::InUse));
        assert!(folder.join("a.txt").exists() && folder.join("open.txt").exists());
        drop(open);
        assert_eq!(move_item(&scan, &folder, &known), Ok(()));
    }

    #[test]
    fn items_that_do_not_fit_in_the_bin_stay() {
        let dir = test_folder();
        let folder = dir.path().join("folder");
        fs::create_dir(&folder).unwrap();
        // Has a huge size but takes no space on the disk.
        let file = folder.join("huge.bin");
        fs::write(&file, "").unwrap();
        let made = Command::new("fsutil")
            .args(["sparse", "setflag"])
            .arg(&file)
            .output()
            .unwrap();
        assert!(made.status.success());
        let huge = 4 * 1024 * 1024 * 1024 * 1024;
        let sized = fs::OpenOptions::new().write(true).open(&file).unwrap();
        sized.set_len(huge).unwrap();
        drop(sized);
        let scan = scan_folder(dir.path());
        for path in [&file, &folder] {
            let result = move_item(&scan, path, &KnownPaths::default());
            assert_eq!(result, Err(LeftReason::BinFull));
            assert_eq!(fs::metadata(&file).unwrap().len(), huge);
        }
    }

    #[test]
    fn a_cancelled_move_leaves_the_item() {
        let dir = test_folder();
        write(&dir.path().join("a.txt"), "a");
        let scan = scan_folder(dir.path());
        let cancel = CancelToken::new();
        cancel.cancel();
        let id = scan.tree.find(&dir.path().join("a.txt")).unwrap();
        let result = Mover::new(&scan.tree, &HashSet::new(), &KnownPaths::default())
            .move_to_bin(id, &cancel);
        assert_eq!(result, Err(LeftReason::Cancelled));
        assert!(dir.path().join("a.txt").exists());
    }

    #[test]
    fn names_that_windows_would_change_are_not_supported() {
        assert!(is_supported(Path::new(r"\\?\C:\a\b.txt")));
        for path in [
            r"\\?\C:\a\b.",
            r"\\?\C:\a\b ",
            r"\\?\C:\a.\b",
            r"\\?\UNC\server\share\a",
        ] {
            assert!(!is_supported(Path::new(path)), "{path}");
        }
        let long = format!(r"\\?\C:\{}", r"folder\".repeat(40));
        assert!(!is_supported(Path::new(&long)));
    }

    #[test]
    fn selected_items_inside_selected_folders_count_once() {
        let tree = fake_tree(r"D:\", &[(r"D:\a\b\c", 5), (r"D:\a\d", 7), (r"D:\e", 1)]);
        let at = |path: &str| tree.find(Path::new(path)).unwrap();
        let ids = [at(r"D:\a\b\c"), at(r"D:\e"), at(r"D:\a"), at(r"D:\e")];
        let kept = without_nested(&tree, &ids);
        assert_eq!(kept, [at(r"D:\e"), at(r"D:\a")]);
        assert_eq!(space_to_free(&tree, &kept), (vec![1, 12], 13));
    }
}
