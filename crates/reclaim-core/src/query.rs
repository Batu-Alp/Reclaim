//! Filtering and sorting of scan results.

use std::cmp::Reverse;

use serde::{Deserialize, Serialize};

use crate::category::Category;
use crate::tree::{Entry, EntryId, EntryKind, FileTree};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", tag = "kind")]
pub enum View {
    /// Everything directly inside one folder.
    Children { parent: EntryId },
    /// All files. Hardlinked data appears once.
    Files,
    /// All folders except the scan root.
    Folders,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum SortKey {
    Size,
    Name,
    Modified,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Sort {
    pub key: SortKey,
    pub descending: bool,
}

/// Unset fields match everything. Times are milliseconds since 1970.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Filter {
    /// Matches files only.
    pub category: Option<Category>,
    pub min_size_on_disk: Option<u64>,
    pub modified_after: Option<i64>,
    pub modified_before: Option<i64>,
}

impl Filter {
    fn matches(&self, entry: &Entry) -> bool {
        self.min_size_on_disk
            .is_none_or(|min| entry.size_on_disk >= min)
            && self
                .modified_after
                .is_none_or(|time| entry.modified_unix_ms() >= time)
            && self
                .modified_before
                .is_none_or(|time| entry.modified_unix_ms() < time)
            && self
                .category
                .is_none_or(|c| entry.is_file() && Category::of(&entry.name) == c)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Query {
    pub view: View,
    pub filter: Filter,
    pub sort: Sort,
}

impl Query {
    /// Everything in `view`, largest first.
    pub fn new(view: View) -> Self {
        Self {
            view,
            filter: Filter::default(),
            sort: Sort {
                key: SortKey::Size,
                descending: true,
            },
        }
    }
}

impl FileTree {
    /// Ids of all matching entries in the requested order.
    pub fn query(&self, query: &Query) -> Vec<EntryId> {
        let matching = |(id, entry): (EntryId, &Entry)| query.filter.matches(entry).then_some(id);
        let mut ids: Vec<EntryId> = match query.view {
            View::Children { parent } => self.children(parent).filter_map(matching).collect(),
            View::Files => self
                .iter()
                .filter(|(_, e)| e.is_file() && !e.counted_elsewhere)
                .filter_map(matching)
                .collect(),
            View::Folders => self
                .iter()
                .filter(|(_, e)| e.kind == EntryKind::Directory && e.parent.is_some())
                .filter_map(matching)
                .collect(),
        };
        self.sort(&mut ids, query.sort);
        ids
    }

    /// The id breaks ties, so paging through results is stable.
    fn sort(&self, ids: &mut [EntryId], sort: Sort) {
        match (sort.key, sort.descending) {
            (SortKey::Size, false) => {
                ids.sort_unstable_by_key(|id| (self.get(*id).size_on_disk, *id))
            }
            (SortKey::Size, true) => {
                ids.sort_unstable_by_key(|id| (Reverse(self.get(*id).size_on_disk), *id));
            }
            (SortKey::Modified, false) => {
                ids.sort_unstable_by_key(|id| (self.get(*id).modified, *id))
            }
            (SortKey::Modified, true) => {
                ids.sort_unstable_by_key(|id| (Reverse(self.get(*id).modified), *id));
            }
            (SortKey::Name, descending) => {
                ids.sort_by_cached_key(|id| {
                    (self.get(*id).name.to_string_lossy().to_lowercase(), *id)
                });
                if descending {
                    ids.reverse();
                }
            }
        }
    }
}
