//! Scanner tests on real files in a temporary folder inside `target`.

use std::fs::{self, File};
use std::os::windows::fs::OpenOptionsExt;
use std::os::windows::io::AsRawHandle;
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::ptr::{null, null_mut};

use reclaim_core::{
    CancelToken, Entry, EntryId, EntryKind, FileTree, Query, ScanError, ScanOptions, ScanResult,
    SkipReason, View, scan,
};
use tempfile::TempDir;
use windows_sys::Win32::Storage::FileSystem::{
    FILE_STANDARD_INFO, FileStandardInfo, GetCompressedFileSizeW, GetFileInformationByHandleEx,
};
use windows_sys::Win32::System::IO::DeviceIoControl;
use windows_sys::Win32::System::Ioctl::FSCTL_SET_SPARSE;

const MB: usize = 1024 * 1024;

fn temp_dir() -> TempDir {
    TempDir::new_in(env!("CARGO_TARGET_TMPDIR")).unwrap()
}

fn write(path: impl AsRef<Path>, size: usize) {
    fs::create_dir_all(path.as_ref().parent().unwrap()).unwrap();
    // Not compressible to nothing, but still repetitive enough to shrink.
    let data: Vec<u8> = (0..size).map(|i| (i / 64 % 251) as u8).collect();
    fs::write(path, data).unwrap();
}

fn scan_dir(root: &Path) -> ScanResult {
    scan(root, &ScanOptions::default(), &CancelToken::new(), |_| {}).unwrap()
}

fn find<'a>(tree: &'a FileTree, relative: &str) -> (EntryId, &'a Entry) {
    let path = tree.path(FileTree::ROOT).join(relative);
    tree.iter()
        .find(|(id, _)| tree.path(*id) == path)
        .unwrap_or_else(|| panic!("{relative} is not in the tree"))
}

/// Allocated size read from the open file, independent of directory listings.
fn allocated_size(path: &Path) -> u64 {
    let file = File::open(path).unwrap();
    let mut info = FILE_STANDARD_INFO::default();
    let ok = unsafe {
        GetFileInformationByHandleEx(
            file.as_raw_handle(),
            FileStandardInfo,
            (&raw mut info).cast(),
            size_of::<FILE_STANDARD_INFO>() as u32,
        )
    };
    assert_ne!(ok, 0);
    info.AllocationSize as u64
}

/// Reference value for compressed and sparse files. For ordinary files Windows
/// returns the logical size here, so use [`allocated_size`] for those.
fn compressed_size(path: &Path) -> u64 {
    use std::os::windows::ffi::OsStrExt;
    let wide: Vec<u16> = path.as_os_str().encode_wide().chain([0]).collect();
    let mut high = 0;
    let low = unsafe { GetCompressedFileSizeW(wide.as_ptr(), &mut high) };
    u64::from(high) << 32 | u64::from(low)
}

fn run(program: &str, args: &[&str], path: &Path) {
    let output = Command::new(program).args(args).arg(path).output().unwrap();
    assert!(output.status.success(), "{program} failed: {output:?}");
}

fn create_junction(link: &Path, target: &Path) {
    let output = Command::new("cmd")
        .raw_arg(format!(
            "/C mklink /J \"{}\" \"{}\"",
            link.display(),
            target.display()
        ))
        .output()
        .unwrap();
    assert!(output.status.success(), "mklink failed: {output:?}");
}

#[test]
fn directory_totals_add_up() {
    let dir = temp_dir();
    write(dir.path().join("a.bin"), 100_000);
    write(dir.path().join("sub/b.bin"), 200_000);
    write(dir.path().join("sub/deep/c.bin"), 300_000);
    write(dir.path().join("empty.txt"), 0);
    fs::create_dir(dir.path().join("empty")).unwrap();

    let result = scan_dir(dir.path());
    let tree = &result.tree;

    assert!(result.skipped.is_empty());
    assert_eq!(tree.root().logical_size, 600_000);
    assert_eq!(tree.root().file_count, 4);
    let (_, sub) = find(tree, "sub");
    assert_eq!((sub.logical_size, sub.file_count), (500_000, 2));
    assert_eq!(find(tree, "empty").1.size_on_disk, 0);
    let expected: u64 = ["a.bin", "sub/b.bin", "sub/deep/c.bin", "empty.txt"]
        .iter()
        .map(|f| allocated_size(&dir.path().join(f)))
        .sum();
    assert_eq!(tree.root().size_on_disk, expected);
}

