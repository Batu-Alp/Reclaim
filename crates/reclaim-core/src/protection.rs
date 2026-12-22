//! Decides what must never be deleted.
//!
//! These rules are deliberately strict: a wrong "protected" costs some disk
//! space, a wrong "deletable" can break the user's system.

use std::collections::{HashMap, HashSet};
use std::path::{Component, Path, PathBuf};

use serde::Serialize;

use crate::tree::{EntryId, EntryKind, FileTree};
use crate::win;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Protection {
    /// Part of Windows, or data shared by all users of the computer.
    Windows,
    /// Installed programs. They have to be uninstalled instead.
    Programs,
    /// Linux distributions and Docker data.
    Wsl,
    /// `node_modules` that belong to an app or an editor extension.
    AppModules,
    /// Deleting a synced file also deletes it from the cloud.
    Cloud,
    /// Folders that Windows expects to exist, such as `Users` or `Documents`.
    SystemFolder,
    /// Not fully scanned, so nobody knows what is inside.
    Unknown,
    /// Takes no space itself, and what it points to is somewhere else.
    Link,
}

/// Locations that differ between computers.
#[derive(Debug, Clone, Default)]
pub struct KnownPaths {
    pub windows: Vec<PathBuf>,
    pub programs: Vec<PathBuf>,
    pub wsl: Vec<PathBuf>,
    pub cloud: Vec<PathBuf>,
    pub downloads: Vec<PathBuf>,
    /// Desktop, Documents and so on. Their contents are not protected.
    pub personal: Vec<PathBuf>,
}

impl KnownPaths {
    pub fn detect() -> Self {
        let from_env = |names: &[&str]| -> Vec<PathBuf> {
            names
                .iter()
                .filter_map(std::env::var_os)
                .filter(|value| !value.is_empty())
                .map(PathBuf::from)
                .collect()
        };
        let personal = win::personal_folders();
        let mut programs = win::install_locations();
        // Tools without an installer are often made available this way.
        if let Some(path) = std::env::var_os("PATH") {
            programs.extend(std::env::split_paths(&path));
        }
        programs.extend(
            std::env::current_exe()
                .ok()
                .and_then(|exe| exe.parent().map(Path::to_owned)),
        );
        // A careless entry such as `C:\` must not protect everything.
        let mut needed = from_env(&["USERPROFILE", "LOCALAPPDATA", "APPDATA", "TEMP"]);
        needed.extend(personal.iter().cloned());
        programs.retain(|path| is_specific(path, &needed));
        programs.extend(from_env(&[
            "ProgramFiles",
            "ProgramFiles(x86)",
            "ProgramW6432",
        ]));
        Self {
            windows: from_env(&["SystemRoot", "ProgramData"]),
            programs,
            wsl: win::wsl_locations(),
            cloud: from_env(&["OneDrive", "OneDriveConsumer", "OneDriveCommercial"]),
            downloads: win::downloads_folder().into_iter().collect(),
            personal,
        }
    }

    fn protected(&self) -> impl Iterator<Item = (&PathBuf, Protection)> {
        self.windows
            .iter()
            .map(|p| (p, Protection::Windows))
            .chain(self.programs.iter().map(|p| (p, Protection::Programs)))
            .chain(self.wsl.iter().map(|p| (p, Protection::Wsl)))
            .chain(self.cloud.iter().map(|p| (p, Protection::Cloud)))
    }
}

/// True for a full path that is not above or the same as a needed folder.
fn is_specific(path: &Path, needed: &[PathBuf]) -> bool {
    path.is_absolute()
        && !path_parts(path).is_empty()
        && !needed.iter().any(|folder| starts_with(folder, path))
}

/// Uninstallers sit in the folder of their program.
fn is_uninstaller(name: &str) -> bool {
    matches!(name, "uninstall.exe" | "uninst.exe")
        || name
            .strip_prefix("unins")
            .and_then(|rest| rest.strip_suffix(".exe"))
            .is_some_and(|number| number.len() == 3 && number.bytes().all(|b| b.is_ascii_digit()))
}

/// What is protected in one scan.
#[derive(Debug)]
pub struct ProtectionMap {
    /// The entry itself is protected, directly or by a folder above it.
    own: Vec<Option<Protection>>,
    /// Something inside the entry is protected.
    inside: Vec<Option<Protection>>,
}

