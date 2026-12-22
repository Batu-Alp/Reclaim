//! Thin wrappers around the Windows file APIs used by the scanner.

use std::ffi::{OsStr, OsString};
use std::mem::{offset_of, size_of};
use std::os::windows::ffi::{OsStrExt, OsStringExt};
use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
use std::path::{Path, PathBuf};
use std::ptr::{null, null_mut};

use windows_sys::Win32::Foundation::{
    ERROR_INVALID_FUNCTION, ERROR_INVALID_LEVEL, ERROR_INVALID_PARAMETER, ERROR_NO_MORE_FILES,
    ERROR_NOT_SUPPORTED, ERROR_SUCCESS, GetLastError, INVALID_HANDLE_VALUE, LocalFree,
    SetLastError,
};
use windows_sys::Win32::Globalization::{CSTR_EQUAL, CompareStringOrdinal};
use windows_sys::Win32::Security::Authorization::ConvertSidToStringSidW;
use windows_sys::Win32::Security::{GetTokenInformation, TOKEN_QUERY, TOKEN_USER, TokenUser};
use windows_sys::Win32::Storage::FileSystem::{
    BY_HANDLE_FILE_INFORMATION, CreateFileW, DELETE, ExtendedFileIdType, FILE_ATTRIBUTE_COMPRESSED,
    FILE_ATTRIBUTE_DIRECTORY, FILE_ATTRIBUTE_OFFLINE, FILE_ATTRIBUTE_RECALL_ON_DATA_ACCESS,
    FILE_ATTRIBUTE_RECALL_ON_OPEN, FILE_ATTRIBUTE_REPARSE_POINT, FILE_ATTRIBUTE_SPARSE_FILE,
    FILE_ATTRIBUTE_TAG_INFO, FILE_BASIC_INFO, FILE_FLAG_BACKUP_SEMANTICS, FILE_FLAG_OPEN_NO_RECALL,
    FILE_FLAG_OPEN_REPARSE_POINT, FILE_FULL_DIR_INFO, FILE_ID_128, FILE_ID_DESCRIPTOR,
    FILE_ID_DESCRIPTOR_0, FILE_ID_EXTD_DIR_INFO, FILE_ID_INFO, FILE_LIST_DIRECTORY,
    FILE_NAME_NORMALIZED, FILE_READ_ATTRIBUTES, FILE_RENAME_INFO, FILE_SHARE_DELETE,
    FILE_SHARE_READ, FILE_SHARE_WRITE, FILE_STANDARD_INFO, FileAttributeTagInfo, FileBasicInfo,
    FileFullDirectoryInfo, FileIdExtdDirectoryInfo, FileIdInfo, FileRenameInfo, FileStandardInfo,
    GetCompressedFileSizeW, GetDiskFreeSpaceExW, GetDriveTypeW, GetFileInformationByHandle,
    GetFileInformationByHandleEx, GetFinalPathNameByHandleW, GetLogicalDrives,
    GetVolumeInformationW, GetVolumeNameForVolumeMountPointW, GetVolumePathNameW,
    INVALID_FILE_SIZE, OPEN_EXISTING, OpenFileById, SetFileInformationByHandle,
};
use windows_sys::core::GUID;

use windows_sys::Win32::System::Com::CoTaskMemFree;
use windows_sys::Win32::System::Registry::{
    HKEY, HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE, KEY_READ, KEY_WOW64_32KEY, KEY_WOW64_64KEY,
    RRF_RT_REG_DWORD, RRF_RT_REG_SZ, RegCloseKey, RegEnumKeyExW, RegGetValueW, RegOpenKeyExW,
};
use windows_sys::Win32::System::Threading::{GetCurrentProcess, OpenProcessToken};
use windows_sys::Win32::UI::Shell::{
    FOLDERID_Desktop, FOLDERID_Documents, FOLDERID_Downloads, FOLDERID_Music, FOLDERID_Pictures,
    FOLDERID_Profile, FOLDERID_Videos, SHCNE_DELETE, SHCNF_PATHW, SHChangeNotify,
    SHGetKnownFolderPath, SHQUERYRBINFO, SHQueryRecycleBinW,
};

use crate::drives::DriveKind;

// Values returned by GetDriveTypeW.
const DRIVE_REMOVABLE: u32 = 2;
const DRIVE_FIXED: u32 = 3;

/// Set on tags that stand for another location: junctions, symlinks, mount points.
const REPARSE_TAG_NAME_SURROGATE: u32 = 0x2000_0000;

