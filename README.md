<p align="center">
  <img src="public/icon.svg" width="72" alt="">
</p>

<h1 align="center">Reclaim</h1>

<p align="center">
  See what takes up space on your Windows drives, and decide what to delete.<br>
  <strong>English</strong> · <a href="README.tr.md">Türkçe</a>
</p>

![Map of a drive, coloured by file type](docs/images/map-en.png)

Reclaim scans a drive or folder and shows where the space went. It suggests what could be
deleted, explains why, and says what happens if you do. You always make the decision, and
nothing is ever deleted permanently.

*The screenshots show made-up files.*

## Features

- **Scan** a whole drive or a single folder, without administrator rights.
- **Explore** the results as a list or a map, or go straight to the largest files and folders.
- **Search** files and folders by name, and filter them by size, type or date.
- **Suggestions** in three groups: safe to delete, your call, and don't touch.
- **Delete** in clear steps: select, review, confirm. Items go to the Recycle Bin.
- **History** of everything that was moved, and whether its space is free by now.
- **Settings** for language (English and Turkish), light or dark theme, excluded folders,
  and snow.

Shortcuts: `Ctrl+F` searches by name, `F5` scans the same place again, and `Backspace` goes
up one folder.

| Suggestions with explanations | Review before anything moves |
|---|---|
| ![Suggestions](docs/images/suggestions-en.png) | ![Review](docs/images/review-en.png) |

## What keeps your files safe

- Nothing is preselected, and nothing is moved before you confirm the full list.
- Items only go to the Recycle Bin. If something does not fit or cannot go there, it stays
  where it is and Reclaim tells you why.
- Every item is checked right before it is moved. If it changed since the scan, it stays.
- Windows files, installed programs, WSL and Docker data, and the `node_modules` of apps
  and editor extensions cannot be selected.
- A file is never suggested only because you have not opened it for a long time.
- Files that exist only in the cloud are never downloaded.
- The app makes no network requests. Settings and history stay on your computer.

Moving something to the Recycle Bin does not free any space yet. That happens when you
empty the bin in Windows, so Reclaim shows both numbers separately.

## Install

You need 64-bit Windows 10 or 11. Reclaim was developed and tested on Windows 10.

1. Download `Reclaim_x.y.z_x64-setup.exe` from
   [Releases](https://github.com/Batu-Alp/Reclaim/releases).
2. Run it. It installs for your user only and does not ask for administrator rights.

The installer is not signed, so Windows SmartScreen may show a warning. Choose **More info**
and **Run anyway** if you trust the source, or build it yourself.

Reclaim uses Microsoft Edge WebView2, which is usually part of Windows. If it is missing or
too old, the installer downloads it from Microsoft.

Uninstall it like any other app in the Windows settings. Your settings and history stay
unless you tick the box that deletes them. Items in the Recycle Bin are not touched.

## Build it yourself

You need [Rust](https://rustup.rs) with the MSVC build tools, and [Node.js](https://nodejs.org)
22.12 or a newer LTS version.

```powershell
npm ci
npm run app             # run the app in development
npm run app:installer   # build the installer in target/release/bundle/nsis
```

Run the checks:

```powershell
npm run build           # needed once before the Rust commands
npm test
cargo test --workspace
cargo clippy --workspace --all-targets -- -D warnings
```

Some tests move small files they create themselves to the real Recycle Bin, check that
Windows can restore them, and remove them again.

`npm run dev` opens only the interface in a browser, with fake data.

## How it is built

The core is written in Rust, the window uses [Tauri 2](https://tauri.app), and the interface
is Vue 3 with TypeScript. [PLAN.md](PLAN.md) explains the structure and the main decisions,
such as why Reclaim does not use the Windows delete function.

## Limits

- Reclaim writes the Recycle Bin records itself, in a format Microsoft does not document.
  Restoring was checked on Windows 10 only.
- Programs outside `Program Files` are recognised by where Windows says they are installed,
  by `PATH`, or by their uninstaller. Portable programs may not be recognised.
- It cannot look into folders your user has no access to. It lists them instead.
- Synced OneDrive files cannot be deleted here, because that would delete them from the
  cloud too.
- It does not delete on a schedule, clean the registry, or look for duplicates.

## License

[MIT](LICENSE)
