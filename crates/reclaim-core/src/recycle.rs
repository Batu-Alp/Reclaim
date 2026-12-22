//! Moves items to the Recycle Bin without ever deleting anything for good.
//!
//! The shell's own delete operation is not used on purpose. In tests it
//! permanently deleted items that did not fit in the bin and reported success,
//! even with `FOFX_RECYCLEONDELETE` and a progress sink that asked for recycling.
//!
//! Instead, an item is renamed into the bin of its own drive, next to a small
//! record of where it came from. That is how the shell stores items too, and a
//! rename cannot lose data: it either happens or leaves the item in place.

use std::collections::hash_map::RandomState;
use std::ffi::OsStr;
use std::fs::{self, OpenOptions};
use std::hash::{BuildHasher, Hasher};
use std::io::Write;
use std::os::windows::ffi::OsStrExt;
use std::os::windows::io::OwnedHandle;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use windows_sys::Win32::Foundation::{ERROR_ALREADY_EXISTS, ERROR_FILE_EXISTS};
use windows_sys::Win32::System::Registry::{HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE};

use crate::tree::{display_path, unix_ms_to_filetime};
use crate::win;

const POLICY: &str = r"Software\Microsoft\Windows\CurrentVersion\Policies\Explorer";
const SETTINGS: &str = r"Software\Microsoft\Windows\CurrentVersion\Explorer\BitBucket\Volume";

/// The current user's Recycle Bin on one drive.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Bin {
    folder: PathBuf,
    root: PathBuf,
    /// Largest total size in bytes, as set in Windows.
    limit: u64,
}

impl Bin {
    /// The bin of the drive that holds `path`. `None` if there is no bin, it is
    /// turned off or its size is unknown. Nothing may be moved there then.
    pub fn of(path: &Path) -> Option<Self> {
        let root = win::volume_root(path)?;
        if win::file_system(&root)? != "NTFS" {
            return None;
        }
        let is_off = |key| win::registry_number(key, POLICY, "NoRecycleFiles") == Some(1);
        if is_off(HKEY_CURRENT_USER) || is_off(HKEY_LOCAL_MACHINE) {
            return None;
        }
        let settings = format!(r"{SETTINGS}\{}", win::volume_guid(&root)?);
        let number = |name| win::registry_number(HKEY_CURRENT_USER, &settings, name);
        if number("NukeOnDelete")? != 0 {
            return None;
        }
        let limit = u64::from(number("MaxCapacity")?) * 1024 * 1024;

        let folder = root.join("$Recycle.Bin").join(win::user_sid()?);
        for part in [folder.parent()?, &folder] {
            let info = win::info(&win::open_item(part, false).ok()?)?;
            if !info.is_directory() || info.is_link() {
                return None;
            }
        }
        Some(Self {
            folder,
            root,
            limit,
        })
    }

    /// Windows permanently deletes the oldest items of a bin that gets too full,
    /// so there must be room for everything.
    pub fn has_room_for(&self, bytes: u64) -> bool {
        win::recycle_bin_size(&self.root).is_some_and(|used| fits(used, bytes, self.limit))
    }

    /// Moves the open item, which must have been opened for deletion, and
    /// returns its new path. `from` is its current path, shown in the bin.
    pub fn take(&self, item: &OwnedHandle, from: &Path, size: u64) -> Result<PathBuf, u32> {
        let from = display_path(from);
        let extension = extension(Path::new(&from));
        for _ in 0..20 {
            let name = random_name();
            let record = self.folder.join(format!("$I{name}{extension}"));
            let target = self.folder.join(format!("$R{name}{extension}"));
            let mut file = match OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(&record)
            {
                Ok(file) => file,
                Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => continue,
                Err(error) => return Err(os_code(&error)),
            };
            let written = file
                .write_all(&record_bytes(&from, size))
                .and_then(|()| file.sync_all());
            drop(file);
            let moved = match written {
                Ok(()) => win::rename_open(item, &target),
                Err(error) => Err(os_code(&error)),
            };
            match moved {
                Ok(()) => {
                    win::notify_moved(from.as_ref());
                    return Ok(target);
                }
                Err(code) => {
                    // Only the record from above. The item itself has not moved.
                    let _ = fs::remove_file(&record);
                    if code != ERROR_ALREADY_EXISTS && code != ERROR_FILE_EXISTS {
                        return Err(code);
                    }
                }
            }
        }
        Err(ERROR_ALREADY_EXISTS)
    }
}