const RECALL_ATTRIBUTES: u32 =
    FILE_ATTRIBUTE_RECALL_ON_DATA_ACCESS | FILE_ATTRIBUTE_RECALL_ON_OPEN | FILE_ATTRIBUTE_OFFLINE;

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
        self.attributes & RECALL_ATTRIBUTES != 0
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
    let key = r"Software\Microsoft\Windows\CurrentVersion\Lxss";
    values_of_subkeys(HKEY_CURRENT_USER, key, 0, "BasePath")
}

/// Folders of installed programs, as far as their installers recorded them.
pub fn install_locations() -> Vec<PathBuf> {
    let key = r"Software\Microsoft\Windows\CurrentVersion\Uninstall";
    [
        (HKEY_LOCAL_MACHINE, KEY_WOW64_64KEY),
        (HKEY_LOCAL_MACHINE, KEY_WOW64_32KEY),
        (HKEY_CURRENT_USER, 0),
    ]
    .into_iter()
    .flat_map(|(root, view)| values_of_subkeys(root, key, view, "InstallLocation"))
    .collect()
}

/// Reads a path from every direct subkey that has one.
fn values_of_subkeys(root: HKEY, key: &str, view: u32, value: &str) -> Vec<PathBuf> {
    let (path, value) = (to_wide(key.as_ref()), to_wide(value.as_ref()));
    let mut key: HKEY = null_mut();
    // SAFETY: the path is null-terminated and `key` outlives the call.
    if unsafe { RegOpenKeyExW(root, path.as_ptr(), 0, KEY_READ | view, &mut key) } != ERROR_SUCCESS
    {
        return Vec::new();
    }
    let mut paths = Vec::new();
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
            let text = until_null(&data).to_string_lossy().into_owned();
            // Some installers write the path in quotes.
            let text = text.trim().trim_matches('"');
            if !text.is_empty() {
                paths.push(text.into());
            }
        }
    }
    // SAFETY: the key was opened above and is not used afterwards.
    unsafe { RegCloseKey(key) };
    paths
}

/// The Downloads folder, which users can move to another drive.
pub fn downloads_folder() -> Option<PathBuf> {
    known_folder(&FOLDERID_Downloads)
}

/// Desktop, Documents and similar folders, wherever they were moved to.
pub fn personal_folders() -> Vec<PathBuf> {
    [
        &FOLDERID_Desktop,
        &FOLDERID_Documents,
        &FOLDERID_Downloads,
        &FOLDERID_Music,
        &FOLDERID_Pictures,
        &FOLDERID_Videos,
        &FOLDERID_Profile,
    ]
    .into_iter()
    .filter_map(known_folder)
    .collect()
}

