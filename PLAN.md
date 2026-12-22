# Reclaim plan

Reclaim is a Windows desktop app that shows what takes up disk space and suggests
what could be deleted and why. The user always makes the deletion decision.

## Architecture

| Path | Role |
|---|---|
| `crates/reclaim-core` | Scanning, suggestion rules, deletion. No Tauri dependency, so it can be tested alone. |
| `src-tauri` | Thin layer between the core and the UI. |
| `src` | Vue 3 + TypeScript UI. Canvas for the treemap and snow. |

The file tree stays in Rust. The UI only receives throttled progress, paged lists
and aggregated treemap data.

## Key decisions

- **Scanning** reads whole directories in bulk instead of opening each file. Links
  (junctions, symlinks, mount points) are listed but not followed. Hardlinked data is
  counted once. Cloud-only content is never opened.
- **Deletion** must not fall back to permanent deletion. Windows can do that when an
  item does not fit in the Recycle Bin or the bin is disabled, so the operation has to
  detect it and leave the item in place.
- **Protection lives in Rust**, not only in the UI. A folder that contains something
  protected is protected too. `Program Files` is protected on every drive.
- **Space freed**: moving an item to the Recycle Bin frees no space until the bin is
  emptied. The app shows both numbers and never empties the bin itself.
- **OneDrive**: deleting a synced file also deletes it from the cloud, so synced files
  are not deletable in the first version.
- **Privacy**: no network requests, telemetry or auto-update. History and settings are
  local JSON files.

## Phases

| # | Branch | Done when |
|---|---|---|
| 1 | `feat/scan-engine` | Size, hardlink, junction, unreadable folder and cancel tests pass. A small CLI can scan a folder. |
| 2 | `feat/results-ui` | Home screen, list, filters and a settings screen for language and theme work. The UI stays responsive during a scan. |
| 3 | `feat/suggestion-rules` | Every rule and protected path is tested. Explanations exist in Turkish and English. |
| 4 | `feat/deletion-flow` | Deletion, changed-file and does-not-fit-in-bin tests pass in a fake folder. History works. |
| 5 | `feat/treemap-and-snow` | Treemap works. Settings gain snow mode (off by default) and excluded folders. Snow pauses when minimized, on battery, or when Windows animations are off. |
| 6 | `chore/release-setup` | English and Turkish README, CI and installer are ready. |

## Out of scope

Automatic or scheduled deletion, registry cleaning, duplicate detection, comparing scans.
