//! Picks what a treemap of one folder shows, so the UI never gets the whole tree.

use std::cmp::Reverse;
use std::collections::BinaryHeap;

use serde::Serialize;

use crate::category::Category;
use crate::tree::{Entry, EntryId, EntryKind, FileTree, display_path};

/// Items below this share of the folder would be too small to see.
const MIN_SHARE: u64 = 5_000;

/// What a node stands for. File categories are merged, because no more than a
/// few colours can be told apart when any two can be neighbours.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum MapKind {
    Folder,
    Media,
    Document,
    Archive,
    Program,
    Other,
    /// Several items of one folder that are too small to show.
    Rest,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MapNode {
    /// `None` for the rest of a folder.
    pub id: Option<EntryId>,
    /// Position of the folder it is in. The first node is its own parent.
    pub parent: usize,
    pub name: String,
    pub kind: MapKind,
    /// What it adds to its folder. Data counted elsewhere adds nothing.
    pub bytes: u64,
    /// Number of items in the rest of a folder.
    pub count: usize,
    pub moved: bool,
}

impl FileTree {
    /// The largest items inside `folder`, at most `limit` of them plus one rest
    /// for each folder. Every folder comes before its contents, and the contents
    /// of an opened folder always add up to its size.
    pub fn treemap(
        &self,
        folder: EntryId,
        limit: usize,
        was_moved: impl Fn(EntryId) -> bool,
    ) -> Vec<MapNode> {
        let to_node = |id: EntryId, parent: usize, bytes: u64| {
            let entry = self.get(id);
            MapNode {
                id: Some(id),
                parent,
                // Only the root has a path here.
                name: display_path(entry.name.as_ref().as_ref()),
                kind: kind_of(entry),
                bytes,
                count: 0,
                moved: was_moved(id),
            }
        };
        let total = self.get(folder).size_on_disk;
        let smallest = (total / MIN_SHARE).max(1);
        let mut nodes = vec![to_node(folder, 0, total)];
        let mut shown = 0;
        // The largest folder is opened first, so the limit cuts off small ones.
        let mut to_open = BinaryHeap::from([(total, Reverse(0))]);
        while let Some((_, Reverse(position))) = to_open.pop() {
            if shown >= limit {
                break;
            }
            let id = nodes[position].id.expect("only folders are opened");
            let mut inside: Vec<(u64, EntryId)> = self
                .children(id)
                .map(|(id, entry)| (entry.contribution().1, id))
                .filter(|(bytes, _)| *bytes > 0)
                .collect();
            inside.sort_unstable_by_key(|(bytes, id)| (Reverse(*bytes), *id));
            let large = inside.partition_point(|(bytes, _)| *bytes >= smallest);
            let (large, rest) = inside.split_at(large.min(limit - shown));
            for (bytes, id) in large {
                let node = to_node(*id, position, *bytes);
                if node.kind == MapKind::Folder && !node.moved {
                    to_open.push((*bytes, Reverse(nodes.len())));
                }
                nodes.push(node);
            }
            shown += large.len();
            if !rest.is_empty() {
                nodes.push(MapNode {
                    id: None,
                    parent: position,
                    name: String::new(),
                    kind: MapKind::Rest,
                    bytes: rest.iter().map(|(bytes, _)| bytes).sum(),
                    count: rest.len(),
                    moved: false,
                });
            }
        }
        nodes
    }
}

