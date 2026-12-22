//! Core logic of Reclaim. Windows only and independent of the UI.

#[cfg(not(windows))]
compile_error!("Reclaim only supports Windows");

mod scan;
mod tree;
mod win;

pub use scan::{CancelToken, Progress, ScanError, ScanOptions, ScanResult, scan};
pub use tree::{Entry, EntryId, EntryKind, FileTree, SkipReason};