impl ProtectionMap {
    pub fn new(tree: &FileTree, incomplete: &HashSet<EntryId>, known: &KnownPaths) -> Self {
        let mut known_entries = HashMap::new();
        let mut root = Context::default();
        for part in path_parts(&tree.root_path) {
            root = root.enter(&part, true);
        }
        for (path, protection) in known.protected() {
            if starts_with(&tree.root_path, path) {
                root.inherited = Some(protection);
            } else if let Some(id) = tree.find(path) {
                known_entries.insert(id, protection);
            }
        }

        let personal: HashSet<_> = known.personal.iter().filter_map(|p| tree.find(p)).collect();
        let mut with_uninstaller = HashSet::new();
        for (_, entry) in tree.iter().filter(|(_, e)| e.is_file()) {
            // Checked first, because lowercasing every name takes time.
            if !entry
                .name
                .as_encoded_bytes()
                .to_ascii_lowercase()
                .starts_with(b"unins")
            {
                continue;
            }
            if is_uninstaller(&entry.name.to_string_lossy().to_lowercase()) {
                with_uninstaller.extend(entry.parent);
            }
        }

        let mut contexts = Vec::with_capacity(tree.len());
        for (id, entry) in tree.iter() {
            let context = match entry.parent {
                None => root,
                Some(parent) => {
                    let parent: &Context = &contexts[parent as usize];
                    let is_directory = !entry.is_file();
                    let mut context =
                        parent.enter(&entry.name.to_string_lossy().to_lowercase(), is_directory);
                    if let Some(protection) = known_entries.get(&id) {
                        context.inherited.get_or_insert(*protection);
                    }
                    if personal.contains(&id) {
                        context.own.get_or_insert(Protection::SystemFolder);
                    }
                    // Someone may have saved an uninstaller in Downloads.
                    if context.own.is_none() && with_uninstaller.contains(&id) {
                        context.inherited.get_or_insert(Protection::Programs);
                    }
                    if entry.kind == EntryKind::CloudFile {
                        context.inherited.get_or_insert(Protection::Cloud);
                    }
                    if entry.kind == EntryKind::Excluded || incomplete.contains(&id) {
                        context.own.get_or_insert(Protection::Unknown);
                    }
                    context
                }
            };
            contexts.push(context);
        }

        let mut own: Vec<_> = contexts.iter().map(|c| c.inherited.or(c.own)).collect();
        let mut inside = vec![None; own.len()];
        // Children come after their parent, so this carries marks up to the root.
        for id in (1..own.len()).rev() {
            let parent = tree.get(id as EntryId).parent.expect("not the root") as usize;
            if inside[parent].is_none() {
                inside[parent] = own[id].or(inside[id]);
            }
        }
        // Not passed on: a folder with a link in it can still be deleted. The
        // scan root is never offered, because it is what the user asked about.
        for (id, _) in tree.iter().filter(|(_, e)| e.kind == EntryKind::Link) {
            own[id as usize].get_or_insert(Protection::Link);
        }
        own[FileTree::ROOT as usize].get_or_insert(Protection::SystemFolder);
        Self { own, inside }
    }

    /// Why the entry itself is protected.
    pub fn of(&self, id: EntryId) -> Option<Protection> {
        self.own[id as usize]
    }

    /// Why the entry cannot be deleted, because of itself or its contents.
    pub fn blocks_deletion(&self, id: EntryId) -> Option<Protection> {
        self.of(id).or(self.inside[id as usize])
    }
}

/// What the path so far says about the entries below it.
#[derive(Debug, Clone, Copy, Default)]
struct Context {
    depth: u32,
    /// Applies to the entry and everything inside it.
    inherited: Option<Protection>,
    /// Applies to the entry only.
    own: Option<Protection>,
    in_users: bool,
    in_app_data: bool,
    in_dot_folder: bool,
    in_editor_extensions: bool,
    in_resources: bool,
    /// Inside `resources\app`, where desktop apps keep their own code.
    in_packaged_app: bool,
}

impl Context {
    /// `name` must be lowercase.
    fn enter(&self, name: &str, is_directory: bool) -> Self {
        let depth = self.depth + 1;
        let mut next = Self {
            depth,
            own: None,
            in_users: self.in_users || (depth == 1 && name == "users"),
            in_app_data: self.in_app_data || (is_directory && name == "appdata"),
            in_dot_folder: name.starts_with('.'),
            in_editor_extensions: self.in_editor_extensions
                || (self.in_dot_folder && name == "extensions"),
            in_resources: name == "resources",
            in_packaged_app: self.in_packaged_app || (self.in_resources && name == "app"),
            ..*self
        };
        if next.inherited.is_none() {
            next.inherited = next.protection_of(name, is_directory, self);
        }
        if next.is_system_folder(name, self) {
            next.own = Some(Protection::SystemFolder);
        }
        next
    }