fn fits(used: u64, more: u64, limit: u64) -> bool {
    used.checked_add(more).is_some_and(|total| total <= limit)
}

fn os_code(error: &std::io::Error) -> u32 {
    error.raw_os_error().unwrap_or(0) as u32
}

/// Includes the dot. The record and the item must have the same extension.
fn extension(path: &Path) -> String {
    path.file_name()
        .and_then(OsStr::to_str)
        .and_then(|name| name.rfind('.').map(|dot| &name[dot..]))
        .filter(|extension| extension.len() > 1 && !extension.contains(' '))
        .unwrap_or_default()
        .to_owned()
}

/// Six characters, like the names Windows gives.
fn random_name() -> String {
    const LETTERS: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789";
    let mut number = RandomState::new().build_hasher().finish();
    (0..6)
        .map(|_| {
            let letter = LETTERS[(number % LETTERS.len() as u64) as usize];
            number /= LETTERS.len() as u64;
            char::from(letter)
        })
        .collect()
}

/// The `$I` format of Windows 10 and later: version, size, time, path length
/// including the final null, path.
fn record_bytes(path: &str, size: u64) -> Vec<u8> {
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |time| time.as_millis() as i64);
    let path: Vec<u16> = OsStr::new(path).encode_wide().chain([0]).collect();
    let mut bytes = Vec::with_capacity(28 + path.len() * 2);
    bytes.extend(2u64.to_le_bytes());
    bytes.extend(size.to_le_bytes());
    bytes.extend(unix_ms_to_filetime(now).to_le_bytes());
    bytes.extend((path.len() as u32).to_le_bytes());
    bytes.extend(path.iter().flat_map(|unit| unit.to_le_bytes()));
    bytes
}

