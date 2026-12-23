// Fake backend for browser development, UI tests and screenshots.
import { mockIPC } from "@tauri-apps/api/mocks";
import type { Channel } from "@tauri-apps/api/core";
import type { DeletionProgress, Drive, History, MapNode, Page, Review, Progress, Query, Row, Settings, Skipped, Suggestion, Summary } from "../api";

const MB = 1024 ** 2;
const GB = 1024 ** 3;
const DAY_MS = 24 * 60 * 60 * 1000;

const drives: Drive[] = [
  { path: "C:\\", label: "Windows", kind: "fixed", totalBytes: 128 * GB, freeBytes: 14 * GB },
  { path: "D:\\", label: "Archive", kind: "fixed", totalBytes: 931 * GB, freeBytes: 402 * GB },
  { path: "E:\\", label: "", kind: "removable", totalBytes: 58 * GB, freeBytes: 51 * GB },
];

interface Entry extends Row {
  parent: number;
  category: string;
}

const entries: Entry[] = [];

function add(parent: number, name: string, size: number, days: number, extra: Partial<Entry> = {}) {
  const above = entries[parent];
  const location = above ? `${above.location}${above.location.endsWith("\\") ? "" : "\\"}${above.name}` : "";
  const entry: Entry = {
    id: entries.length,
    parent,
    name,
    location: location.replace(/^\\/, ""),
    kind: "file",
    sizeOnDisk: size,
    modified: Date.now() - days * DAY_MS,
    countedElsewhere: false,
    incomplete: false,
    fileCount: 0,
    blocked: null,
    moved: false,
    category: "other",
    ...extra,
  };
  entries.push(entry);
  return entry.id;
}

const folder = { kind: "directory" } as const;
const root = add(-1, "C:", 0, 0, folder);
const users = add(root, "Users", 0, 3, { ...folder, blocked: "systemFolder" });
const videos = add(users, "Videos", 0, 40, folder);
add(videos, "holiday-2023.mp4", 16.2 * GB, 820, { category: "video" });
add(videos, "birthday.mov", 6.2 * GB, 200, { category: "video" });
const downloads = add(users, "Downloads", 0, 1, folder);
add(downloads, "linux-24.04-desktop.iso", 5.8 * GB, 410, { category: "diskImage" });
add(downloads, "photos-backup.zip", 3.1 * GB, 95, { category: "archive" });
add(downloads, "setup.exe", 240 * MB, 12, { category: "program" });
const documents = add(users, "Documents", 0, 2, folder);
add(documents, "thesis.pdf", 42 * MB, 900, { category: "document" });
add(documents, "report.docx", 0, 20, { category: "document", kind: "cloudFile" });
for (let i = 1; i <= 400; i++) {
  add(documents, `scan-${String(i).padStart(3, "0")}.jpg`, (3 + (i % 7)) * MB, i, { category: "image" });
}
const windows = add(root, "Windows", 0, 5, { ...folder, blocked: "windows" });
add(windows, "system.dat", 21 * GB, 5, { blocked: "windows" });
add(windows, "system-link.dat", 300 * MB, 5, { countedElsewhere: true });
add(root, "Program Files", 38 * GB, 9, { ...folder, fileCount: 51_204, blocked: "programs" });
add(root, "System Volume Information", 0, 1, { ...folder, incomplete: true, blocked: "windows" });
add(root, "Documents and Settings", 0, 900, { kind: "link", blocked: "link" });
add(root, "pagefile.sys", 13 * GB, 0, { blocked: "windows" });
const appData = add(users, "AppData", 0, 1, { ...folder, blocked: "systemFolder" });
const browserCache = add(appData, "Cache", 1.4 * GB, 1, { ...folder, fileCount: 9_120 });
const setupFiles = add(appData, "setup-files", 0.6 * GB, 45, { ...folder, fileCount: 312 });
const exportFile = add(appData, "export.tmp", 0.1 * GB, 20);

for (const entry of [...entries].reverse()) {
  const parent = entries[entry.parent];
  if (!parent) continue;
  if (!entry.countedElsewhere) parent.sizeOnDisk += entry.sizeOnDisk;
  parent.fileCount += entry.kind === "directory" ? entry.fileCount : 1;
}

const summary: Summary = {
  scanId: 1,
  path: "C:\\",
  sizeOnDisk: entries[root]!.sizeOnDisk,
  fileCount: entries[root]!.fileCount,
  skippedCount: 2,
  excludedCount: 0,
  drive: drives[0]!,
};

const skipped: Skipped[] = [
  { path: "C:\\System Volume Information", reason: { kind: "accessDenied" } },
  { path: "C:\\Windows\\SystemTemp", reason: { kind: "os", code: 5 } },
];