fn kind_of(entry: &Entry) -> MapKind {
    if entry.kind == EntryKind::Directory {
        return MapKind::Folder;
    }
    match Category::of(&entry.name) {
        Category::Video | Category::Image | Category::Audio => MapKind::Media,
        Category::Document => MapKind::Document,
        Category::Archive | Category::DiskImage => MapKind::Archive,
        Category::Program => MapKind::Program,
        Category::Other => MapKind::Other,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tree::fake::fake_tree;

    fn never(_: EntryId) -> bool {
        false
    }

    /// Every opened folder must be filled completely, or areas would be wrong.
    fn assert_adds_up(nodes: &[MapNode]) {
        for (position, node) in nodes.iter().enumerate() {
            let inside = nodes.iter().skip(1).filter(|n| n.parent == position);
            let inside: Vec<u64> = inside.map(|n| n.bytes).collect();
            if !inside.is_empty() {
                assert_eq!(inside.iter().sum::<u64>(), node.bytes, "{}", node.name);
            }
            assert!(position == 0 || node.parent < position);
        }
    }

    #[test]
    fn shows_nested_items_from_large_to_small() {
        let tree = fake_tree(
            r"C:\",
            &[
                (r"C:\a\film.mkv", 6_000),
                (r"C:\a\b\notes.pdf", 3_000),
                (r"C:\disk.iso", 900),
                (r"C:\tiny1", 1),
                (r"C:\tiny2", 1),
                (r"C:\empty", 0),
            ],
        );
        let nodes = tree.treemap(FileTree::ROOT, 100, never);
        assert_adds_up(&nodes);
        let shown: Vec<_> = nodes[1..]
            .iter()
            .map(|n| (n.name.as_str(), n.kind, n.bytes, n.count))
            .collect();
        assert_eq!(
            shown,
            [
                ("a", MapKind::Folder, 9_000, 0),
                ("disk.iso", MapKind::Archive, 900, 0),
                ("tiny1", MapKind::Other, 1, 0),
                ("tiny2", MapKind::Other, 1, 0),
                ("film.mkv", MapKind::Media, 6_000, 0),
                ("b", MapKind::Folder, 3_000, 0),
                ("notes.pdf", MapKind::Document, 3_000, 0),
            ]
        );
        // Any folder can be the start.
        let inside = tree.treemap(tree.child(0, "a").unwrap(), 100, never);
        assert_eq!((inside[0].bytes, inside.len()), (9_000, 4));
    }

    #[test]
    fn wide_folders_are_cut_off_but_still_add_up() {
        let paths: Vec<String> = (0..500)
            .map(|i| format!(r"C:\f{}\{i}.txt", i % 5))
            .collect();
        let files: Vec<(&str, u64)> = paths.iter().map(|p| (p.as_str(), 10)).collect();
        let tree = fake_tree(r"C:\", &files);
        let nodes = tree.treemap(FileTree::ROOT, 50, never);
        assert_adds_up(&nodes);
        assert_eq!(nodes.iter().skip(1).filter(|n| n.id.is_some()).count(), 50);
        let rest = nodes.iter().find(|n| n.kind == MapKind::Rest).unwrap();
        assert_eq!((rest.count, rest.bytes), (55, 550));

        // Things that are too small to see are merged even below the limit.
        let mut files = vec![(r"C:\large", 1_000_000)];
        files.extend(paths.iter().take(5).map(|p| (p.as_str(), 10)));
        let nodes = fake_tree(r"C:\", &files).treemap(FileTree::ROOT, 50, never);
        assert_eq!(nodes.len(), 3);
        assert_eq!(nodes[2].count, 5);
    }

    #[test]
    fn data_counted_elsewhere_takes_no_area() {
        let mut tree = fake_tree(r"C:\", &[(r"C:\a", 50), (r"C:\b", 0)]);
        let linked = tree.child(0, "b").unwrap() as usize;
        tree.entries[linked].size_on_disk = 50;
        tree.entries[linked].counted_elsewhere = true;
        let nodes = tree.treemap(FileTree::ROOT, 10, never);
        assert_adds_up(&nodes);
        assert_eq!(nodes.len(), 2);
    }

    #[test]
    fn moved_folders_are_marked_and_stay_closed() {
        let tree = fake_tree(r"C:\", &[(r"C:\a\x", 50), (r"C:\b", 20)]);
        let folder = tree.child(0, "a").unwrap();
        let nodes = tree.treemap(FileTree::ROOT, 10, |id| id == folder);
        assert_eq!(nodes.len(), 3);
        assert!(nodes[1].moved && !nodes[2].moved);
    }
}
