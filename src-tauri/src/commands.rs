//! Commands the UI can call. Async commands run outside the UI thread.

use std::os::windows::process::CommandExt;
use std::path::PathBuf;
use std::process::Command;
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

use reclaim_core::{
    Bin, Drive, Entry, EntryId, EntryKind, FileTree, Group, Item, KnownPaths, LeftReason, MapNode,
    Mover, Progress, Protection, Query, Rule, ScanError, ScanOptions, SkipReason, Suggestion, View,
    WindowsSetting, display_path, drive_of_root, drives, scan, space_to_free, without_nested,
};
use serde::Serialize;
use tauri::ipc::Channel;
use tauri::window::{ProgressBarState, ProgressBarStatus};
use tauri::{AppHandle, Manager, State, Window};
use tauri_plugin_dialog::DialogExt;

use crate::history::{self, History, Log};
use crate::settings::{self, Settings};
use crate::state::{AppState, PlannedItem, Scan};

const MAX_PAGE: usize = 500;
const MAX_SUGGESTED_ITEMS: usize = 100;
const MAX_HISTORY: usize = 500;
const MAX_MAP_NODES: usize = 2_000;

#[derive(Serialize)]
#[serde(rename_all = "camelCase", tag = "kind", content = "message")]
pub enum CommandError {
    Cancelled,
    /// A scan or a deletion is still running.
    Busy,
    /// The request refers to a scan that has been replaced.
    Outdated,
    Failed(String),
}

