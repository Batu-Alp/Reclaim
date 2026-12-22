//! Groups files by what they are, based on their extension.

use std::ffi::OsStr;
use std::path::Path;

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Category {
    Video,
    Image,
    Audio,
    Document,
    Archive,
    DiskImage,
    Program,
    Other,
}

impl Category {
    pub fn of(file_name: &OsStr) -> Self {
        let Some(extension) = Path::new(file_name).extension().and_then(OsStr::to_str) else {
            return Self::Other;
        };
        match extension.to_ascii_lowercase().as_str() {
            "mp4" | "mkv" | "avi" | "mov" | "wmv" | "webm" | "m4v" | "mpg" | "mpeg" | "flv" => {
                Self::Video
            }
            "jpg" | "jpeg" | "png" | "gif" | "bmp" | "tif" | "tiff" | "webp" | "heic" | "psd"
            | "raw" | "cr2" | "nef" | "arw" | "dng" | "svg" => Self::Image,
            "mp3" | "wav" | "flac" | "aac" | "ogg" | "m4a" | "wma" | "opus" => Self::Audio,
            "pdf" | "doc" | "docx" | "xls" | "xlsx" | "ppt" | "pptx" | "txt" | "md" | "csv"
            | "odt" | "ods" | "odp" | "rtf" | "epub" => Self::Document,
            "zip" | "rar" | "7z" | "tar" | "gz" | "tgz" | "bz2" | "xz" | "zst" | "cab" => {
                Self::Archive
            }
            "iso" | "img" | "vhd" | "vhdx" | "vmdk" | "vdi" | "wim" | "esd" => Self::DiskImage,
            "exe" | "msi" | "msix" | "appx" | "dll" | "sys" | "jar" | "apk" => Self::Program,
            _ => Self::Other,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn category_comes_from_the_last_extension() {
        let of = |name: &str| Category::of(name.as_ref());
        assert_eq!(of("Holiday.MP4"), Category::Video);
        assert_eq!(of("backup.tar.gz"), Category::Archive);
        assert_eq!(of("ext4.vhdx"), Category::DiskImage);
        assert_eq!(of("movie.mp4.part"), Category::Other);
        assert_eq!(of("no-extension"), Category::Other);
        assert_eq!(of(".zip"), Category::Other);
    }
}
