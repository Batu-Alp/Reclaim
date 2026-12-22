//! Finds things that could be deleted, and large things that should stay.
//!
//! Every rule needs a reason beyond size or age. The texts that explain the
//! rules to the user live in the UI.

use std::collections::{HashMap, HashSet};

use serde::{Deserialize, Serialize};

use crate::category::Category;
use crate::protection::{KnownPaths, Protection, ProtectionMap, path_parts};
use crate::tree::{EntryId, EntryKind, FileTree, unix_ms_to_filetime};
use crate::win;

/// Smaller finds are not worth the user's attention. Temporary files are the
/// exception: they are many small items that only matter together.
const MIN_BYTES: u64 = 10 * 1024 * 1024;
/// Only files at least this large are opened to look for names outside the scan.
const MIN_LINK_CHECK_BYTES: u64 = 1024 * 1024;
/// Newer temporary files may still be in use.
const TEMP_MIN_AGE_MS: i64 = 7 * 24 * 60 * 60 * 1000;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Group {
    /// Recreated automatically when needed.
    Safe,
    /// Can be deleted, but only the user knows if it is still needed.
    YourCall,
    /// Explained only. Reclaim never deletes these.
    DontTouch,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Rule {
    TempFiles,
    BrowserCache,
    AppCache,
    ShaderCache,
    CrashDumps,
    DownloadCache,
    NodeModules,
    BuildOutput,
    PythonEnvironment,
    PackageLibrary,
    AiModels,
    DownloadedInstallers,
    RecycleBin,
    Hibernation,
    PageFile,
    PreviousWindows,
    WindowsFolder,
    InstalledPrograms,
    LinuxDisks,
    SearchIndex,
}

/// Windows settings the UI can open for the user.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum WindowsSetting {
    Apps,
    Storage,
    PowerOptions,
    VirtualMemory,
    SearchIndex,
    RecycleBin,
}

impl Rule {
    pub const ALL: [Self; 20] = [
        Self::TempFiles,
        Self::BrowserCache,
        Self::AppCache,
        Self::ShaderCache,
        Self::CrashDumps,
        Self::DownloadCache,
        Self::NodeModules,
        Self::BuildOutput,
        Self::PythonEnvironment,
        Self::PackageLibrary,
        Self::AiModels,
        Self::DownloadedInstallers,
        Self::RecycleBin,
        Self::Hibernation,
        Self::PageFile,
        Self::PreviousWindows,
        Self::WindowsFolder,
        Self::InstalledPrograms,
        Self::LinuxDisks,
        Self::SearchIndex,
    ];

    pub fn group(self) -> Group {
        match self {
            Self::TempFiles
            | Self::BrowserCache
            | Self::AppCache
            | Self::ShaderCache
            | Self::CrashDumps
            | Self::DownloadCache => Group::Safe,
            Self::NodeModules
            | Self::BuildOutput
            | Self::PythonEnvironment
            | Self::PackageLibrary
            | Self::AiModels
            | Self::DownloadedInstallers
            | Self::RecycleBin => Group::YourCall,
            Self::Hibernation
            | Self::PageFile
            | Self::PreviousWindows
            | Self::WindowsFolder
            | Self::InstalledPrograms
            | Self::LinuxDisks
            | Self::SearchIndex => Group::DontTouch,
        }
    }

    /// Where the user can deal with this in Windows itself.
    pub fn setting(self) -> Option<WindowsSetting> {
        match self {
            Self::RecycleBin => Some(WindowsSetting::RecycleBin),
            Self::Hibernation => Some(WindowsSetting::PowerOptions),
            Self::PageFile => Some(WindowsSetting::VirtualMemory),
            Self::PreviousWindows | Self::WindowsFolder => Some(WindowsSetting::Storage),
            Self::InstalledPrograms => Some(WindowsSetting::Apps),
            Self::SearchIndex => Some(WindowsSetting::SearchIndex),
            _ => None,
        }
    }