type CommandResult<T> = Result<T, CommandError>;

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Summary {
    scan_id: u32,
    path: String,
    size_on_disk: u64,
    file_count: u32,
    skipped_count: usize,
    /// Folders left out because the user excluded them.
    excluded_count: usize,
    /// Set if a whole drive was scanned.
    drive: Option<Drive>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Row {
    id: EntryId,
    name: String,
    /// Folder that contains the entry.
    location: String,
    kind: EntryKind,
    size_on_disk: u64,
    modified: i64,
    counted_elsewhere: bool,
    incomplete: bool,
    file_count: u32,
    /// Why it cannot be selected.
    blocked: Option<Protection>,
    /// In the Recycle Bin since the scan.
    moved: bool,
}

/// What the user sees before anything is moved.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Review {
    plan_id: u32,
    items: Vec<ReviewItem>,
    /// Size on disk of everything that can be moved.
    bytes: u64,
    to_free: u64,
    bin: BinState,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ReviewItem {
    id: EntryId,
    path: String,
    bytes: u64,
    is_folder: bool,
    /// The suggestion it belongs to. Nothing is known about other items.
    rule: Option<Rule>,
    blocked: Option<Protection>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub enum BinState {
    Ready,
    Missing,
    TooSmall,
}

#[derive(Clone, Copy, Serialize)]
pub struct DeletionProgress {
    done: usize,
    total: usize,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DeletionResult {
    moved_count: usize,
    /// Moved to the Recycle Bin, by size on disk.
    moved_bytes: u64,
    /// Not free yet. This is what emptying the bin will free.
    to_free: u64,
    left: Vec<LeftItem>,
}

#[derive(Serialize)]
pub struct LeftItem {
    path: String,
    reason: LeftReason,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Page {
    total: usize,
    rows: Vec<Row>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Crumb {
    id: EntryId,
    name: String,
    size_on_disk: u64,
}

#[derive(Serialize)]
pub struct Skipped {
    path: String,
    reason: SkipReason,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SuggestedItem {
    id: EntryId,
    path: String,
    bytes: u64,
    modified: i64,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SuggestionCard {
    rule: Rule,
    group: Group,
    bytes: u64,
    deletable: bool,
    setting: Option<WindowsSetting>,
    item_count: usize,
    items: Vec<SuggestedItem>,
}

#[derive(Serialize)]
pub struct SkippedPage {
    total: usize,
    rows: Vec<Skipped>,
}

#[tauri::command(async)]
pub fn load_settings(app: AppHandle) -> Settings {
    settings::folder(&app)
        .map(|folder| Settings::load(&folder))
        .unwrap_or_default()
}

#[tauri::command(async)]
pub fn save_settings(app: AppHandle, settings: Settings) -> CommandResult<()> {
    settings.apply(&app);
    let folder = settings::folder(&app).map_err(|error| CommandError::Failed(error.to_string()))?;
    settings
        .save(&folder)
        .map_err(|error| CommandError::Failed(error.to_string()))
}

#[tauri::command(async)]
pub fn list_drives() -> Vec<Drive> {
    drives()
}

#[tauri::command(async)]
pub fn pick_folder(app: AppHandle) -> Option<String> {
    let mut dialog = app.dialog().file();
    if let Some(window) = app.get_webview_window("main") {
        dialog = dialog.set_parent(&window);
    }
    let folder = dialog.blocking_pick_folder()?.into_path().ok()?;
    Some(folder.display().to_string())
}

/// Shows on the taskbar that a scan is running, until it is dropped.
struct TaskbarActivity<'a>(&'a Window);

impl<'a> TaskbarActivity<'a> {
    fn start(window: &'a Window) -> Self {
        // Nobody knows how much there is to scan until it is done.
        set_taskbar(window, ProgressBarStatus::Indeterminate);
        Self(window)
    }
}

impl Drop for TaskbarActivity<'_> {
    fn drop(&mut self) {
        set_taskbar(self.0, ProgressBarStatus::None);
    }
}

fn set_taskbar(window: &Window, status: ProgressBarStatus) {
    // Only decoration, so a failure does not matter.
    let _ = window.set_progress_bar(ProgressBarState {
        status: Some(status),
        progress: None,
    });
}

#[tauri::command(async)]
pub fn start_scan(
    window: Window,
    state: State<'_, AppState>,
    path: PathBuf,
    excluded: Vec<PathBuf>,
    on_progress: Channel<Progress>,
) -> CommandResult<Summary> {
    let running = state.begin_scan().ok_or(CommandError::Busy)?;
    let _activity = TaskbarActivity::start(&window);
    let result = scan(
        &path,
        &ScanOptions { excluded },
        &running.cancel,
        |progress| {
            // Fails only if the window is gone, and then nobody needs the update.
            let _ = on_progress.send(progress);
        },
    )
    .map_err(|error| match error {
        ScanError::Cancelled => CommandError::Cancelled,
        ScanError::Root(error) => CommandError::Failed(error.to_string()),
    })?;

    let scan = state.finish_scan(result);
    let tree = &scan.result.tree;
    let root_path = tree.path(FileTree::ROOT);
    Ok(Summary {
        scan_id: scan.id,
        path: display_path(&root_path),
        size_on_disk: tree.root().size_on_disk,
        file_count: tree.root().file_count,
        skipped_count: scan.result.skipped.len(),
        excluded_count: tree
            .iter()
            .filter(|(_, entry)| entry.kind == EntryKind::Excluded)
            .count(),
        drive: drive_of_root(&root_path),
    })
}

#[tauri::command]
pub fn cancel_scan(state: State<'_, AppState>) {
    state.cancel();
}

#[tauri::command(async)]
pub fn query_entries(
    state: State<'_, AppState>,
    scan_id: u32,
    query: Query,
    offset: usize,
    limit: usize,
) -> CommandResult<Page> {
    let scan = find_scan(&state, scan_id)?;
    if let View::Children { parent } = query.view {
        check_entry(&scan, parent)?;
    }
    let ids = scan.query(query);
    Ok(Page {
        total: ids.len(),
        rows: page(&ids, offset, limit)
            .iter()
            .map(|id| to_row(&scan, *id))
            .collect(),
    })
}

/// What a map of this folder shows.
#[tauri::command(async)]
pub fn treemap(
    state: State<'_, AppState>,
    scan_id: u32,
    id: EntryId,
) -> CommandResult<Vec<MapNode>> {
    let scan = find_scan(&state, scan_id)?;
    check_entry(&scan, id)?;
    let was_moved = |id| scan.was_moved(id);
    Ok(scan.result.tree.treemap(id, MAX_MAP_NODES, was_moved))
}

/// The folder itself and everything above it, starting at the scan root.
#[tauri::command(async)]
pub fn folder_trail(
    state: State<'_, AppState>,
    scan_id: u32,
    id: EntryId,
) -> CommandResult<Vec<Crumb>> {
    let scan = find_scan(&state, scan_id)?;
    check_entry(&scan, id)?;
    let tree = &scan.result.tree;
    let mut trail = Vec::new();
    let mut current = Some(id);
    while let Some(id) = current {
        let entry = tree.get(id);
        trail.push(Crumb {
            id,
            name: display_path(entry.name.as_ref().as_ref()),
            size_on_disk: entry.size_on_disk,
        });
        current = entry.parent;
    }
    trail.reverse();
    Ok(trail)
}

#[tauri::command(async)]
pub fn skipped_locations(
    state: State<'_, AppState>,
    scan_id: u32,
    offset: usize,
    limit: usize,
) -> CommandResult<SkippedPage> {
    let scan = find_scan(&state, scan_id)?;
    let skipped = &scan.result.skipped;
    Ok(SkippedPage {
        total: skipped.len(),
        rows: page(skipped, offset, limit)
            .iter()
            .map(|(id, reason)| Skipped {
                path: display_path(&scan.result.tree.path(*id)),
                reason: *reason,
            })
            .collect(),
    })
}

/// The largest items of every suggestion.
#[tauri::command(async)]
pub fn load_suggestions(
    state: State<'_, AppState>,
    scan_id: u32,
) -> CommandResult<Vec<SuggestionCard>> {
    let scan = find_scan(&state, scan_id)?;
    let tree = &scan.result.tree;
    let to_item = |item: &Item| SuggestedItem {
        id: item.id,
        path: display_path(&tree.path(item.id)),
        bytes: item.bytes,
        modified: tree.get(item.id).modified_unix_ms(),
    };
    let to_card = |suggestion: &Suggestion| {
        let (moved, items): (Vec<Item>, Vec<Item>) =
            suggestion.items.iter().partition(|i| scan.was_moved(i.id));
        let moved: u64 = moved.iter().map(|item| item.bytes).sum();
        (!items.is_empty()).then(|| SuggestionCard {
            rule: suggestion.rule,
            group: suggestion.rule.group(),
            bytes: suggestion.bytes.saturating_sub(moved),
            deletable: suggestion.rule.is_deletable(),
            setting: suggestion.rule.setting(),
            item_count: items.len(),
            items: page(&items, 0, MAX_SUGGESTED_ITEMS)
                .iter()
                .map(to_item)
                .collect(),
        })
    };
    Ok(scan.suggestions().iter().filter_map(to_card).collect())
}

/// Collects what the user selected for one last look. Moves nothing.
#[tauri::command(async)]
pub fn prepare_deletion(
    state: State<'_, AppState>,
    scan_id: u32,
    ids: Vec<EntryId>,
) -> CommandResult<Review> {
    let scan = find_scan(&state, scan_id)?;
    for id in &ids {
        check_entry(&scan, *id)?;
    }
    let tree = &scan.result.tree;
    let mut ids = without_nested(tree, &ids);
    ids.retain(|id| !scan.was_moved(*id));
    ids.sort_by_key(|id| std::cmp::Reverse(tree.get(*id).size_on_disk));
    let items = ids.iter().map(|id| {
        let is_in = |s: &&Suggestion| s.rule.is_deletable() && s.items.iter().any(|i| i.id == *id);
        ReviewItem {
            id: *id,
            path: display_path(&tree.path(*id)),
            bytes: tree.get(*id).size_on_disk,
            is_folder: !tree.get(*id).is_file(),
            rule: scan.suggestions().iter().find(is_in).map(|s| s.rule),
            blocked: scan.blocked(*id),
        }
    });
    let items: Vec<ReviewItem> = items.collect();

    ids.retain(|id| scan.blocked(*id).is_none());
    let (each, to_free) = space_to_free(tree, &ids);
    let needed = |id: &EntryId| {
        let entry = tree.get(*id);
        entry.logical_size.max(entry.size_on_disk)
    };
    let bin = match Bin::of(&tree.path(FileTree::ROOT)) {
        None => BinState::Missing,
        Some(bin) if bin.has_room_for(ids.iter().map(needed).sum()) => BinState::Ready,
        Some(_) => BinState::TooSmall,
    };
    let bytes = ids.iter().map(|id| tree.get(*id).size_on_disk).sum();
    let planned = ids.iter().zip(each);
    let planned = planned.map(|(id, to_free)| PlannedItem { id: *id, to_free });
    let planned = planned.collect();
    Ok(Review {
        plan_id: state.set_plan(scan, planned),
        items,
        bytes,
        to_free,
        bin,
    })
}

/// Moves exactly what the user has just reviewed and confirmed.
#[tauri::command(async)]
pub fn start_deletion(
    app: AppHandle,
    state: State<'_, AppState>,
    plan_id: u32,
    on_progress: Channel<DeletionProgress>,
) -> CommandResult<DeletionResult> {
    let running = state.begin().ok_or(CommandError::Busy)?;
    let plan = state.take_plan(plan_id).ok_or(CommandError::Outdated)?;
    let failed = |error: std::io::Error| CommandError::Failed(error.to_string());
    let folder = settings::folder(&app).map_err(|error| CommandError::Failed(error.to_string()))?;
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |time| time.as_millis() as i64);
    let mut log = Log::open(&folder, now).map_err(failed)?;

    let tree = &plan.scan.result.tree;
    let mut mover = Mover::new(tree, plan.scan.incomplete(), &KnownPaths::detect());
    let mut result = DeletionResult {
        moved_count: 0,
        moved_bytes: 0,
        to_free: 0,
        left: Vec::new(),
    };
    let total = plan.items.len();
    for (done, item) in plan.items.iter().enumerate() {
        // Fails only if the window is gone.
        let _ = on_progress.send(DeletionProgress { done, total });
        let path = display_path(&tree.path(item.id));
        let bytes = tree.get(item.id).size_on_disk;
        let moved = if running.cancel.is_cancelled() {
            Err(LeftReason::Cancelled)
        } else {
            // Nothing is moved that could not be written down first.
            let record = history::Item {
                path: path.clone().into(),
                bytes,
                to_free: item.to_free,
            };
            match log.start(record) {
                Err(_) => Err(LeftReason::NoHistory),
                Ok(id) => {
                    let moved = mover.move_to_bin(item.id, &running.cancel);
                    // The start is on record, so the item can still be found.
                    let _ = log.finish(id, &moved);
                    moved
                }
            }
        };
        match moved {
            Ok(_) => {
                plan.scan.mark_moved(item.id);
                result.moved_count += 1;
                result.moved_bytes += bytes;
                result.to_free += item.to_free;
            }
            Err(reason) => result.left.push(LeftItem { path, reason }),
        }
    }
    Ok(result)
}

#[tauri::command(async)]
pub fn load_history(app: AppHandle) -> CommandResult<History> {
    settings::folder(&app)
        .map_err(|error| error.to_string())
        .and_then(|folder| history::load(&folder, MAX_HISTORY).map_err(|error| error.to_string()))
        .map_err(CommandError::Failed)
}

/// Opens a settings page. Takes a fixed choice, so the UI cannot run anything
/// else through this.
#[tauri::command(async)]
pub fn open_windows_setting(setting: WindowsSetting) -> CommandResult<()> {
    let (program, argument) = match setting {
        WindowsSetting::Apps => ("explorer.exe", "ms-settings:appsfeatures"),
        WindowsSetting::Storage => ("explorer.exe", "ms-settings:storagesense"),
        WindowsSetting::PowerOptions => ("control.exe", "powercfg.cpl"),
        // Opens the "Advanced" tab. The page behind it cannot be started directly
        // without admin rights.
        WindowsSetting::VirtualMemory => ("control.exe", "sysdm.cpl,,3"),
        WindowsSetting::SearchIndex => ("control.exe", "srchadmin.dll"),
        WindowsSetting::RecycleBin => ("explorer.exe", "shell:RecycleBinFolder"),
    };
    Command::new(program)
        .arg(argument)
        .spawn()
        .map(drop)
        .map_err(|error| CommandError::Failed(error.to_string()))
}

/// Opens the containing folder with the entry selected. Takes an id, not a
/// path, so the UI can only point at something that was scanned.
#[tauri::command(async)]
pub fn reveal_in_explorer(
    state: State<'_, AppState>,
    scan_id: u32,
    id: EntryId,
) -> CommandResult<()> {
    let scan = find_scan(&state, scan_id)?;
    check_entry(&scan, id)?;
    let path = display_path(&scan.result.tree.path(id));
    // Explorer does its own argument parsing. File names cannot contain quotes.
    Command::new("explorer.exe")
        .raw_arg(format!("/select,\"{path}\""))
        .spawn()
        .map(drop)
        .map_err(|error| CommandError::Failed(error.to_string()))
}

fn find_scan(state: &AppState, id: u32) -> CommandResult<Arc<Scan>> {
    state.scan(id).ok_or(CommandError::Outdated)
}

fn check_entry(scan: &Scan, id: EntryId) -> CommandResult<()> {
    scan.contains(id)
        .then_some(())
        .ok_or_else(|| CommandError::Failed(format!("unknown entry {id}")))
}

fn page<T>(items: &[T], offset: usize, limit: usize) -> &[T] {
    let start = offset.min(items.len());
    let end = start.saturating_add(limit.min(MAX_PAGE)).min(items.len());
    &items[start..end]
}

fn to_row(scan: &Scan, id: EntryId) -> Row {
    let tree = &scan.result.tree;
    let entry: &Entry = tree.get(id);
    Row {
        id,
        name: entry.name.to_string_lossy().into_owned(),
        location: entry
            .parent
            .map(|parent| display_path(&tree.path(parent)))
            .unwrap_or_default(),
        kind: entry.kind,
        size_on_disk: entry.size_on_disk,
        modified: entry.modified_unix_ms(),
        counted_elsewhere: entry.counted_elsewhere,
        incomplete: scan.is_incomplete(id),
        file_count: entry.file_count,
        blocked: scan.blocked(id),
        moved: scan.was_moved(id),
    }
}

#[cfg(test)]
mod tests {
    use super::{Rule, page};

    #[test]
    fn every_rule_is_explained_in_both_languages() {
        let messages = include_str!("../../src/messages.ts");
        for rule in Rule::ALL {
            let name = serde_json::to_value(rule).unwrap();
            let mut keys: Vec<_> = ["title", "what", "why", "effect"]
                .map(|part| format!("rule.{}.{part}", name.as_str().unwrap()))
                .into();
            if let Some(setting) = rule.setting() {
                let setting = serde_json::to_value(setting).unwrap();
                keys.push(format!("setting.{}", setting.as_str().unwrap()));
            }
            for key in keys {
                assert_eq!(messages.matches(&format!("\"{key}\"")).count(), 2, "{key}");
            }
        }
    }

    #[test]
    fn every_reason_is_explained_in_both_languages() {
        use reclaim_core::{LeftReason::*, Protection};
        let messages = include_str!("../../src/messages.ts");
        let blocked = [
            Protection::Windows,
            Protection::Programs,
            Protection::Wsl,
            Protection::AppModules,
            Protection::Cloud,
            Protection::SystemFolder,
            Protection::Unknown,
            Protection::Link,
        ];
        let left = [
            Protected,
            Changed,
            Missing,
            InUse,
            AccessDenied,
            NoBin,
            BinFull,
            UnsupportedPath,
            Cancelled,
            NoHistory,
            Os(5),
        ];
        let blocked = blocked.map(|reason| {
            let name = serde_json::to_value(reason).unwrap();
            format!("blocked.{}", name.as_str().unwrap())
        });
        let left = left.map(|reason| {
            let value = serde_json::to_value(reason).unwrap();
            format!("left.{}", value["kind"].as_str().unwrap())
        });
        for key in blocked.iter().chain(&left) {
            assert_eq!(messages.matches(&format!("\"{key}\"")).count(), 2, "{key}");
        }
    }

    #[test]
    fn pages_stay_inside_the_list() {
        let items: Vec<usize> = (0..1000).collect();
        assert_eq!(page(&items, 990, 100), &items[990..]);
        assert!(page(&items, 5000, 100).is_empty());
        assert_eq!(page(&items, 0, usize::MAX).len(), super::MAX_PAGE);
    }
}