const item = (id: number, path: string, gigabytes: number, days: number) => ({
  id,
  path,
  bytes: gigabytes * GB,
  modified: Date.now() - days * DAY_MS,
});

const suggestions: Suggestion[] = [
  {
    rule: "browserCache",
    group: "safe",
    bytes: 1.4 * GB,
    deletable: true,
    setting: null,
    itemCount: 1,
    items: [item(browserCache, "C:\\Users\\AppData\\Local\\Google\\Chrome\\User Data\\Default\\Cache", 1.4, 1)],
  },
  {
    rule: "tempFiles",
    group: "safe",
    bytes: 0.9 * GB,
    deletable: true,
    setting: null,
    itemCount: 214,
    items: [
      item(setupFiles, "C:\\Users\\AppData\\Local\\Temp\\setup-files", 0.6, 45),
      item(exportFile, "C:\\Users\\AppData\\Local\\Temp\\export.tmp", 0.1, 20),
    ],
  },
  {
    rule: "downloadedInstallers",
    group: "yourCall",
    bytes: 8.9 * GB,
    deletable: true,
    setting: null,
    itemCount: 2,
    items: [
      item(6, "C:\\Users\\Downloads\\linux-24.04-desktop.iso", 5.8, 410),
      item(7, "C:\\Users\\Downloads\\photos-backup.zip", 3.1, 95),
    ],
  },
  {
    rule: "recycleBin",
    group: "yourCall",
    bytes: 2.2 * GB,
    deletable: false,
    setting: "recycleBin",
    itemCount: 1,
    items: [item(0, "C:\\$Recycle.Bin", 2.2, 3)],
  },
  {
    rule: "installedPrograms",
    group: "dontTouch",
    bytes: 38 * GB,
    deletable: false,
    setting: "apps",
    itemCount: 1,
    items: [item(0, "C:\\Program Files", 38, 9)],
  },
  {
    rule: "pageFile",
    group: "dontTouch",
    bytes: 13 * GB,
    deletable: false,
    setting: "virtualMemory",
    itemCount: 1,
    items: [item(0, "C:\\pagefile.sys", 13, 0)],
  },
];

/** Like the search in Rust: every form of the letter i is the same. */
const fold = (name: string) => name.replace(/[İIı]/g, "i").toLowerCase();

function runQuery({ view, filter, sort }: Query): Entry[] {
  const inView = (e: Entry) => {
    if (view.kind === "children") return e.parent === view.parent;
    if (view.kind === "folders") return e.kind === "directory" && e.id !== root;
    return (e.kind === "file" || e.kind === "cloudFile") && !e.countedElsewhere;
  };
  const key = { size: "sizeOnDisk", name: "name", modified: "modified" } as const;
  const field = key[sort.key];
  return entries
    .filter(
      (e) =>
        inView(e) &&
        (!filter.name || fold(e.name).includes(fold(filter.name))) &&
        (!filter.category || e.category === filter.category) &&
        e.sizeOnDisk >= (filter.minSizeOnDisk ?? 0) &&
        e.modified >= (filter.modifiedAfter ?? -Infinity) &&
        e.modified < (filter.modifiedBefore ?? Infinity),
    )
    .sort((a, b) => (a[field] < b[field] ? -1 : 1) * (sort.descending ? -1 : 1));
}

function trail(id: number) {
  const crumbs = [];
  for (let e = entries[id]; e; e = entries[e.parent]) {
    crumbs.unshift({ id: e.id, name: e.id === root ? summary.path : e.name, sizeOnDisk: e.sizeOnDisk });
  }
  return crumbs;
}

const mapKinds: Record<string, MapNode["kind"]> = {
  video: "media",
  image: "media",
  audio: "media",
  document: "document",
  archive: "archive",
  diskImage: "archive",
  program: "program",
};

function treemap(start: number): MapNode[] {
  const toNode = (entry: Entry, parent: number): MapNode => ({
    id: entry.id,
    parent,
    name: entry.id === root ? summary.path : entry.name,
    kind: entry.kind === "directory" ? "folder" : (mapKinds[entry.category] ?? "other"),
    bytes: entry.sizeOnDisk,
    count: 0,
    moved: entry.moved,
  });
  const nodes = [toNode(entries[start]!, 0)];
  // Goes on while new folders are added at the end.
  for (let i = 0; i < nodes.length; i++) {
    if (nodes[i]!.kind !== "folder" || nodes[i]!.moved) continue;
    const inside = entries
      .filter((e) => e.parent === nodes[i]!.id && e.sizeOnDisk > 0 && !e.countedElsewhere)
      .sort((a, b) => b.sizeOnDisk - a.sizeOnDisk);
    const rest = inside.splice(60);
    nodes.push(...inside.map((e) => toNode(e, i)));
    if (rest.length === 0) continue;
    const bytes = rest.reduce((sum, e) => sum + e.sizeOnDisk, 0);
    nodes.push({ id: null, parent: i, name: "", kind: "rest", bytes, count: rest.length, moved: false });
  }
  return nodes;
}

