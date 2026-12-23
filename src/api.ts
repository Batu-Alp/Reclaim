// Typed access to the commands in src-tauri/src/commands.rs.
import { Channel, invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";

export const themes = ["light", "dark"] as const;

export interface Settings {
  /** `null` follows the Windows language. */
  language: "en" | "tr" | null;
  /** "system" until the user picks one, which means the Windows theme. */
  theme: "system" | (typeof themes)[number];
  snow: boolean;
  /** Folders that scans leave out. */
  excluded: string[];
}

export interface Drive {
  path: string;
  label: string;
  kind: "fixed" | "removable";
  totalBytes: number;
  freeBytes: number;
}

export interface Progress {
  files: number;
  directories: number;
  sizeOnDisk: number;
}

export interface Summary {
  scanId: number;
  path: string;
  sizeOnDisk: number;
  fileCount: number;
  skippedCount: number;
  excludedCount: number;
  drive: Drive | null;
}

export const categories = [
  "video",
  "image",
  "audio",
  "document",
  "archive",
  "diskImage",
  "program",
  "other",
] as const;
export type Category = (typeof categories)[number];

export type SortKey = "size" | "name" | "modified";

export interface Sort {
  key: SortKey;
  descending: boolean;
}

export interface Filter {
  /** Part of the name, in any case. */
  name?: string;
  category?: Category;
  minSizeOnDisk?: number;
  modifiedAfter?: number;
  modifiedBefore?: number;
}

export type View = { kind: "children"; parent: number } | { kind: "files" } | { kind: "folders" };

export interface Query {
  view: View;
  filter: Filter;
  sort: Sort;
}

export interface Row {
  id: number;
  name: string;
  location: string;
  kind: "file" | "cloudFile" | "directory" | "link" | "excluded";
  sizeOnDisk: number;
  modified: number;
  countedElsewhere: boolean;
  incomplete: boolean;
  fileCount: number;
  /** Why it cannot be selected. */
  blocked: Protection | null;
  /** In the Recycle Bin since the scan. */
  moved: boolean;
}

export type Protection =
  | "windows"
  | "programs"
  | "wsl"
  | "appModules"
  | "cloud"
  | "systemFolder"
  | "unknown"
  | "link";

export type LeftReason =
  | {
      kind:
        | "protected"
        | "changed"
        | "missing"
        | "inUse"
        | "accessDenied"
        | "noBin"
        | "binFull"
        | "unsupportedPath"
        | "cancelled"
        | "noHistory";
    }
  | { kind: "os"; code: number };

export interface Review {
  planId: number;
  items: {
    id: number;
    path: string;
    bytes: number;
    isFolder: boolean;
    rule: Suggestion["rule"] | null;
    blocked: Protection | null;
  }[];
  bytes: number;
  toFree: number;
  bin: "ready" | "missing" | "tooSmall";
}

export interface DeletionProgress {
  done: number;
  total: number;
}

export interface DeletionResult {
  movedCount: number;
  movedBytes: number;
  toFree: number;
  left: { path: string; reason: LeftReason }[];
}

export interface HistoryEntry {
  time: number;
  path: string;
  bytes: number;
  status: "inBin" | "restored" | "onDrive" | "gone" | "left" | "unknown";
  reason: LeftReason | null;
}

export interface History {
  movedBytes: number;
  freedBytes: number;
  total: number;
  entries: HistoryEntry[];
}

export interface MapNode {
  /** `null` for the rest of a folder. */
  id: number | null;
  /** Position of the folder it is in. The first node is the folder on screen. */
  parent: number;
  name: string;
  kind: "folder" | "media" | "document" | "archive" | "program" | "other" | "rest";
  bytes: number;
  /** Number of items in the rest of a folder. */
  count: number;
  moved: boolean;
}

export interface Page<T> {
  total: number;
  rows: T[];
}

export interface Crumb {
  id: number;
  name: string;
  sizeOnDisk: number;
}

export interface Skipped {
  path: string;
  reason: { kind: "accessDenied" | "cloudOnly" | "vanished" } | { kind: "os"; code: number };
}

export const groups = ["safe", "yourCall", "dontTouch"] as const;
export type Group = (typeof groups)[number];

export const rules = ["tempFiles", "browserCache", "appCache", "shaderCache", "crashDumps", "downloadCache", "nodeModules", "buildOutput", "pythonEnvironment", "packageLibrary", "aiModels", "downloadedInstallers", "recycleBin", "hibernation", "pageFile", "previousWindows", "windowsFolder", "installedPrograms", "linuxDisks", "searchIndex"] as const;

export type WindowsSetting =
  | "apps"
  | "storage"
  | "powerOptions"
  | "virtualMemory"
  | "searchIndex"
  | "recycleBin";

export interface Suggestion {
  rule: (typeof rules)[number];
  group: Group;
  /** Space that deleting would free, or that is used if it is not deletable. */
  bytes: number;
  deletable: boolean;
  setting: WindowsSetting | null;
  itemCount: number;
  /** The largest items only, see `itemCount`. */
  items: { id: number; path: string; bytes: number; modified: number }[];
}

export interface CommandError {
  kind: "cancelled" | "busy" | "outdated" | "failed";
  message?: string;
}

export const ROOT_ID = 0;

export const loadSettings = () => invoke<Settings>("load_settings");
export const saveSettings = (settings: Settings) => invoke<void>("save_settings", { settings });

export const listDrives = () => invoke<Drive[]>("list_drives");
export const pickFolder = () => invoke<string | null>("pick_folder");
/** Also stops a deletion after the current item. */
export const cancelScan = () => invoke<void>("cancel_scan");

export function startScan(
  path: string,
  excluded: string[],
  onProgress: (progress: Progress) => void,
) {
  const channel = new Channel<Progress>();
  channel.onmessage = onProgress;
  return invoke<Summary>("start_scan", { path, excluded, onProgress: channel });
}

export const queryEntries = (scanId: number, query: Query, offset: number, limit: number) =>
  invoke<Page<Row>>("query_entries", { scanId, query, offset, limit });

export const folderTrail = (scanId: number, id: number) =>
  invoke<Crumb[]>("folder_trail", { scanId, id });

export const skippedLocations = (scanId: number, offset: number, limit: number) =>
  invoke<Page<Skipped>>("skipped_locations", { scanId, offset, limit });

export const loadSuggestions = (scanId: number) =>
  invoke<Suggestion[]>("load_suggestions", { scanId });

/** Collects the selected items for one last look. Moves nothing. */
export const prepareDeletion = (scanId: number, ids: number[]) =>
  invoke<Review>("prepare_deletion", { scanId, ids });

/** Moves what the review showed. Works once per review. */
export function startDeletion(planId: number, onProgress: (progress: DeletionProgress) => void) {
  const channel = new Channel<DeletionProgress>();
  channel.onmessage = onProgress;
  return invoke<DeletionResult>("start_deletion", { planId, onProgress: channel });
}

export const loadTreemap = (scanId: number, id: number) =>
  invoke<MapNode[]>("treemap", { scanId, id });

/** Calls back when the window is minimized or comes back. Returns a way to stop. */
export const onMinimized = (callback: (minimized: boolean) => void) =>
  listen<boolean>("minimized", (event) => callback(event.payload));

export const loadHistory = () => invoke<History>("load_history");

export const openWindowsSetting = (setting: WindowsSetting) =>
  invoke<void>("open_windows_setting", { setting });

export const revealInExplorer = (scanId: number, id: number) =>
  invoke<void>("reveal_in_explorer", { scanId, id });

export function toCommandError(error: unknown): CommandError {
  if (typeof error === "object" && error !== null && "kind" in error) {
    return error as CommandError;
  }
  return { kind: "failed", message: String(error) };
}
