//! Thin wrappers around the Windows file APIs used by the scanner.

use std::ffi::{OsStr, OsString};
use std::mem::{offset_of, size_of};
use std::os::windows::ffi::{OsStrExt, OsStringExt};
use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
use std::path::{Path, PathBuf};
use std::ptr::{null, null_mut};

use windows_sys::Win32::Foundation::{
    ERROR_INVALID_FUNCTION, ERROR_INVALID_LEVEL, ERROR_INVALID_PARAMETER, ERROR_NO_MORE_FILES,
    ERROR_NOT_SUPPORTED, ERROR_SUCCESS, GetLastError, INVALID_HANDLE_VALUE, SetLastError,
};
use windows_sys::Win32::Globalization::{CSTR_EQUAL, CompareStringOrdinal};
use windows_sys::Win32::Storage::FileSystem::{
    BY_HANDLE_FILE_INFORMATION, CreateFileW, FILE_ATTRIBUTE_COMPRESSED, FILE_ATTRIBUTE_DIRECTORY,
    FILE_ATTRIBUTE_OFFLINE, FILE_ATTRIBUTE_RECALL_ON_DATA_ACCESS, FILE_ATTRIBUTE_RECALL_ON_OPEN,
    FILE_ATTRIBUTE_REPARSE_POINT, FILE_ATTRIBUTE_SPARSE_FILE, FILE_FLAG_BACKUP_SEMANTICS,
    FILE_FLAG_OPEN_REPARSE_POINT, FILE_FULL_DIR_INFO, FILE_ID_EXTD_DIR_INFO, FILE_LIST_DIRECTORY,
    FILE_SHARE_DELETE, FILE_SHARE_READ, FILE_SHARE_WRITE, FileFullDirectoryInfo,
    FileIdExtdDirectoryInfo, GetCompressedFileSizeW, GetDiskFreeSpaceExW, GetDriveTypeW,
    GetFileInformationByHandle, GetFileInformationByHandleEx, GetLogicalDrives,
    GetVolumeInformationW, INVALID_FILE_SIZE, OPEN_EXISTING,
};

use windows_sys::Win32::System::Com::CoTaskMemFree;
use windows_sys::Win32::System::Registry::{
    HKEY, HKEY_CURRENT_USER, KEY_READ, RRF_RT_REG_SZ, RegCloseKey, RegEnumKeyExW, RegGetValueW,
    RegOpenKeyExW,
};
use windows_sys::Win32::UI::Shell::{FOLDERID_Downloads, SHGetKnownFolderPath};

use crate::drives::DriveKind;

// Values returned by GetDriveTypeW.
const DRIVE_REMOVABLE: u32 = 2;
const DRIVE_FIXED: u32 = 3;

/// Set on tags that stand for another location: junctions, symlinks, mount points.
const REPARSE_TAG_NAME_SURROGATE: u32 = 0x2000_0000;

const BUFFER_BYTES: usize = 64 * 1024;

/// One item as reported by its parent directory.
pub struct RawEntry {
    pub name: OsString,
    pub attributes: u32,
    pub reparse_tag: u32,
    pub file_id: Option<u128>,
    pub logical_size: u64,
    pub allocated: u64,
    pub created: i64,
    pub modified: i64,
}

impl RawEntry {
    pub fn is_directory(&self) -> bool {
        self.attributes & FILE_ATTRIBUTE_DIRECTORY != 0
    }

    pub fn is_link(&self) -> bool {
        self.attributes & FILE_ATTRIBUTE_REPARSE_POINT != 0
            && self.reparse_tag & REPARSE_TAG_NAME_SURROGATE != 0
    }

    /// Opening or listing this item may fetch data from a cloud provider.
    pub fn recalls_from_cloud(&self) -> bool {
        self.attributes
            & (FILE_ATTRIBUTE_RECALL_ON_DATA_ACCESS
                | FILE_ATTRIBUTE_RECALL_ON_OPEN
                | FILE_ATTRIBUTE_OFFLINE)
            != 0
    }

    /// The directory listing may not match the real disk usage of these files.
    pub fn needs_size_query(&self) -> bool {
        !self.recalls_from_cloud()
            && (self.attributes & (FILE_ATTRIBUTE_COMPRESSED | FILE_ATTRIBUTE_SPARSE_FILE) != 0
                || self.attributes & FILE_ATTRIBUTE_REPARSE_POINT != 0
                || (self.allocated == 0 && self.logical_size > 0))
    }
}

/// Reusable, correctly aligned buffer for directory listings.
pub struct ListBuffer(Vec<u64>);

