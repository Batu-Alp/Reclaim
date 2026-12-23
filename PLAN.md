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
- **Deletion** must not fall back to permanent deletion. The shell's delete operation
  (`IFileOperation`) does that when an item does not fit in the Recycle Bin, and in our
  tests it did so silently, reported success and ignored a progress sink that tried to
  stop it. So Reclaim renames the item into the bin of its drive and writes the `$I`
  record itself. A rename cannot lose data. Microsoft does not document the record
  format, so a test checks that Windows lists and restores such items.
- **A full bin** makes Windows delete its oldest items for good. An item is only moved
  if it fits next to what is already there.
- **Confirmation** is enforced in Rust: only the items of the last review can be moved,
  and only once.
- **Protection lives in Rust**, not only in the UI. A folder that contains something
  protected is protected too. `Program Files` is protected on every drive. Programs
  elsewhere are recognised by their install location, `PATH` or uninstaller.
- **The treemap** only shows and navigates. Selecting for deletion stays in the list,
  so a stray click cannot select anything. Rust sends at most 2,000 items per folder and
  merges the rest. File types share four colours, because more cannot be told apart by
  everyone when any two can be neighbours.
- **Space freed**: moving an item to the Recycle Bin frees no space until the bin is
  emptied. The app shows both numbers and never empties the bin itself.
- **OneDrive**: deleting a synced file also deletes it from the cloud, so synced files
  are not deletable in the first version.
- **One window**: a second start wakes the first one through a named event instead of
  looking for its title, because an Explorer window can have the same title. The window
  size is in its own file, because the UI replaces the settings as a whole.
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
| 6 | `chore/release-setup` | English and Turkish README and an installer that needs no admin rights are ready. No CI: the checks run locally. |
| 7 | `feat/search-and-rescan` | Search by name, scanning again, shortcuts, version number, a single window that remembers its size, and scan activity on the taskbar work. |

## Out of scope

Automatic or scheduled deletion, registry cleaning, duplicate detection, comparing scans.