    fn protection_of(&self, name: &str, is_directory: bool, parent: &Self) -> Option<Protection> {
        if self.depth == 1 && is_top_level_system_item(name) {
            return Some(Protection::Windows);
        }
        if !is_directory {
            return matches!(name, "ext4.vhdx" | "docker_data.vhdx").then_some(Protection::Wsl);
        }
        match name {
            "program files" | "program files (x86)" | "program files (arm64)" | "windowsapps" => {
                Some(Protection::Programs)
            }
            "programs" if parent.in_app_data => Some(Protection::Programs),
            "dockerdesktopwsl" => Some(Protection::Wsl),
            "wsl" | "rootfs" if parent.in_app_data => Some(Protection::Wsl),
            "node_modules"
                if self.in_app_data || self.in_editor_extensions || self.in_packaged_app =>
            {
                Some(Protection::AppModules)
            }
            _ if self.in_users && self.depth == 3 && is_onedrive(name) => Some(Protection::Cloud),
            _ => None,
        }
    }

    fn is_system_folder(&self, name: &str, parent: &Self) -> bool {
        (self.in_users && self.depth <= 2)
            || (self.in_users && self.depth == 3 && is_personal_folder(name))
            || name == "appdata"
            || (parent.in_app_data
                && self.in_users
                && self.depth == 4
                && matches!(name, "local" | "locallow" | "roaming"))
    }
}

fn is_personal_folder(name: &str) -> bool {
    matches!(
        name,
        "desktop" | "documents" | "downloads" | "music" | "pictures" | "videos"
    )
}

fn is_onedrive(name: &str) -> bool {
    name == "onedrive" || name.starts_with("onedrive - ")
}

fn is_top_level_system_item(name: &str) -> bool {
    matches!(
        name,
        "windows"
            | "windows.old"
            | "programdata"
            | "system volume information"
            | "recovery"
            | "boot"
            | "efi"
            | "perflogs"
            | "config.msi"
            | "msocache"
            | "bootmgr"
            | "bootnxt"
            | "pagefile.sys"
            | "hiberfil.sys"
            | "swapfile.sys"
            | "dumpstack.log"
            | "dumpstack.log.tmp"
    ) || name.starts_with('$')
}

/// Folder names below the drive, in lowercase.
pub(crate) fn path_parts(path: &Path) -> Vec<String> {
    path.components()
        .filter_map(|part| match part {
            Component::Normal(name) => Some(name.to_string_lossy().to_lowercase()),
            _ => None,
        })
        .collect()
}

/// Like `Path::starts_with`, but the way Windows compares paths. Also treats
/// `\\?\C:\` and `C:\` as the same drive.
pub(crate) fn starts_with(path: &Path, base: &Path) -> bool {
    let (path_parts, base_parts) = (path_parts(path), path_parts(base));
    same_drive(path, base) && path_parts.starts_with(&base_parts)
}