impl ListBuffer {
    pub fn new() -> Self {
        Self(vec![0; BUFFER_BYTES / size_of::<u64>()])
    }
}

#[derive(Clone, Copy)]
enum Listing {
    /// Includes file ids. Not supported by every file system.
    WithIds,
    Basic,
}

/// Lists a directory without following it if it is a link. Stops early when
/// `cancelled` returns true. On error, `out` keeps what was read so far.
pub fn list_directory(
    path: &Path,
    buffer: &mut ListBuffer,
    out: &mut Vec<RawEntry>,
    cancelled: impl Fn() -> bool,
) -> Result<(), u32> {
    let directory = open_directory(path)?;
    let mut listing = Listing::WithIds;
    let mut first_call = true;
    while !cancelled() {
        let class = match listing {
            Listing::WithIds => FileIdExtdDirectoryInfo,
            Listing::Basic => FileFullDirectoryInfo,
        };
        // SAFETY: the handle is open and the buffer is writable for the given size.
        let ok = unsafe {
            GetFileInformationByHandleEx(
                directory.as_raw_handle(),
                class,
                buffer.0.as_mut_ptr().cast(),
                BUFFER_BYTES as u32,
            )
        };
        if ok == 0 {
            match last_error() {
                ERROR_NO_MORE_FILES => return Ok(()),
                ERROR_INVALID_PARAMETER
                | ERROR_INVALID_FUNCTION
                | ERROR_INVALID_LEVEL
                | ERROR_NOT_SUPPORTED
                    if first_call && matches!(listing, Listing::WithIds) =>
                {
                    listing = Listing::Basic;
                    continue;
                }
                error => return Err(error),
            }
        }
        first_call = false;
        // SAFETY: the call above filled the buffer with entries of this class.
        unsafe { parse_entries(buffer.0.as_ptr().cast(), listing, out) };
    }
    Ok(())
}

/// Actual disk usage of a file, including compressed and sparse files.
pub fn size_on_disk(path: &Path) -> Option<u64> {
    let path = to_wide(path.as_os_str());
    let mut high = 0u32;
    // SAFETY: `path` is null-terminated and `high` outlives the call.
    let low = unsafe {
        SetLastError(ERROR_SUCCESS);
        GetCompressedFileSizeW(path.as_ptr(), &mut high)
    };
    if low == INVALID_FILE_SIZE && last_error() != ERROR_SUCCESS {
        return None;
    }
    Some(u64::from(high) << 32 | u64::from(low))
}

