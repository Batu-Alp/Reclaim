//! Commands the UI can call. Async commands run outside the UI thread.

use std::os::windows::process::CommandExt;
use std::path::PathBuf;
use std::process::Command;
use std::sync::Arc;

use reclaim_core::{
    Drive, Entry, EntryId, EntryKind, FileTree, Group, Item, Progress, Query, Rule, ScanError,
    ScanOptions, SkipReason, View, WindowsSetting, display_path, drive_of_root, drives, scan,
};
use serde::Serialize;
use tauri::ipc::Channel;
use tauri::{AppHandle, Manager, State};
use tauri_plugin_dialog::DialogExt;

use crate::settings::{self, Settings};
use crate::state::{AppState, Scan};

const MAX_PAGE: usize = 500;
const MAX_SUGGESTED_ITEMS: usize = 100;

#[derive(Serialize)]
#[serde(rename_all = "camelCase", tag = "kind", content = "message")]
pub enum CommandError {
    Cancelled,
    /// Another scan is still running.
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

#[tauri::command(async)]
pub fn start_scan(
    state: State<'_, AppState>,
    path: PathBuf,
    on_progress: Channel<Progress>,
) -> CommandResult<Summary> {
    let running = state.begin_scan().ok_or(CommandError::Busy)?;
    let result = scan(
        &path,
        &ScanOptions::default(),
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
        drive: drive_of_root(&root_path),
    })
}

#[tauri::command]
pub fn cancel_scan(state: State<'_, AppState>) {
    state.cancel_scan();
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
    Ok(scan
        .suggestions()
        .iter()
        .map(|suggestion| SuggestionCard {
            rule: suggestion.rule,
            group: suggestion.rule.group(),
            bytes: suggestion.bytes,
            deletable: suggestion.rule.is_deletable(),
            setting: suggestion.rule.setting(),
            item_count: suggestion.items.len(),
            items: page(&suggestion.items, 0, MAX_SUGGESTED_ITEMS)
                .iter()
                .map(to_item)
                .collect(),
        })
        .collect())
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
    fn pages_stay_inside_the_list() {
        let items: Vec<usize> = (0..1000).collect();
        assert_eq!(page(&items, 990, 100), &items[990..]);
        assert!(page(&items, 5000, 100).is_empty());
        assert_eq!(page(&items, 0, usize::MAX).len(), super::MAX_PAGE);
    }
}