pub(crate) fn same_drive(a: &Path, b: &Path) -> bool {
    let drive = |path: &Path| {
        let shown = crate::tree::display_path(path);
        match Path::new(&shown).components().next() {
            Some(Component::Prefix(prefix)) => Some(prefix.as_os_str().to_ascii_lowercase()),
            _ => None,
        }
    };
    let a = drive(a);
    a.is_some() && a == drive(b)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tree::fake::fake_tree;

    fn known() -> KnownPaths {
        KnownPaths {
            wsl: vec![r"\\?\F:\Linux\Ubuntu".into()],
            programs: vec![r"D:\Tools\bin".into()],
            personal: vec![r"E:\Moved\Documents".into()],
            cloud: vec![r"C:\Synced".into()],
            ..KnownPaths::default()
        }
    }

    /// Protection of the last item in `path`, scanned from `root`.
    fn blocked_from(root: &str, path: &str) -> Option<Protection> {
        let tree = fake_tree(root, &[(path, 1)]);
        let map = ProtectionMap::new(&tree, &HashSet::new(), &known());
        map.blocks_deletion(tree.find(Path::new(path)).unwrap())
    }

    fn blocked(path: &str) -> Option<Protection> {
        blocked_from(&path[..3], path)
    }

    #[test]
    fn protected_locations_cannot_be_deleted() {
        use Protection::*;
        for (path, expected) in [
            (r"C:\Windows\System32\kernel32.dll", Windows),
            (r"C:\WINDOWS\Temp\a.tmp", Windows),
            (r"D:\Windows.old\Users\a.txt", Windows),
            (r"C:\ProgramData\App\data.bin", Windows),
            (r"C:\hiberfil.sys", Windows),
            (r"C:\pagefile.sys", Windows),
            (r"E:\PageFile.sys", Windows),
            (r"C:\$Recycle.Bin\S-1\$R1.zip", Windows),
            (r"C:\Program Files\App\app.exe", Programs),
            (r"C:\Program Files (x86)\App\app.exe", Programs),
            (r"E:\Program Files\nodejs\node.exe", Programs),
            (r"E:\Backup\Program Files\App\app.exe", Programs),
            (r"C:\Users\me\AppData\Local\Programs\Editor\e.exe", Programs),
            (r"D:\Tools\bin\tool.exe", Programs),
            (r"D:\Game\unins000.exe", Programs),
            (r"D:\App\Uninstall.exe", Programs),
            (r"F:\Linux\Ubuntu\notes.txt", Wsl),
            (r"D:\vm\ext4.vhdx", Wsl),
            (r"F:\Docker\DockerDesktopWSL\main\x.bin", Wsl),
            (r"C:\Users\me\AppData\Local\Docker\wsl\x.vhdx", Wsl),
            (
                r"C:\Users\me\AppData\Roaming\npm\node_modules\a\i.js",
                AppModules,
            ),
            (
                r"C:\Users\me\.vscode\extensions\x\node_modules\a.js",
                AppModules,
            ),
            (
                r"C:\Users\me\.windsurf\extensions\x\node_modules\a.js",
                AppModules,
            ),
            (r"E:\Editor\resources\app\node_modules\a.js", AppModules),
            (r"C:\Users\me\OneDrive\photo.jpg", Cloud),
            (r"C:\Users\me\OneDrive - Company\report.docx", Cloud),
            (r"C:\Synced\file.txt", Cloud),
        ] {
            assert_eq!(blocked(path), Some(expected), "{path}");
        }
    }

    #[test]
    fn ordinary_files_are_not_protected() {
        for path in [
            r"C:\Users\me\Downloads\setup.exe",
            r"C:\Users\me\Downloads\uninstall.exe",
            r"D:\Tools\other\tool.exe",
            r"E:\Moved\Documents\uninstall.exe",
            r"D:\App\uninstall notes.txt",
            r"C:\Users\me\project\node_modules\a\index.js",
            r"C:\Users\me\AppData\Local\Temp\a.tmp",
            r"D:\extensions\node_modules\a.js",
            r"D:\web\resources\node_modules\a.js",
            r"D:\backup\windows\notes.txt",
            r"D:\Programs\notes.txt",
            r"F:\Linux\Other\notes.txt",
            r"D:\OneDrive notes\a.txt",
        ] {
            assert_eq!(blocked(path), None, "{path}");
        }
    }

    #[test]
    fn the_result_does_not_depend_on_where_the_scan_started() {
        for (root, path, expected) in [
            (
                r"\\?\C:\Windows\Temp",
                r"C:\Windows\Temp\a.tmp",
                Protection::Windows,
            ),
            (
                r"F:\Linux\Ubuntu\sub",
                r"F:\Linux\Ubuntu\sub\a",
                Protection::Wsl,
            ),
            (
                r"C:\Users\me\AppData\Roaming",
                r"C:\Users\me\AppData\Roaming\x\node_modules\a.js",
                Protection::AppModules,
            ),
            (
                r"C:\Users\me\.vscode",
                r"C:\Users\me\.vscode\extensions\x\node_modules\a.js",
                Protection::AppModules,
            ),
        ] {
            assert_eq!(blocked_from(root, path), Some(expected), "{root}");
        }
        assert_eq!(blocked_from(r"D:\data", r"D:\data\windows\a.txt"), None);
    }

    #[test]
    fn a_folder_is_blocked_by_what_it_contains() {
        let tree = fake_tree(
            r"C:\",
            &[
                (r"C:\Users\me\AppData\Local\Tool\app\node_modules\a.js", 1),
                (r"C:\Users\me\AppData\Local\Tool\cache\b.bin", 1),
                (r"C:\stuff\vm\ext4.vhdx", 1),
            ],
        );
        let map = ProtectionMap::new(&tree, &HashSet::new(), &known());
        let at = |path: &str| tree.find(Path::new(path)).unwrap();

        let tool = at(r"C:\Users\me\AppData\Local\Tool");
        assert_eq!(map.of(tool), None);
        assert_eq!(map.blocks_deletion(tool), Some(Protection::AppModules));
        assert_eq!(map.blocks_deletion(at(r"C:\stuff")), Some(Protection::Wsl));
        let cache = at(r"C:\Users\me\AppData\Local\Tool\cache");
        assert_eq!(map.blocks_deletion(cache), None);
        assert!(map.blocks_deletion(FileTree::ROOT).is_some());
    }

    #[test]
    fn folders_that_windows_needs_are_protected_but_not_their_contents() {
        let file = r"C:\Users\me\AppData\Local\Tool\a.bin";
        let tree = fake_tree(r"C:\", &[(file, 1)]);
        let map = ProtectionMap::new(&tree, &HashSet::new(), &known());
        let of = |path: &str| map.of(tree.find(Path::new(path)).unwrap());
        for path in [
            r"C:\Users",
            r"C:\Users\me",
            r"C:\Users\me\AppData",
            r"C:\Users\me\AppData\Local",
        ] {
            assert_eq!(of(path), Some(Protection::SystemFolder), "{path}");
        }
        assert_eq!(of(r"C:\Users\me\AppData\Local\Tool"), None);
    }

    #[test]
    fn programs_are_protected_wherever_they_are_installed() {
        let tree = fake_tree(
            r"D:\",
            &[
                (r"D:\Game\unins000.exe", 1),
                (r"D:\Game\data\level.pak", 1),
                (r"D:\Tools\bin\tool.exe", 1),
                (r"D:\Tools\cache\a.bin", 1),
            ],
        );
        let map = ProtectionMap::new(&tree, &HashSet::new(), &known());
        let blocks = |path: &str| map.blocks_deletion(tree.find(Path::new(path)).unwrap());
        assert_eq!(
            blocks(r"D:\Game\data\level.pak"),
            Some(Protection::Programs)
        );
        assert_eq!(blocks(r"D:\Tools"), Some(Protection::Programs));
        assert_eq!(blocks(r"D:\Tools\cache"), None);
    }

    #[test]
    fn personal_folders_stay_but_their_contents_do_not_have_to() {
        for (root, folder) in [
            (r"C:\", r"C:\Users\me\Documents"),
            (r"C:\", r"C:\Users\me\Desktop"),
            (r"E:\", r"E:\Moved\Documents"),
        ] {
            let file = format!(r"{folder}\a.txt");
            let tree = fake_tree(root, &[(&file, 1)]);
            let map = ProtectionMap::new(&tree, &HashSet::new(), &known());
            let folder = tree.find(Path::new(folder)).unwrap();
            assert_eq!(map.of(folder), Some(Protection::SystemFolder));
            assert_eq!(
                map.blocks_deletion(tree.find(Path::new(&file)).unwrap()),
                None
            );
        }
    }

    #[test]
    fn careless_install_locations_are_ignored() {
        let needed = [PathBuf::from(r"C:\Users\me\AppData\Local")];
        for path in [r"C:\", r"C:\Users", r"c:\users\ME", r"tools\bin", ""] {
            assert!(!is_specific(Path::new(path), &needed), "{path}");
        }
        for path in [r"C:\Tool", r"C:\Users\me\AppData\Local\Tool", r"D:\Tool"] {
            assert!(is_specific(Path::new(path), &needed), "{path}");
        }
    }

    #[test]
    fn folders_that_could_not_be_read_block_everything_above_them() {
        let tree = fake_tree(r"D:\", &[(r"D:\a\secret\x", 1), (r"D:\b\y", 1)]);
        let at = |path: &str| tree.find(Path::new(path)).unwrap();
        let incomplete = HashSet::from([at(r"D:\a\secret")]);
        let map = ProtectionMap::new(&tree, &incomplete, &known());
        assert_eq!(map.blocks_deletion(at(r"D:\a")), Some(Protection::Unknown));
        assert_eq!(map.blocks_deletion(at(r"D:\b")), None);
    }

    #[test]
    fn this_computer_has_its_windows_folder_protected() {
        let known = KnownPaths::detect();
        let system_root = std::env::var_os("SystemRoot").unwrap();
        assert!(known.windows.contains(&PathBuf::from(system_root)));
        assert!(!known.programs.is_empty());
    }
}