/// These tests use the real Recycle Bin, but only with files they create. They
/// remove exactly those again and never empty the bin.
#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use std::process::Command;

    /// A folder next to the build output, on the same drive as the project.
    pub fn test_folder() -> tempfile::TempDir {
        let target = Path::new(env!("CARGO_MANIFEST_DIR")).join(r"..\..\target");
        let target = PathBuf::from(display_path(&target.canonicalize().unwrap()));
        tempfile::Builder::new()
            .prefix("reclaim-test-")
            .tempdir_in(target)
            .unwrap()
    }

    /// Removes one item that a test put in the bin, with its record.
    pub fn remove_from_bin(recycled: &Path) {
        let name = recycled.file_name().unwrap().to_str().unwrap();
        let folder = recycled.parent().unwrap().parent().unwrap();
        assert!(name.starts_with("$R") && folder.ends_with("$Recycle.Bin"));
        if recycled.is_dir() {
            fs::remove_dir_all(recycled).unwrap();
        } else {
            fs::remove_file(recycled).unwrap();
        }
        fs::remove_file(recycled.with_file_name(name.replacen("$R", "$I", 1))).unwrap();
    }

    fn take(path: &Path, size: u64) -> Result<PathBuf, u32> {
        let item = win::open_item(path, true)?;
        Bin::of(path).unwrap().take(&item, path, size)
    }

    /// Uses the shell to look at one item in the bin and to restore it.
    #[test]
    fn windows_lists_and_restores_what_was_moved() {
        const SCRIPT: &str = r#"
            $item = (New-Object -ComObject Shell.Application).NameSpace(10).Items() |
                Where-Object { $_.Path -eq $env:ITEM }
            if (-not $item) { 'not listed'; exit 1 }
            $from = $item.ExtendedProperty('System.Recycle.DeletedFrom')
            if ($from -ne $env:FROM) { "wrong origin: $from"; exit 1 }
            if (-not $item.ExtendedProperty('System.Recycle.DateDeleted')) { 'no date'; exit 1 }
            if ([long]$item.ExtendedProperty('System.Size') -ne [long]$env:SIZE) {
                "wrong size: $($item.ExtendedProperty('System.Size'))"; exit 1
            }
            $item.InvokeVerb('undelete')
            for ($i = 0; $i -lt 50 -and -not (Test-Path -LiteralPath $env:BACK); $i++) {
                Start-Sleep -Milliseconds 100
            }
        "#;
        let dir = test_folder();
        fs::write(dir.path().join("Çığ öşü.txt"), "turkish").unwrap();
        fs::write(dir.path().join("no extension"), "plain").unwrap();
        fs::create_dir_all(dir.path().join(r"folder.d\a\b")).unwrap();
        fs::write(dir.path().join(r"folder.d\a\b\c.txt"), "nested").unwrap();
        for (name, inside, content) in [
            ("Çığ öşü.txt", "", "turkish"),
            ("no extension", "", "plain"),
            ("folder.d", r"a\b\c.txt", "nested"),
        ] {
            let path = dir.path().join(name);
            let recycled = take(&path, content.len() as u64).unwrap();
            assert!(!path.exists() && recycled.exists());
            let output = Command::new("powershell.exe")
                .args(["-NoProfile", "-Command", SCRIPT])
                .env("ITEM", display_path(&recycled))
                .env("FROM", dir.path())
                .env("SIZE", content.len().to_string())
                .env("BACK", &path)
                .output()
                .unwrap();
            let message = String::from_utf8_lossy(&output.stdout);
            if recycled.exists() {
                remove_from_bin(&recycled);
            } else {
                // Windows leaves the record behind when it restores something.
                let name = recycled.file_name().unwrap().to_str().unwrap();
                let record = recycled.with_file_name(name.replacen("$R", "$I", 1));
                fs::remove_file(record).unwrap();
            }
            assert!(output.status.success(), "{name}: {message}");
            let restored = if inside.is_empty() {
                path
            } else {
                path.join(inside)
            };
            assert_eq!(fs::read_to_string(restored).unwrap(), content, "{name}");
        }
    }

    #[test]
    fn windows_counts_moved_items_in_the_size_of_the_bin() {
        let dir = test_folder();
        let path = dir.path().join("large.bin");
        fs::write(&path, vec![1; 30_000_000]).unwrap();
        let bin = Bin::of(&path).unwrap();
        let before = win::recycle_bin_size(&bin.root).unwrap();
        let recycled = take(&path, 30_000_000).unwrap();
        let after = win::recycle_bin_size(&bin.root).unwrap();
        remove_from_bin(&recycled);
        // Other tests may add or remove a few bytes at the same time.
        assert!(after > before + 29_000_000, "{before} -> {after}");
    }

    #[test]
    fn an_item_that_cannot_be_moved_stays_whole_and_leaves_no_record() {
        let dir = test_folder();
        let folder = dir.path().join("folder.locked");
        fs::create_dir_all(folder.join("sub")).unwrap();
        for name in ["a.txt", r"sub\open.txt", "z.txt"] {
            fs::write(folder.join(name), "x").unwrap();
        }
        let open = fs::File::open(folder.join(r"sub\open.txt")).unwrap();
        let bin = Bin::of(&folder).unwrap();
        let records = || {
            fs::read_dir(&bin.folder)
                .unwrap()
                .filter(|e| {
                    let name = e.as_ref().unwrap().file_name();
                    name.to_string_lossy().ends_with(".locked")
                })
                .count()
        };
        assert!(take(&folder, 3).is_err());
        assert_eq!(records(), 0);
        for name in ["a.txt", r"sub\open.txt", "z.txt"] {
            assert!(folder.join(name).exists(), "{name}");
        }
        drop(open);
    }

    #[test]
    fn the_bin_never_gets_more_than_its_limit() {
        assert!(fits(60, 40, 100));
        assert!(!fits(60, 41, 100));
        assert!(!fits(60, u64::MAX, 100));
    }

    #[test]
    fn records_follow_the_windows_format() {
        let bytes = record_bytes(r"C:\ö.txt", 5);
        assert_eq!(
            bytes[..16],
            [2, 0, 0, 0, 0, 0, 0, 0, 5, 0, 0, 0, 0, 0, 0, 0]
        );
        assert_eq!(bytes[24..28], [9, 0, 0, 0]);
        assert_eq!(bytes.len(), 28 + 9 * 2);
        assert_eq!(extension(Path::new(r"C:\a.b\name.tar.gz")), ".gz");
        assert_eq!(extension(Path::new(r"C:\a.b\name")), "");
        assert_eq!(extension(Path::new(r"C:\Vol. 2 copy")), "");
    }
}