#[test]
fn largest_items_come_first() {
    let dir = temp_dir();
    write(dir.path().join("small/s.bin"), 10_000);
    write(dir.path().join("big/b.bin"), 500_000);
    write(dir.path().join("medium.bin"), 100_000);

    let tree = scan_dir(dir.path()).tree;
    let names = |ids: Vec<EntryId>| -> Vec<String> {
        ids.iter()
            .map(|id| tree.get(*id).name.to_string_lossy().into_owned())
            .collect()
    };

    assert_eq!(
        names(tree.query(&Query::new(View::Files))),
        ["b.bin", "medium.bin", "s.bin"]
    );
    assert_eq!(
        names(tree.query(&Query::new(View::Folders))),
        ["big", "small"]
    );
}

#[test]
fn directories_with_many_files_are_read_completely() {
    let dir = temp_dir();
    let suffix = "x".repeat(100);
    for i in 0..1500 {
        File::create(dir.path().join(format!("{i}-{suffix}"))).unwrap();
    }
    assert_eq!(scan_dir(dir.path()).tree.root().file_count, 1500);
}

#[test]
fn hardlinks_are_counted_once() {
    let dir = temp_dir();
    write(dir.path().join("b/original.bin"), 200_000);
    fs::create_dir(dir.path().join("a")).unwrap();
    fs::hard_link(
        dir.path().join("b/original.bin"),
        dir.path().join("a/link.bin"),
    )
    .unwrap();

    for _ in 0..5 {
        let tree = scan_dir(dir.path()).tree;
        assert_eq!(tree.root().logical_size, 200_000);
        assert_eq!(
            tree.root().size_on_disk,
            allocated_size(&dir.path().join("b/original.bin"))
        );
        assert_eq!(tree.root().file_count, 2);
        assert_eq!(tree.query(&Query::new(View::Files)).len(), 1);
        // The same path is credited every time.
        assert!(!find(&tree, "a/link.bin").1.counted_elsewhere);
        assert!(find(&tree, "b/original.bin").1.counted_elsewhere);
    }
}

#[test]
fn sparse_files_report_allocated_space() {
    let dir = temp_dir();
    let path = dir.path().join("sparse.bin");
    let file = File::create(&path).unwrap();
    let mut returned = 0;
    let ok = unsafe {
        DeviceIoControl(
            file.as_raw_handle(),
            FSCTL_SET_SPARSE,
            null(),
            0,
            null_mut(),
            0,
            &mut returned,
            null_mut(),
        )
    };
    assert_ne!(ok, 0);
    file.set_len(50 * MB as u64).unwrap();
    drop(file);

    let tree = scan_dir(dir.path()).tree;
    let (_, sparse) = find(&tree, "sparse.bin");
    assert_eq!(sparse.logical_size, 50 * MB as u64);
    assert_eq!(sparse.size_on_disk, compressed_size(&path));
    assert!(sparse.size_on_disk < MB as u64);
}

#[test]
fn ntfs_compressed_files_report_allocated_space() {
    let dir = temp_dir();
    let path = dir.path().join("compressed.bin");
    write(&path, 4 * MB);
    run("compact", &["/C"], &path);
    assert!(compressed_size(&path) < 4 * MB as u64);

    let tree = scan_dir(dir.path()).tree;
    let (_, file) = find(&tree, "compressed.bin");
    assert_eq!(file.logical_size, 4 * MB as u64);
    assert_eq!(file.size_on_disk, compressed_size(&path));
}

/// Used by CompactOS. These files do not carry the "compressed" attribute.
#[test]
fn system_compressed_files_report_allocated_space() {
    let dir = temp_dir();
    let path = dir.path().join("wof.bin");
    write(&path, 4 * MB);
    run("compact", &["/C", "/EXE:XPRESS4K"], &path);
    assert!(compressed_size(&path) < 4 * MB as u64);

    let tree = scan_dir(dir.path()).tree;
    let (_, file) = find(&tree, "wof.bin");
    assert_eq!(file.logical_size, 4 * MB as u64);
    assert_eq!(file.size_on_disk, compressed_size(&path));
}

