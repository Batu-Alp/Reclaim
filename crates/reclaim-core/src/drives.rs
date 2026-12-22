//! Drives the user can scan.

use std::path::{Path, PathBuf};

use serde::Serialize;

use crate::tree::display_path;
use crate::win;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum DriveKind {
    Fixed,
    Removable,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Drive {
    /// Root path, such as `C:\`.
    pub path: PathBuf,
    /// Volume name. Empty if the user never set one.
    pub label: String,
    pub kind: DriveKind,
    pub total_bytes: u64,
    pub free_bytes: u64,
}

/// Local drives that are ready to use. Network drives are left out because
/// asking an unreachable one for its size can block for a long time.
pub fn drives() -> Vec<Drive> {
    win::drive_roots()
        .into_iter()
        .filter_map(|(path, kind)| {
            let (total_bytes, free_bytes) = win::disk_space(&path)?;
            Some(Drive {
                label: win::volume_label(&path).unwrap_or_default(),
                path,
                kind,
                total_bytes,
                free_bytes,
            })
        })
        .collect()
}

/// The drive whose root is exactly `path`, if any.
pub fn drive_of_root(path: &Path) -> Option<Drive> {
    let path = display_path(path);
    drives()
        .into_iter()
        .find(|drive| win::eq_ignore_case(drive.path.as_os_str(), path.as_ref()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_system_drive_is_listed_with_its_size() {
        let system = std::env::var("SystemDrive").unwrap() + r"\";
        let drive = drive_of_root(Path::new(&system)).expect("system drive is missing");
        assert_eq!(drive.kind, DriveKind::Fixed);
        assert!(drive.free_bytes < drive.total_bytes);
    }

    #[test]
    fn folders_are_not_drive_roots() {
        assert!(drive_of_root(&std::env::temp_dir()).is_none());
    }
}