fn known_folder(id: &GUID) -> Option<PathBuf> {
    let mut path: *mut u16 = null_mut();
    // SAFETY: on success Windows returns a null-terminated string that we free.
    unsafe {
        let status = SHGetKnownFolderPath(id, 0, null_mut(), &mut path);
        let folder = (status == 0 && !path.is_null()).then(|| from_pointer(path).into());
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

/// What an open file or folder says about itself.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ItemInfo {
    pub path: PathBuf,
    attributes: u32,
    reparse_tag: u32,
    pub file_id: Option<u128>,
    pub logical_size: u64,
    pub created: i64,
    pub modified: i64,
}

impl ItemInfo {
    pub fn is_directory(&self) -> bool {
        self.attributes & FILE_ATTRIBUTE_DIRECTORY != 0
    }

    pub fn is_link(&self) -> bool {
        self.attributes & FILE_ATTRIBUTE_REPARSE_POINT != 0
            && self.reparse_tag & REPARSE_TAG_NAME_SURROGATE != 0
    }

    pub fn recalls_from_cloud(&self) -> bool {
        self.attributes & RECALL_ATTRIBUTES != 0
    }
}

/// Opens the item itself, not what it links to. Never reads its content.
/// `to_move` asks for the right to rename it.
pub fn open_item(path: &Path, to_move: bool) -> Result<OwnedHandle, u32> {
    let path = to_wide(path.as_os_str());
    let access = FILE_READ_ATTRIBUTES | if to_move { DELETE } else { 0 };
    // SAFETY: `path` is null-terminated. The returned handle is owned by us.
    unsafe {
        let handle = CreateFileW(
            path.as_ptr(),
            access,
            FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
            null(),
            OPEN_EXISTING,
            FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT | FILE_FLAG_OPEN_NO_RECALL,
            null_mut(),
        );
        if handle == INVALID_HANDLE_VALUE {
            return Err(last_error());
        }
        Ok(OwnedHandle::from_raw_handle(handle))
    }
}

/// Looks for an item by its id on the drive that `near` is on, wherever it is
/// now. `None` if Windows does not give a clear answer.
pub fn id_exists(near: &OwnedHandle, id: u128) -> Option<bool> {
    let descriptor = FILE_ID_DESCRIPTOR {
        dwSize: size_of::<FILE_ID_DESCRIPTOR>() as u32,
        Type: ExtendedFileIdType,
        Anonymous: FILE_ID_DESCRIPTOR_0 {
            ExtendedFileId: FILE_ID_128 {
                Identifier: id.to_le_bytes(),
            },
        },
    };
    // SAFETY: `near` is open and the descriptor matches its type. The returned
    // handle is owned by us.
    unsafe {
        let handle = OpenFileById(
            near.as_raw_handle(),
            &descriptor,
            FILE_READ_ATTRIBUTES,
            FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
            null(),
            FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT | FILE_FLAG_OPEN_NO_RECALL,
        );
        if handle != INVALID_HANDLE_VALUE {
            drop(OwnedHandle::from_raw_handle(handle));
            return Some(true);
        }
    }
    // NTFS reports an id that is no longer used as an invalid parameter.
    (last_error() == ERROR_INVALID_PARAMETER).then_some(false)
}

pub fn info(item: &OwnedHandle) -> Option<ItemInfo> {
    let handle = item.as_raw_handle();
    let mut basic = FILE_BASIC_INFO::default();
    let mut standard = FILE_STANDARD_INFO::default();
    let mut tag = FILE_ATTRIBUTE_TAG_INFO::default();
    let mut id = FILE_ID_INFO::default();
    let mut path = vec![0u16; 32_768];
    // SAFETY: the handle is open and every output has the size that is passed.
    unsafe {
        let read = |class, output: *mut core::ffi::c_void, size: usize| {
            GetFileInformationByHandleEx(handle, class, output, size as u32) != 0
        };
        let ok = read(FileBasicInfo, (&raw mut basic).cast(), size_of_val(&basic))
            && read(
                FileStandardInfo,
                (&raw mut standard).cast(),
                size_of_val(&standard),
            )
            && read(
                FileAttributeTagInfo,
                (&raw mut tag).cast(),
                size_of_val(&tag),
            );
        let has_id = read(FileIdInfo, (&raw mut id).cast(), size_of_val(&id));
        let length = GetFinalPathNameByHandleW(
            handle,
            path.as_mut_ptr(),
            path.len() as u32,
            FILE_NAME_NORMALIZED,
        ) as usize;
        if !ok || length == 0 || length >= path.len() {
            return None;
        }
        Some(ItemInfo {
            path: OsString::from_wide(&path[..length]).into(),
            attributes: basic.FileAttributes,
            reparse_tag: tag.ReparseTag,
            file_id: has_id
                .then(|| valid_id(u128::from_le_bytes(id.FileId.Identifier)))
                .flatten(),
            logical_size: standard.EndOfFile.max(0) as u64,
            created: basic.CreationTime,
            modified: basic.LastWriteTime,
        })
    }
}

/// Moves an open item to a new path on the same drive. Never copies, and fails
/// if something is already there. `target` must be a full path starting with `\\?\`.
pub fn rename_open(item: &OwnedHandle, target: &Path) -> Result<(), u32> {
    let name: Vec<u16> = target.as_os_str().encode_wide().collect();
    let name_at = offset_of!(FILE_RENAME_INFO, FileName);
    let size = name_at + (name.len() + 1) * size_of::<u16>();
    // u64 gives the alignment that the structure needs.
    let mut buffer = vec![0u64; size.max(size_of::<FILE_RENAME_INFO>()).div_ceil(8)];
    // SAFETY: the buffer is zeroed, aligned and large enough for the structure
    // with the whole name. Zero in the other fields means "do not replace".
    let ok = unsafe {
        let info = buffer.as_mut_ptr().cast::<FILE_RENAME_INFO>();
        (*info).FileNameLength = (name.len() * size_of::<u16>()) as u32;
        let to = info.cast::<u8>().add(name_at).cast::<u16>();
        std::ptr::copy_nonoverlapping(name.as_ptr(), to, name.len());
        SetFileInformationByHandle(
            item.as_raw_handle(),
            FileRenameInfo,
            info.cast(),
            size as u32,
        )
    };
    if ok == 0 { Err(last_error()) } else { Ok(()) }
}

/// Root of the drive or mounted volume that holds `path`.
pub fn volume_root(path: &Path) -> Option<PathBuf> {
    let path = to_wide(path.as_os_str());
    let mut root = [0u16; 1024];
    // SAFETY: the path is null-terminated and the buffer size is correct.
    let ok = unsafe { GetVolumePathNameW(path.as_ptr(), root.as_mut_ptr(), root.len() as u32) };
    let root = PathBuf::from(until_null(&root));
    (ok != 0).then_some(())?;
    // The short form stops at 260 characters.
    let shown = crate::tree::display_path(&root);
    Some(PathBuf::from(format!(r"\\?\{shown}")))
}

/// Id of a volume as used in the registry, such as `{0000…}`.
pub fn volume_guid(root: &Path) -> Option<String> {
    let root = to_wide(crate::tree::display_path(root).as_ref());
    let mut name = [0u16; 64];
    // SAFETY: the path is null-terminated and the buffer size is correct.
    let ok = unsafe {
        GetVolumeNameForVolumeMountPointW(root.as_ptr(), name.as_mut_ptr(), name.len() as u32)
    };
    let name = String::from_utf16_lossy(&name);
    (ok != 0).then_some(())?;
    Some(name.get(name.find('{')?..=name.find('}')?)?.to_owned())
}

pub fn file_system(root: &Path) -> Option<String> {
    let root = to_wide(root.as_os_str());
    let mut name = [0u16; 64];
    // SAFETY: the path is null-terminated and the buffer size is correct.
    let ok = unsafe {
        GetVolumeInformationW(
            root.as_ptr(),
            null_mut(),
            0,
            null_mut(),
            null_mut(),
            null_mut(),
            name.as_mut_ptr(),
            name.len() as u32,
        )
    };
    (ok != 0).then(|| until_null(&name).to_string_lossy().into_owned())
}

/// Bytes in the current user's Recycle Bin on one drive.
pub fn recycle_bin_size(root: &Path) -> Option<u64> {
    let root = to_wide(crate::tree::display_path(root).as_ref());
    let mut info = SHQUERYRBINFO {
        cbSize: size_of::<SHQUERYRBINFO>() as u32,
        ..Default::default()
    };
    // SAFETY: the path is null-terminated and `info` has its size set.
    let status = unsafe { SHQueryRecycleBinW(root.as_ptr(), &mut info) };
    let size = info.i64Size;
    (status == 0).then(|| u64::try_from(size).ok()).flatten()
}

/// Lets open File Explorer windows update.
pub fn notify_moved(path: &OsStr) {
    let path = to_wide(path);
    // SAFETY: the path is null-terminated, as SHCNF_PATHW requires.
    unsafe {
        SHChangeNotify(
            SHCNE_DELETE as i32,
            SHCNF_PATHW,
            path.as_ptr().cast(),
            null(),
        );
    }
}

/// Security id of the current user, which names their folder in the bin.
pub fn user_sid() -> Option<String> {
    let mut token = null_mut();
    // SAFETY: outputs outlive the calls, and handle and string are released.
    unsafe {
        if OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token) == 0 {
            return None;
        }
        let token = OwnedHandle::from_raw_handle(token);
        let mut buffer = [0u64; 32];
        let mut length = 0;
        let ok = GetTokenInformation(
            token.as_raw_handle(),
            TokenUser,
            buffer.as_mut_ptr().cast(),
            size_of_val(&buffer) as u32,
            &mut length,
        );
        let mut text: *mut u16 = null_mut();
        let user = buffer.as_ptr().cast::<TOKEN_USER>();
        if ok == 0 || ConvertSidToStringSidW((*user).User.Sid, &mut text) == 0 {
            return None;
        }
        let sid = from_pointer(text).to_string_lossy().into_owned();
        LocalFree(text.cast());
        Some(sid)
    }
}

pub fn registry_number(root: HKEY, key: &str, value: &str) -> Option<u32> {
    let (key, value) = (to_wide(key.as_ref()), to_wide(value.as_ref()));
    let mut number = 0u32;
    let mut size = size_of::<u32>() as u32;
    // SAFETY: the names are null-terminated and `size` matches the output.
    let status = unsafe {
        RegGetValueW(
            root,
            key.as_ptr(),
            value.as_ptr(),
            RRF_RT_REG_DWORD,
            null_mut(),
            (&raw mut number).cast(),
            &mut size,
        )
    };
    (status == ERROR_SUCCESS).then_some(number)
}

/// # Safety
/// `text` must point to a null-terminated string.
unsafe fn from_pointer(text: *const u16) -> OsString {
    unsafe {
        let length = (0..).take_while(|i| *text.add(*i) != 0).count();
        OsString::from_wide(std::slice::from_raw_parts(text, length))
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