#[test]
fn junctions_are_listed_but_not_followed() {
    let dir = temp_dir();
    let outside = temp_dir();
    write(outside.path().join("outside.bin"), 300_000);
    write(dir.path().join("inside.bin"), 100_000);
    create_junction(&dir.path().join("loop"), dir.path());
    create_junction(&dir.path().join("away"), outside.path());

    let tree = scan_dir(dir.path()).tree;

    assert_eq!(tree.len(), 4);
    assert_eq!(tree.root().logical_size, 100_000);
    for name in ["loop", "away"] {
        let (id, entry) = find(&tree, name);
        assert_eq!(entry.kind, EntryKind::Link);
        assert_eq!(tree.children(id).count(), 0);
    }
}

#[test]
fn a_junction_can_be_chosen_as_root() {
    let dir = temp_dir();
    write(dir.path().join("target/file.bin"), 1000);
    let link = dir.path().join("link");
    create_junction(&link, &dir.path().join("target"));
    assert_eq!(scan_dir(&link).tree.root().logical_size, 1000);
}

/// Restores access on drop so the temporary folder can be removed.
struct DeniedDir(PathBuf);

impl DeniedDir {
    fn new(path: PathBuf) -> Self {
        let denied = Self(path);
        denied.icacls(&["/deny", "*S-1-1-0:(RD)"]);
        denied
    }

    fn icacls(&self, args: &[&str]) {
        let output = Command::new("icacls")
            .arg(&self.0)
            .args(args)
            .output()
            .unwrap();
        assert!(output.status.success(), "icacls failed: {output:?}");
    }
}

impl Drop for DeniedDir {
    fn drop(&mut self) {
        self.icacls(&["/remove:d", "*S-1-1-0"]);
    }
}

#[test]
fn unreadable_folders_are_reported() {
    let dir = temp_dir();
    write(dir.path().join("ok.bin"), 1000);
    write(dir.path().join("secret/hidden.bin"), 1000);
    let _denied = DeniedDir::new(dir.path().join("secret"));

    let result = scan_dir(dir.path());

    let (secret, _) = find(&result.tree, "secret");
    assert_eq!(result.skipped, [(secret, SkipReason::AccessDenied)]);
    assert_eq!(result.tree.root().logical_size, 1000);
}

#[test]
fn locked_files_are_still_measured() {
    let dir = temp_dir();
    let path = dir.path().join("locked.bin");
    write(&path, 100_000);
    let _lock = File::options()
        .read(true)
        .share_mode(0)
        .open(&path)
        .unwrap();
    assert_eq!(scan_dir(dir.path()).tree.root().logical_size, 100_000);
}

#[test]
fn excluded_folders_are_not_scanned() {
    let dir = temp_dir();
    write(dir.path().join("keep/a.bin"), 1000);
    write(dir.path().join("Skip/b.bin"), 1000);
    let options = ScanOptions {
        excluded: vec![dir.path().join("sKIP"), dir.path().join("missing")],
    };

    let tree = scan(dir.path(), &options, &CancelToken::new(), |_| {})
        .unwrap()
        .tree;

    assert_eq!(tree.root().logical_size, 1000);
    assert_eq!(find(&tree, "Skip").1.kind, EntryKind::Excluded);
}

#[test]
fn long_and_unicode_paths_work() {
    let dir = temp_dir();
    let mut path = dir.path().canonicalize().unwrap();
    for _ in 0..4 {
        path.push("ığüşöç-漢字-🧊".repeat(8));
    }
    path.push("file.bin");
    assert!(path.as_os_str().len() > 260);
    write(&path, 1000);

    let result = scan_dir(dir.path());
    assert!(result.skipped.is_empty());
    let file = result.tree.query(&Query::new(View::Files))[0];
    assert_eq!(result.tree.path(file), path);
}

#[test]
fn a_cancelled_scan_returns_no_result() {
    let dir = temp_dir();
    let cancel = CancelToken::new();
    cancel.cancel();
    let result = scan(dir.path(), &ScanOptions::default(), &cancel, |_| {});
    assert!(matches!(result, Err(ScanError::Cancelled)));
}

#[test]
fn invalid_roots_are_rejected() {
    let dir = temp_dir();
    write(dir.path().join("file.bin"), 10);
    for name in ["missing", "file.bin"] {
        let result = scan(
            &dir.path().join(name),
            &ScanOptions::default(),
            &CancelToken::new(),
            |_| {},
        );
        assert!(matches!(result, Err(ScanError::Root(_))), "{name}");
    }
}