    /// Whether Reclaim itself may delete the items.
    pub fn is_deletable(self) -> bool {
        self.group() != Group::DontTouch && self != Self::RecycleBin
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Item {
    pub id: EntryId,
    /// For deletable rules, the space that deleting only this item would free.
    /// Otherwise the space it uses.
    pub bytes: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Suggestion {
    pub rule: Rule,
    /// Like [`Item::bytes`], for all items together.
    pub bytes: u64,
    /// Largest first.
    pub items: Vec<Item>,
}

const BROWSER_CACHE_FOLDERS: [&str; 3] = ["cache", "code cache", "gpucache"];

/// Paths below a drive, in lowercase. `*` matches any one folder.
const PATHS: &[(Rule, &str)] = &[
    (
        Rule::BrowserCache,
        r"users\*\appdata\local\mozilla\firefox\profiles\*\cache2",
    ),
    (Rule::AppCache, r"users\*\appdata\local\jetbrains\*\caches"),
    (Rule::AppCache, r"users\*\appdata\local\jetbrains\*\index"),
    (Rule::AppCache, r"users\*\appdata\roaming\code\cacheddata"),
    (Rule::ShaderCache, r"users\*\appdata\local\d3dscache"),
    (Rule::ShaderCache, r"users\*\appdata\local\nvidia\dxcache"),
    (Rule::ShaderCache, r"users\*\appdata\local\nvidia\glcache"),
    (Rule::ShaderCache, r"users\*\appdata\local\amd\dxcache"),
    (Rule::CrashDumps, r"users\*\appdata\local\crashdumps"),
    (Rule::DownloadCache, r"users\*\appdata\local\pip\cache"),
    (Rule::DownloadCache, r"users\*\appdata\local\yarn\cache"),
    (Rule::DownloadCache, r"users\*\appdata\local\nuget\v3-cache"),
    (Rule::PackageLibrary, r"users\*\.m2\repository"),
    (Rule::PackageLibrary, r"users\*\.gradle\caches"),
    (Rule::PackageLibrary, r"users\*\.nuget\packages"),
    (Rule::PackageLibrary, r"users\*\go\pkg\mod"),
    (Rule::AiModels, r"users\*\.ollama\models"),
    (Rule::AiModels, r"users\*\.cache\huggingface\hub"),
    (Rule::AiModels, r"users\*\.lmstudio\models"),
    (Rule::RecycleBin, "$recycle.bin"),
    (Rule::Hibernation, "hiberfil.sys"),
    (Rule::PageFile, "pagefile.sys"),
    (Rule::PageFile, "swapfile.sys"),
    (Rule::PreviousWindows, "windows.old"),
    (Rule::PreviousWindows, "$windows.~bt"),
    (Rule::PreviousWindows, "$windows.~ws"),
    (Rule::WindowsFolder, "windows"),
    (Rule::SearchIndex, r"programdata\microsoft\search"),
];

/// Folders that hold Chromium caches in every profile.
const CHROMIUM_PROFILES: &[(Rule, &str)] = &[
    (
        Rule::BrowserCache,
        r"users\*\appdata\local\google\chrome\user data\*",
    ),
    (
        Rule::BrowserCache,
        r"users\*\appdata\local\microsoft\edge\user data\*",
    ),
    (
        Rule::BrowserCache,
        r"users\*\appdata\local\bravesoftware\brave-browser\user data\*",
    ),
    (Rule::AppCache, r"users\*\appdata\roaming\discord"),
    (Rule::AppCache, r"users\*\appdata\roaming\slack"),
    (Rule::AppCache, r"users\*\appdata\roaming\code"),
    (Rule::AppCache, r"users\*\appdata\roaming\microsoft\teams"),
];

const TEMP_FOLDER: &str = r"users\*\appdata\local\temp";
const DOWNLOADS_FOLDER: &str = r"users\*\downloads";

/// Finds everything worth mentioning. `now_unix_ms` is the current time. Groups
/// come in the order of [`Group`], and inside a group the largest comes first.
pub fn suggestions(
    tree: &FileTree,
    protection: &ProtectionMap,
    known: &KnownPaths,
    now_unix_ms: i64,
) -> Vec<Suggestion> {
    let mut link_counts = HashMap::new();
    let mut names_of = move |tree: &FileTree, id: EntryId| {
        *link_counts
            .entry(id)
            .or_insert_with(|| win::link_count(&tree.path(id)))
    };
    find_suggestions(tree, protection, known, now_unix_ms, &mut names_of)
}

/// Returns the real number of names of a file, or `None` if it is not known.
pub(crate) type LinkCounter<'a> = &'a mut dyn FnMut(&FileTree, EntryId) -> Option<u32>;

fn find_suggestions(
    tree: &FileTree,
    protection: &ProtectionMap,
    known: &KnownPaths,
    now_unix_ms: i64,
    link_count: LinkCounter,
) -> Vec<Suggestion> {
    let mut finder = Finder {
        tree,
        protection,
        found: HashMap::new(),
        taken: HashSet::new(),
    };
    finder.known_locations();
    finder.temporary_files(unix_ms_to_filetime(now_unix_ms - TEMP_MIN_AGE_MS));
    finder.downloads(known);
    finder.by_structure();

    let mut suggestions: Vec<Suggestion> = finder
        .found
        .into_iter()
        .filter_map(|(rule, ids)| to_suggestion(tree, rule, &ids, link_count))
        .collect();
    suggestions.sort_by_key(|s| (s.rule.group() as u8, std::cmp::Reverse(s.bytes)));
    suggestions
}

fn to_suggestion(
    tree: &FileTree,
    rule: Rule,
    ids: &[EntryId],
    link_count: LinkCounter,
) -> Option<Suggestion> {
    let mut bytes_of = |ids: &[EntryId]| {
        if rule.is_deletable() {
            freed_bytes(tree, ids, link_count)
        } else {
            ids.iter().map(|id| tree.get(*id).size_on_disk).sum()
        }
    };
    let mut items: Vec<Item> = ids
        .iter()
        .map(|id| Item {
            id: *id,
            bytes: bytes_of(&[*id]),
        })
        .filter(|item| rule == Rule::TempFiles || item.bytes >= MIN_BYTES)
        .collect();
    items.sort_by_key(|item| (std::cmp::Reverse(item.bytes), item.id));
    let kept: Vec<EntryId> = items.iter().map(|item| item.id).collect();
    let bytes = bytes_of(&kept);
    (bytes >= MIN_BYTES).then_some(Suggestion { rule, bytes, items })
}

struct Finder<'a> {
    tree: &'a FileTree,
    protection: &'a ProtectionMap,
    found: HashMap<Rule, Vec<EntryId>>,
    taken: HashSet<EntryId>,
}

impl Finder<'_> {
    /// Every suggestion passes through here, so nothing protected gets past.
    fn add(&mut self, rule: Rule, id: EntryId) {
        let blocked = rule.is_deletable() && self.protection.blocks_deletion(id).is_some();
        let is_link = self.tree.get(id).kind == EntryKind::Link;
        if !blocked && !is_link && !self.is_taken(id) {
            self.taken.insert(id);
            self.found.entry(rule).or_default().push(id);
        }
    }

    /// True if this or a folder above it is already part of a suggestion.
    fn is_taken(&self, id: EntryId) -> bool {
        let mut current = Some(id);
        while let Some(id) = current {
            if self.taken.contains(&id) {
                return true;
            }
            current = self.tree.get(id).parent;
        }
        false
    }

    fn known_locations(&mut self) {
        for (rule, pattern) in PATHS {
            for id in find_pattern(self.tree, pattern) {
                self.add(*rule, id);
            }
        }
        for (rule, pattern) in CHROMIUM_PROFILES {
            for profile in find_pattern(self.tree, pattern) {
                for name in BROWSER_CACHE_FOLDERS {
                    if let Some(id) = self.tree.child(profile, name) {
                        self.add(*rule, id);
                    }
                }
            }
        }
    }

    /// Suggests each item on its own, because some are usually still in use.
    fn temporary_files(&mut self, changed_before: i64) {
        for folder in find_pattern(self.tree, TEMP_FOLDER) {
            let items: Vec<EntryId> = self.tree.children(folder).map(|(id, _)| id).collect();
            for id in items {
                if self.tree.last_change_inside(id) < changed_before {
                    self.add(Rule::TempFiles, id);
                }
            }
        }
    }

    fn downloads(&mut self, known: &KnownPaths) {
        let mut folders = find_pattern(self.tree, DOWNLOADS_FOLDER);
        folders.extend(known.downloads.iter().filter_map(|p| self.tree.find(p)));
        folders.sort_unstable();
        folders.dedup();
        for folder in folders {
            let files: Vec<EntryId> = self
                .tree
                .children(folder)
                .filter(|(_, e)| {
                    e.kind == EntryKind::File
                        && matches!(
                            Category::of(&e.name),
                            Category::Program | Category::DiskImage | Category::Archive
                        )
                })
                .map(|(id, _)| id)
                .collect();
            for id in files {
                self.add(Rule::DownloadedInstallers, id);
            }
        }
    }

    /// Some people create the environment right in their project folder. Then
    /// the folder also holds their own files and must not be suggested.
    fn is_only_python_environment(&self, id: EntryId) -> bool {
        const PARTS: [&str; 13] = [
            "pyvenv.cfg",
            "Scripts",
            "Lib",
            "Include",
            "bin",
            "lib64",
            "share",
            "etc",
            "man",
            ".gitignore",
            ".lock",
            ".project",
            "CACHEDIR.TAG",
        ];
        self.tree.children(id).all(|(_, entry)| {
            PARTS
                .iter()
                .any(|part| entry.name.eq_ignore_ascii_case(part))
        })
    }

    /// Finds folders by what is in and next to them, wherever they are.
    fn by_structure(&mut self) {
        // Parents come first, so nested matches are already taken.
        for (id, entry) in self.tree.iter() {
            let Some(parent) = entry.parent else {
                continue;
            };
            for (reason, rule) in [
                (Protection::Programs, Rule::InstalledPrograms),
                (Protection::Wsl, Rule::LinuxDisks),
            ] {
                if self.protection.of(id) == Some(reason)
                    && self.protection.of(parent) != Some(reason)
                {
                    self.add(rule, id);
                }
            }
            if entry.kind != EntryKind::Directory {
                continue;
            }
            let named = |name: &str| entry.name.eq_ignore_ascii_case(name);
            let has = |name: &str| self.tree.child(id, name).is_some();
            let beside = |name: &str| self.tree.child(parent, name).is_some();
            if named("node_modules") && beside("package.json") {
                self.add(Rule::NodeModules, id);
            } else if (named("target")
                && ((has("CACHEDIR.TAG") && beside("Cargo.toml")) || beside("pom.xml")))
                || (named("build") && (beside("build.gradle") || beside("build.gradle.kts")))
            {
                self.add(Rule::BuildOutput, id);
            } else if has("pyvenv.cfg") && self.is_only_python_environment(id) {
                self.add(Rule::PythonEnvironment, id);
            } else if named("_cacache") && has("content-v2") && has("index-v5") {
                self.add(Rule::DownloadCache, id);
            } else if named("registry") && has("index") && has("CACHEDIR.TAG") {
                // Cargo's download cache. The index stays, it is small.
                for name in ["cache", "src"] {
                    if let Some(folder) = self.tree.child(id, name) {
                        self.add(Rule::DownloadCache, folder);
                    }
                }
            }
        }
    }
}

/// Entries matching a pattern from [`PATHS`]. Works wherever the scan started,
/// except inside the location itself.
fn find_pattern(tree: &FileTree, pattern: &str) -> Vec<EntryId> {
    let mut parts = pattern.split('\\');
    for name in path_parts(&tree.root_path) {
        match parts.next() {
            Some(part) if part == "*" || part == name => {}
            _ => return Vec::new(),
        }
    }
    let mut matches = vec![FileTree::ROOT];
    let mut below_root = false;
    for part in parts {
        below_root = true;
        matches = matches
            .into_iter()
            .flat_map(|id| tree.children(id))
            .filter(|(_, e)| part == "*" || e.name.eq_ignore_ascii_case(part))
            .map(|(id, _)| id)
            .collect();
    }
    if below_root { matches } else { Vec::new() }
}

/// Space that deleting all of `ids` would free. Data that also has a name
/// somewhere else stays on the disk, so it does not count.
pub(crate) fn freed_bytes(tree: &FileTree, ids: &[EntryId], link_count: LinkCounter) -> u64 {
    let mut freed = 0;
    // For files with several names: one of them, and how many are deleted.
    let mut shared: HashMap<u128, (EntryId, u32)> = HashMap::new();
    let mut stack = ids.to_vec();
    while let Some(id) = stack.pop() {
        let entry = tree.get(id);
        if !entry.is_file() {
            stack.extend(tree.children(id).map(|(id, _)| id));
            continue;
        }
        match entry.file_id {
            Some(file_id)
                if tree.hardlinks.contains_key(&file_id)
                    || entry.size_on_disk >= MIN_LINK_CHECK_BYTES =>
            {
                shared.entry(file_id).or_insert((id, 0)).1 += 1;
            }
            _ => freed += entry.size_on_disk,
        }
    }
    for (file_id, (id, deleted)) in shared {
        let in_scan = tree.hardlinks.get(&file_id).copied().unwrap_or(1);
        let names = link_count(tree, id).unwrap_or(in_scan).max(in_scan);
        if deleted >= names {
            freed += tree.get(id).size_on_disk;
        }
    }
    freed
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use super::*;
    use crate::tree::fake::fake_tree;

    const MB: u64 = 1024 * 1024;
    const NOW: i64 = 1_800_000_000_000;

    fn run(tree: &FileTree) -> Vec<Suggestion> {
        let known = KnownPaths::default();
        let protection = ProtectionMap::new(tree, &HashSet::new(), &known);
        find_suggestions(tree, &protection, &known, NOW, &mut |_, _| None)
    }

    fn found(root: &str, files: &[(&str, u64)]) -> Vec<(Rule, Vec<String>)> {
        let tree = fake_tree(root, files);
        run(&tree)
            .into_iter()
            .map(|s| {
                let mut paths: Vec<String> = s
                    .items
                    .iter()
                    .map(|item| tree.path(item.id).display().to_string())
                    .collect();
                paths.sort();
                (s.rule, paths)
            })
            .collect()
    }

    #[test]
    fn every_rule_finds_its_target() {
        use Rule::*;
        // The file to create, the rule, and the folder or file it suggests.
        // Marker files are listed after a `|`.
        for (files, rule, target) in [
            (
                r"C:\Users\me\AppData\Local\Temp\old\a.bin",
                TempFiles,
                r"C:\Users\me\AppData\Local\Temp\old",
            ),
            (
                r"C:\Users\me\AppData\Local\Google\Chrome\User Data\Default\Cache\a",
                BrowserCache,
                r"C:\Users\me\AppData\Local\Google\Chrome\User Data\Default\Cache",
            ),
            (
                r"C:\Users\me\AppData\Local\Microsoft\Edge\User Data\Profile 1\Code Cache\a",
                BrowserCache,
                r"C:\Users\me\AppData\Local\Microsoft\Edge\User Data\Profile 1\Code Cache",
            ),
            (
                r"C:\Users\me\AppData\Local\Mozilla\Firefox\Profiles\x\cache2\a",
                BrowserCache,
                r"C:\Users\me\AppData\Local\Mozilla\Firefox\Profiles\x\cache2",
            ),
            (
                r"C:\Users\me\AppData\Roaming\discord\Cache\a",
                AppCache,
                r"C:\Users\me\AppData\Roaming\discord\Cache",
            ),
            (
                r"C:\Users\me\AppData\Local\JetBrains\Idea1\caches\a",
                AppCache,
                r"C:\Users\me\AppData\Local\JetBrains\Idea1\caches",
            ),
            (
                r"C:\Users\me\AppData\Local\D3DSCache\a",
                ShaderCache,
                r"C:\Users\me\AppData\Local\D3DSCache",
            ),
            (
                r"C:\Users\me\AppData\Local\CrashDumps\a.dmp",
                CrashDumps,
                r"C:\Users\me\AppData\Local\CrashDumps",
            ),
            (
                r"C:\Users\me\AppData\Local\pip\cache\a",
                DownloadCache,
                r"C:\Users\me\AppData\Local\pip\cache",
            ),
            (
                r"D:\npm\_cacache\content-v2\a|D:\npm\_cacache\index-v5\b",
                DownloadCache,
                r"D:\npm\_cacache",
            ),
            (
                r"D:\cargo\registry\src\a|D:\cargo\registry\index\b|D:\cargo\registry\CACHEDIR.TAG",
                DownloadCache,
                r"D:\cargo\registry\src",
            ),
            (
                r"D:\web\node_modules\a\b.js|D:\web\package.json",
                NodeModules,
                r"D:\web\node_modules",
            ),
            (
                r"D:\app\target\debug\a|D:\app\target\CACHEDIR.TAG|D:\app\Cargo.toml",
                BuildOutput,
                r"D:\app\target",
            ),
            (
                r"D:\app\target\a.war|D:\app\pom.xml",
                BuildOutput,
                r"D:\app\target",
            ),
            (
                r"D:\app\build\a.jar|D:\app\build.gradle.kts",
                BuildOutput,
                r"D:\app\build",
            ),
            (
                r"D:\app\env\Lib\a.py|D:\app\env\pyvenv.cfg",
                PythonEnvironment,
                r"D:\app\env",
            ),
            (
                r"C:\Users\me\.m2\repository\a.jar",
                PackageLibrary,
                r"C:\Users\me\.m2\repository",
            ),
            (
                r"C:\Users\me\.ollama\models\a",
                AiModels,
                r"C:\Users\me\.ollama\models",
            ),
            (
                r"E:\Users\me\Downloads\setup.exe",
                DownloadedInstallers,
                r"E:\Users\me\Downloads\setup.exe",
            ),
            (r"C:\$Recycle.Bin\S-1\a", RecycleBin, r"C:\$Recycle.Bin"),
            (r"C:\hiberfil.sys", Hibernation, r"C:\hiberfil.sys"),
            (r"E:\pagefile.sys", PageFile, r"E:\pagefile.sys"),
            (r"C:\Windows.old\a", PreviousWindows, r"C:\Windows.old"),
            (r"C:\Windows\a", WindowsFolder, r"C:\Windows"),
            (
                r"E:\Program Files\App\a.exe",
                InstalledPrograms,
                r"E:\Program Files",
            ),
            (r"F:\vm\ext4.vhdx", LinuxDisks, r"F:\vm\ext4.vhdx"),
            (
                r"C:\ProgramData\Microsoft\Search\a.edb",
                SearchIndex,
                r"C:\ProgramData\Microsoft\Search",
            ),
        ] {
            let mut list: Vec<(&str, u64)> = files.split('|').map(|file| (file, 0)).collect();
            list[0].1 = 20 * MB;
            assert_eq!(
                found(&files[..3], &list),
                [(rule, vec![target.to_owned()])],
                "{files}"
            );
        }
    }

    #[test]
    fn similar_looking_folders_are_left_alone() {
        for files in [
            // Names alone are not enough without the files that prove the origin.
            r"D:\web\node_modules\a.js",
            r"D:\photos\target\a.jpg",
            r"D:\app\target\a|D:\app\Cargo.toml",
            r"D:\house\build\plan.pdf",
            r"D:\old\Temp\a.bin",
            // An environment in a project folder, next to the user's own code.
            r"D:\app\Lib\a.py|D:\app\pyvenv.cfg|D:\app\main.py",
            r"D:\x\_cacache\a",
            // Large or old, but there is no reason to suggest them.
            r"D:\movies\film.mkv",
            r"C:\Users\me\Downloads\film.mkv",
            r"C:\Users\me\Documents\backup.zip",
            r"C:\Users\me\AppData\Local\Google\Chrome\User Data\Default\History",
            r"C:\Users\me\AppData\Roaming\discord\settings.bin",
        ] {
            let list: Vec<_> = files.split('|').map(|file| (file, 20 * MB)).collect();
            assert_eq!(found(&files[..3], &list), [], "{files}");
        }
    }

    #[test]
    fn protected_items_are_never_suggested_for_deletion() {
        for files in [
            r"C:\Users\me\AppData\Roaming\tool\node_modules\a.js|C:\Users\me\AppData\Roaming\tool\package.json",
            r"C:\Users\me\.vscode\extensions\x\node_modules\a.js|C:\Users\me\.vscode\extensions\x\package.json",
            r"C:\Users\me\AppData\Local\Temp\x\node_modules\a.js",
            r"C:\Users\me\OneDrive\web\node_modules\a.js|C:\Users\me\OneDrive\web\package.json",
            r"C:\Program Files\nodejs\node_modules\a.js|C:\Program Files\nodejs\package.json",
            r"C:\Windows\app\target\a|C:\Windows\app\pom.xml",
        ] {
            let list: Vec<_> = files.split('|').map(|file| (file, 20 * MB)).collect();
            let tree = fake_tree(r"C:\", &list);
            let deletable = run(&tree).into_iter().filter(|s| s.rule.is_deletable());
            assert_eq!(deletable.count(), 0, "{files}");
        }
    }

    #[test]
    fn recent_temporary_files_are_not_suggested() {
        let folder = r"C:\Users\me\AppData\Local\Temp";
        let (old, new) = (format!(r"{folder}\old\a"), format!(r"{folder}\new\deep\b"));
        let extracted = format!(r"{folder}\extracted\c");
        let mut tree = fake_tree(
            r"C:\",
            &[(&old, 20 * MB), (&new, 20 * MB), (&extracted, 20 * MB)],
        );
        let day = 24 * 60 * 60 * 1000;
        for (path, age) in [(&old, 8), (&new, 6)] {
            let id = tree.find(Path::new(path)).unwrap() as usize;
            tree.entries[id].modified = unix_ms_to_filetime(NOW - age * day);
        }
        // Just extracted, with the old date of the original file.
        let id = tree.find(Path::new(&extracted)).unwrap() as usize;
        tree.entries[id].created = unix_ms_to_filetime(NOW - day);
        let suggestions = run(&tree);
        assert_eq!(suggestions.len(), 1);
        let ids: Vec<_> = suggestions[0].items.iter().map(|i| i.id).collect();
        assert_eq!(
            ids,
            [tree.find(Path::new(&format!(r"{folder}\old"))).unwrap()]
        );
    }

    #[test]
    fn small_temporary_files_count_together() {
        let paths: Vec<String> = (0..20)
            .map(|i| format!(r"C:\Users\me\AppData\Local\Temp\{i}.tmp"))
            .collect();
        let files = |count: usize| -> Vec<(&str, u64)> {
            paths[..count].iter().map(|p| (p.as_str(), MB)).collect()
        };
        assert_eq!(found(r"C:\", &files(20))[0].1.len(), 20);
        assert!(found(r"C:\", &files(5)).is_empty());
    }

    #[test]
    fn nested_matches_are_counted_once() {
        let result = found(
            r"D:\",
            &[
                (r"D:\web\package.json", 0),
                (r"D:\web\node_modules\a\package.json", 0),
                (r"D:\web\node_modules\a\node_modules\b.js", 20 * MB),
            ],
        );
        let expected = vec![r"D:\web\node_modules".to_owned()];
        assert_eq!(result, [(Rule::NodeModules, expected)]);
    }

    #[test]
    fn small_finds_are_left_out_and_the_rest_is_ordered() {
        let tree = fake_tree(
            r"C:\",
            &[
                (r"C:\hiberfil.sys", 900 * MB),
                (r"C:\Users\me\AppData\Local\CrashDumps\a", MB),
                (r"C:\Users\me\AppData\Local\D3DSCache\a", 20 * MB),
                (r"C:\Users\me\AppData\Local\pip\cache\a", 30 * MB),
                (r"C:\Users\me\Downloads\a.iso", 500 * MB),
            ],
        );
        let rules: Vec<_> = run(&tree).iter().map(|s| (s.rule, s.bytes / MB)).collect();
        assert_eq!(
            rules,
            [
                (Rule::DownloadCache, 30),
                (Rule::ShaderCache, 20),
                (Rule::DownloadedInstallers, 500),
                (Rule::Hibernation, 900),
            ]
        );
    }

    #[test]
    fn a_scan_can_start_anywhere_above_the_target() {
        let file = r"C:\Users\me\AppData\Local\pip\cache\a";
        for root in [r"C:\", r"C:\Users\me", r"\\?\C:\Users\me\AppData\Local\pip"] {
            assert_eq!(found(root, &[(file, 20 * MB)]).len(), 1, "{root}");
        }
        assert!(found(r"C:\Users\me\AppData\Local\pip\cache", &[(file, 20 * MB)]).is_empty());
    }

    #[test]
    fn data_with_another_name_elsewhere_is_not_freed() {
        let (a, b) = (r"D:\web\node_modules\a", r"D:\web\node_modules\b");
        let mut tree = fake_tree(
            r"D:\",
            &[
                (a, 50 * MB),
                (b, 50 * MB),
                (r"D:\web\package.json", 0),
                (r"D:\other", 7 * MB),
            ],
        );
        let modules = tree.find(Path::new(r"D:\web\node_modules")).unwrap();
        for path in [a, b] {
            let id = tree.find(Path::new(path)).unwrap() as usize;
            tree.entries[id].file_id = Some(1);
        }
        let freed =
            |tree: &FileTree, names: Option<u32>| freed_bytes(tree, &[modules], &mut |_, _| names);
        tree.hardlinks.insert(1, 2);
        assert_eq!(freed(&tree, Some(2)), 50 * MB, "both names are deleted");
        assert_eq!(freed(&tree, Some(3)), 0, "a third name is outside the scan");
        assert_eq!(freed(&tree, None), 50 * MB, "unknown, so trust the scan");
        tree.hardlinks.insert(1, 3);
        assert_eq!(
            freed(&tree, None),
            0,
            "a third name is elsewhere in the scan"
        );
    }
}
