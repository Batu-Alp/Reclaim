# Reclaim

Windows disk analysis and cleanup app. Phases and design decisions are in `PLAN.md`.

## Commands

```powershell
cargo test --workspace
cargo clippy --workspace --all-targets -- -D warnings
cargo fmt --all --check
npm test
npm run build          # type check + UI bundle; tauri needs dist/ to compile
npm run app            # run the app in development
npm run app:build      # release exe in target/release
npm run app:installer  # NSIS installer in target/release/bundle/nsis
npm run dev            # UI only, in a browser with fake data
cargo run --release --example scan -- "<folder>"
```

## Deletion rules

- Never delete without confirmation. Never preselect an item.
- Recycle Bin only. If an item cannot go there, leave it in place and warn.
- Never use the shell delete APIs (`IFileOperation`, `SHFileOperation`) or crates built on
  them. They can delete permanently without a warning, see `PLAN.md`.
- Right before deleting, check that the item has not changed since the scan.
- Enforce protection in `reclaim-core`, not only in the UI.
- Never deletable: Windows system files, `Program Files`, WSL files, and `node_modules`
  inside AppData or editor extensions.
- `hiberfil.sys` and `pagefile.sys`: only explain them and point to the Windows setting.
- "Not opened for a long time" is never enough reason on its own.
- Show "moved to Recycle Bin" and "space freed" separately.

## Scan rules

- Report size on disk. Do not follow links or count hardlinks twice.
- Never open or read cloud-only files.
- Do not require admin rights. Report unreadable locations.

## UI rules

- Every text goes in `src/messages.ts`, in English and Turkish.
- The UI refers to scanned items by id, never by path. Lists are paged.
- Keep the CSP strict: no remote resources, inline scripts or inline images.

## Working rules

- Talk to the user in Turkish. Write code, comments and commit messages in English.
- Ask before committing, pushing, or installing anything.
- Do not start the next phase without approval.
- Test deletion only in a fake folder created for the test.
- The app makes no network requests.
- Do not add or run GitHub Actions without approval.
- `README.md` and `README.tr.md` say the same. Screenshots come from `npm run dev`.
- This repo is public: no personal paths or real file names in code, tests or screenshots.
- One branch per phase (names in `PLAN.md`), Conventional Commits.