const page = <T>(rows: T[], offset: number, limit: number): Page<T> => ({
  total: rows.length,
  rows: rows.slice(offset, offset + limit),
});

/** `scanMs` is how long the fake scan takes. */
export function installMock(scanMs = 2500) {
  let cancelled = false;
  let settings: Settings = { language: null, theme: "system", snow: false, excluded: [] };
  let excluded: string[] = [];
  const calls: string[] = [];
  let planned: Review["items"] = [];
  const history: History = { movedBytes: 0, freedBytes: 0, total: 0, entries: [] };

  function review(ids: number[]): Review {
    const all = ids.map((id) => {
      const known = suggestions.find((s) => s.deletable && s.items.some((i) => i.id === id));
      const suggested = known?.items.find((i) => i.id === id);
      const entry = entries[id]!;
      return {
        id,
        path: suggested?.path ?? `${entry.location}\\${entry.name}`,
        bytes: suggested?.bytes ?? entry.sizeOnDisk,
        isFolder: entry.kind === "directory",
        rule: known?.rule ?? null,
        blocked: entry.blocked,
      };
    });
    planned = all.filter((item) => !item.blocked);
    const bytes = planned.reduce((sum, item) => sum + item.bytes, 0);
    return { planId: 1, items: all, bytes, toFree: bytes, bin: "ready" };
  }

  /** Everything works except for the last of several items, which is in use. */
  async function runDeletion(onProgress: Channel<DeletionProgress>) {
    const items = planned.splice(0);
    const result = { movedCount: 0, movedBytes: 0, toFree: 0, left: [] as object[] };
    for (const [done, item] of items.entries()) {
      onProgress.onmessage({ done, total: items.length });
      await new Promise((resolve) => setTimeout(resolve, scanMs / 5));
      const reason = done > 0 && done === items.length - 1 ? ({ kind: "inUse" } as const) : null;
      if (reason) {
        result.left.push({ path: item.path, reason });
      } else {
        entries[item.id]!.moved = true;
        result.movedCount += 1;
        result.movedBytes += item.bytes;
        result.toFree += item.bytes;
        history.movedBytes += item.bytes;
      }
      history.total += 1;
      history.entries.unshift({
        time: Date.now(),
        path: item.path,
        bytes: item.bytes,
        status: reason ? "left" : "inBin",
        reason,
      });
    }
    return result;
  }

  async function runScan(onProgress: Channel<Progress>): Promise<Summary> {
    cancelled = false;
    const steps = 20;
    for (let step = 1; step <= steps; step++) {
      await new Promise((resolve) => setTimeout(resolve, scanMs / steps));
      if (cancelled) throw { kind: "cancelled" };
      onProgress.onmessage({
        files: Math.round((summary.fileCount * step) / steps),
        directories: 300 * step,
        sizeOnDisk: (summary.sizeOnDisk * step) / steps,
      });
    }
    return { ...summary, excludedCount: excluded.length };
  }

  mockIPC((command, payload) => {
    calls.push(command);
    const args = payload as Record<string, unknown>;
    const offset = args?.offset as number;
    const limit = args?.limit as number;
    switch (command) {
      case "load_settings":
        return settings;
      case "save_settings":
        settings = args.settings as Settings;
        return;
      case "list_drives":
        return drives;
      case "pick_folder":
        return "C:\\Users";
      case "start_scan":
        excluded = args.excluded as string[];
        return runScan(args.onProgress as Channel<Progress>);
      case "cancel_scan":
        cancelled = true;
        return;
      case "query_entries":
        return page(runQuery(args.query as Query), offset, limit);
      case "folder_trail":
        return trail(args.id as number);
      case "treemap":
        return treemap(args.id as number);
      case "skipped_locations":
        return page(skipped, offset, limit);
      case "load_suggestions":
        return suggestions;
      case "prepare_deletion":
        return review(args.ids as number[]);
      case "start_deletion":
        return runDeletion(args.onProgress as Channel<DeletionProgress>);
      case "load_history":
        return history;
      case "open_windows_setting":
      case "reveal_in_explorer":
        return;
    }
    throw new Error(`unknown command ${command}`);
  }, { shouldMockEvents: true });
  return { calls, savedSettings: () => settings, lastExcluded: () => excluded };
}