/// Roots of all local drives, including removable ones without a disk.
pub fn drive_roots() -> Vec<(PathBuf, DriveKind)> {
    // SAFETY: no preconditions.
    let mask = unsafe { GetLogicalDrives() };
    ('A'..='Z')
        .enumerate()
        .filter(|(bit, _)| mask & (1 << bit) != 0)
        .filter_map(|(_, letter)| {
            let root = PathBuf::from(format!(r"{letter}:\"));
            // SAFETY: the path is null-terminated.
            let kind = match unsafe { GetDriveTypeW(to_wide(root.as_os_str()).as_ptr()) } {
                DRIVE_FIXED => DriveKind::Fixed,
                DRIVE_REMOVABLE => DriveKind::Removable,
                _ => return None,
            };
            Some((root, kind))
        })
        .collect()
}

/// Total and free bytes of a drive, or `None` if it is not ready.
pub fn disk_space(root: &Path) -> Option<(u64, u64)> {
    let root = to_wide(root.as_os_str());
    let (mut total, mut free) = (0, 0);
    // SAFETY: the path is null-terminated and the outputs outlive the call.
    let ok = unsafe { GetDiskFreeSpaceExW(root.as_ptr(), null_mut(), &mut total, &mut free) };
    (ok != 0).then_some((total, free))
}

pub fn volume_label(root: &Path) -> Option<String> {
    let root = to_wide(root.as_os_str());
    let mut label = [0u16; 261];
    // SAFETY: the path is null-terminated and the buffer size is correct.
    let ok = unsafe {
        GetVolumeInformationW(
            root.as_ptr(),
            label.as_mut_ptr(),
            label.len() as u32,
            null_mut(),
            null_mut(),
            null_mut(),
            null_mut(),
            0,
        )
    };
    let length = label.iter().position(|c| *c == 0)?;
    (ok != 0).then(|| String::from_utf16_lossy(&label[..length]))
}

/// Folders of all registered Linux distributions, wherever they were moved to.
pub fn wsl_locations() -> Vec<PathBuf> {
    let path = to_wide(r"Software\Microsoft\Windows\CurrentVersion\Lxss".as_ref());
    let mut key: HKEY = null_mut();
    // SAFETY: the path is null-terminated and `key` outlives the call.
    if unsafe { RegOpenKeyExW(HKEY_CURRENT_USER, path.as_ptr(), 0, KEY_READ, &mut key) }
        != ERROR_SUCCESS
    {
        return Vec::new();
    }
    let value = to_wide("BasePath".as_ref());
    let mut locations = Vec::new();
    for index in 0.. {
        let mut name = [0u16; 256];
        let mut name_length = name.len() as u32;
        // SAFETY: the key is open and the buffer has the given length.
        let status = unsafe {
            RegEnumKeyExW(
                key,
                index,
                name.as_mut_ptr(),
                &mut name_length,
                null(),
                null_mut(),
                null_mut(),
                null_mut(),
            )
        };
        if status != ERROR_SUCCESS {
            break;
        }
        let mut data = [0u16; 1024];
        let mut bytes = size_of_val(&data) as u32;
        // SAFETY: both names are null-terminated and `bytes` is the buffer size.
        let status = unsafe {
            RegGetValueW(
                key,
                name.as_ptr(),
                value.as_ptr(),
                RRF_RT_REG_SZ,
                null_mut(),
                data.as_mut_ptr().cast(),
                &mut bytes,
            )
        };
        if status == ERROR_SUCCESS {
            locations.push(until_null(&data).into());
        }
    }
    // SAFETY: the key was opened above and is not used afterwards.
    unsafe { RegCloseKey(key) };
    locations
}

/// The Downloads folder, which users can move to another drive.
pub fn downloads_folder() -> Option<PathBuf> {
    let mut path: *mut u16 = null_mut();
    // SAFETY: on success Windows returns a null-terminated string that we free.
    unsafe {
        let status = SHGetKnownFolderPath(&FOLDERID_Downloads, 0, null_mut(), &mut path);
        let folder = (status == 0 && !path.is_null()).then(|| {
            let length = (0..).take_while(|i| *path.add(*i) != 0).count();
            OsString::from_wide(std::slice::from_raw_parts(path, length)).into()
        });
        CoTaskMemFree(path.cast());
        folder
    }
}

/// How many names a file has, counting those outside the scanned folder.
pub fn link_count(path: &Path) -> Option<u32> {
    let path = to_wide(path.as_os_str());
    // Asking for no access rights is enough here and never reads the content.
    // SAFETY: `path` is null-terminated and the handle is closed on drop.
    unsafe {
        let handle = CreateFileW(
            path.as_ptr(),
            0,
            FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
            null(),
            OPEN_EXISTING,
            FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT,
            null_mut(),
        );
        if handle == INVALID_HANDLE_VALUE {
            return None;
        }
        let handle = OwnedHandle::from_raw_handle(handle);
        let mut info = BY_HANDLE_FILE_INFORMATION::default();
        (GetFileInformationByHandle(handle.as_raw_handle(), &mut info) != 0)
            .then_some(info.nNumberOfLinks)
    }
}

/// Compares names the way Windows does: ordinal and case-insensitive.
pub fn eq_ignore_case(a: &OsStr, b: &OsStr) -> bool {
    let a: Vec<u16> = a.encode_wide().collect();
    let b: Vec<u16> = b.encode_wide().collect();
    // SAFETY: both pointers are valid for the lengths passed.
    a.len() == b.len()
        && unsafe {
            CompareStringOrdinal(a.as_ptr(), a.len() as i32, b.as_ptr(), b.len() as i32, 1)
        } == CSTR_EQUAL
}

fn open_directory(path: &Path) -> Result<OwnedHandle, u32> {
    let path = to_wide(path.as_os_str());
    // OPEN_REPARSE_POINT keeps us from being redirected if the directory is
    // replaced by a junction after its parent was listed.
    // SAFETY: `path` is null-terminated. The returned handle is owned by us.
    unsafe {
        let handle = CreateFileW(
            path.as_ptr(),
            FILE_LIST_DIRECTORY,
            FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
            null(),
            OPEN_EXISTING,
            FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT,
            null_mut(),
        );
        if handle == INVALID_HANDLE_VALUE {
            return Err(last_error());
        }
        Ok(OwnedHandle::from_raw_handle(handle))
    }
}

/// # Safety
/// `base` must point to a listing of the given kind, filled in by Windows.
unsafe fn parse_entries(base: *const u8, listing: Listing, out: &mut Vec<RawEntry>) {
    macro_rules! read_entry {
        ($ty:ty, $at:expr, $file_id:expr, $tag:expr) => {{
            let info = unsafe { $at.cast::<$ty>().read_unaligned() };
            let name = unsafe {
                std::slice::from_raw_parts(
                    $at.add(offset_of!($ty, FileName)).cast::<u16>(),
                    info.FileNameLength as usize / size_of::<u16>(),
                )
            };
            if name != [DOT] && name != [DOT, DOT] {
                out.push(RawEntry {
                    name: OsString::from_wide(name),
                    attributes: info.FileAttributes,
                    reparse_tag: $tag(&info),
                    file_id: $file_id(&info),
                    logical_size: info.EndOfFile.max(0) as u64,
                    allocated: info.AllocationSize.max(0) as u64,
                    created: info.CreationTime,
                    modified: info.LastWriteTime,
                });
            }
            info.NextEntryOffset as usize
        }};
    }
    const DOT: u16 = b'.' as u16;

    let mut at = base;
    loop {
        let next = match listing {
            Listing::WithIds => read_entry!(
                FILE_ID_EXTD_DIR_INFO,
                at,
                |i: &FILE_ID_EXTD_DIR_INFO| valid_id(u128::from_le_bytes(i.FileId.Identifier)),
                |i: &FILE_ID_EXTD_DIR_INFO| i.ReparsePointTag
            ),
            // For reparse points this class returns the tag in EaSize.
            Listing::Basic => read_entry!(
                FILE_FULL_DIR_INFO,
                at,
                |_: &FILE_FULL_DIR_INFO| None,
                |i: &FILE_FULL_DIR_INFO| i.EaSize
            ),
        };
        if next == 0 {
            return;
        }
        at = unsafe { at.add(next) };
    }
}

/// File systems without stable ids report all zeros or all ones.
fn valid_id(id: u128) -> Option<u128> {
    (id != 0 && id != u128::MAX && id != u128::from(u64::MAX)).then_some(id)
}

fn until_null(text: &[u16]) -> OsString {
    let length = text.iter().position(|c| *c == 0).unwrap_or(text.len());
    OsString::from_wide(&text[..length])
}

fn to_wide(text: &OsStr) -> Vec<u16> {
    text.encode_wide().chain([0]).collect()
}

fn last_error() -> u32 {
    // SAFETY: no preconditions.
    unsafe { GetLastError() }
}

#[cfg(test)]
mod tests {
    use super::*;

    const TAG_JUNCTION: u32 = 0xA000_0003;
    const TAG_SYMLINK: u32 = 0xA000_000C;
    const TAG_CLOUD: u32 = 0x9000_001A;
    const TAG_ONEDRIVE: u32 = 0x8000_0021;

    fn entry(attributes: u32, reparse_tag: u32) -> RawEntry {
        RawEntry {
            name: "x".into(),
            attributes,
            reparse_tag,
            file_id: None,
            logical_size: 4096,
            allocated: 0,
            created: 0,
            modified: 0,
        }
    }

    #[test]
    fn only_redirecting_reparse_points_are_links() {
        let is_link = |tag| entry(FILE_ATTRIBUTE_REPARSE_POINT, tag).is_link();
        assert!(is_link(TAG_JUNCTION));
        assert!(is_link(TAG_SYMLINK));
        assert!(!is_link(TAG_CLOUD));
        assert!(!is_link(TAG_ONEDRIVE));
        // EaSize is not a tag unless the reparse attribute is set.
        assert!(!entry(0, TAG_JUNCTION).is_link());
    }

    #[test]
    fn cloud_files_are_never_opened_for_their_size() {
        for flag in [
            FILE_ATTRIBUTE_RECALL_ON_DATA_ACCESS,
            FILE_ATTRIBUTE_RECALL_ON_OPEN,
            FILE_ATTRIBUTE_OFFLINE,
        ] {
            let file = entry(
                flag | FILE_ATTRIBUTE_SPARSE_FILE | FILE_ATTRIBUTE_REPARSE_POINT,
                TAG_CLOUD,
            );
            assert!(file.recalls_from_cloud());
            assert!(!file.needs_size_query());
        }
    }

    #[test]
    fn link_count_includes_every_name() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("a");
        std::fs::write(&file, "x").unwrap();
        assert_eq!(link_count(&file), Some(1));
        std::fs::hard_link(&file, dir.path().join("b")).unwrap();
        assert_eq!(link_count(&file), Some(2));
        assert_eq!(link_count(&dir.path().join("missing")), None);
    }

    #[test]
    fn names_compare_like_windows() {
        assert!(eq_ignore_case("ÇİZİM".as_ref(), "çİzİm".as_ref()));
        assert!(!eq_ignore_case("a".as_ref(), "ab".as_ref()));
    }
}
