//! Core logic of Reclaim. Windows only and independent of the UI.

#[cfg(not(windows))]
compile_error!("Reclaim only supports Windows");

mod category;
mod drives;
mod protection;
mod query;
mod scan;
mod suggestions;
mod tree;
mod win;

pub use category::Category;
pub use drives::{Drive, DriveKind, drive_of_root, drives};
pub use protection::{KnownPaths, Protection, ProtectionMap};
pub use query::{Filter, Query, Sort, SortKey, View};
pub use scan::{CancelToken, Progress, ScanError, ScanOptions, ScanResult, scan};
pub use suggestions::{Group, Item, Rule, Suggestion, WindowsSetting, suggestions};
pub use tree::{Entry, EntryId, EntryKind, FileTree, SkipReason, display_path};
