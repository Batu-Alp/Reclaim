//! Filter and sort tests on a scanned folder with known contents.

use std::fs::{self, File};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use reclaim_core::{
    CancelToken, Category, FileTree, Filter, Query, ScanOptions, Sort, SortKey, View, scan,
};
use tempfile::TempDir;

const DAY: Duration = Duration::from_secs(24 * 60 * 60);

/// name, size, age in days
const FILES: [(&str, usize, u32); 4] = [
    ("movie.mp4", 400_000, 400),
    ("Clip.MP4", 50_000, 2),
    ("notes.txt", 20_000, 100),
    ("archive.zip", 200_000, 10),
];

fn sample() -> (TempDir, FileTree) {
    let dir = TempDir::new_in(env!("CARGO_TARGET_TMPDIR")).unwrap();
    fs::create_dir(dir.path().join("empty")).unwrap();
    for (name, size, age) in FILES {
        let path = dir.path().join(name);
        fs::write(&path, vec![1; size]).unwrap();
        File::options()
            .write(true)
            .open(&path)
            .unwrap()
            .set_modified(SystemTime::now() - DAY * age)
            .unwrap();
    }
    let options = ScanOptions::default();
    let result = scan(dir.path(), &options, &CancelToken::new(), |_| {}).unwrap();
    (dir, result.tree)
}

fn names(tree: &FileTree, query: &Query) -> Vec<String> {
    tree.query(query)
        .iter()
        .map(|id| tree.get(*id).name.to_string_lossy().into_owned())
        .collect()
}

fn filtered(filter: Filter) -> Query {
    Query {
        filter,
        ..Query::new(View::Files)
    }
}

fn days_ago(days: u32) -> i64 {
    (SystemTime::now() - DAY * days)
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_millis() as i64
}

#[test]
fn filters_by_category_size_and_date() {
    let (_dir, tree) = sample();
    let category = Filter {
        category: Some(Category::Video),
        ..Filter::default()
    };
    let size = Filter {
        min_size_on_disk: Some(100_000),
        ..Filter::default()
    };
    let recent = Filter {
        modified_after: Some(days_ago(30)),
        ..Filter::default()
    };
    let old_video = Filter {
        modified_before: Some(days_ago(365)),
        ..category.clone()
    };

    assert_eq!(names(&tree, &filtered(category)), ["movie.mp4", "Clip.MP4"]);
    assert_eq!(names(&tree, &filtered(size)), ["movie.mp4", "archive.zip"]);
    assert_eq!(names(&tree, &filtered(recent)), ["archive.zip", "Clip.MP4"]);
    assert_eq!(names(&tree, &filtered(old_video)), ["movie.mp4"]);
}

#[test]
fn finds_part_of_a_name_in_any_case() {
    let dir = TempDir::new_in(env!("CARGO_TARGET_TMPDIR")).unwrap();
    for name in ["İstanbul.JPG", "ISPARTA.txt", "ılık.txt"] {
        fs::write(dir.path().join(name), name).unwrap();
    }
    let options = ScanOptions::default();
    let result = scan(dir.path(), &options, &CancelToken::new(), |_| {}).unwrap();
    let count = |name: &str| {
        let name = Some(name.to_owned());
        let filter = Filter {
            name,
            ..Filter::default()
        };
        result.tree.query(&filtered(filter)).len()
    };
    assert_eq!(count("istanbul.jpg"), 1);
    assert_eq!(count("İSTAN"), 1);
    assert_eq!(count("ısparta"), 1);
    assert_eq!(count("ILIK"), 1);
    assert_eq!(count(".TXT"), 2);
    assert_eq!(count("ankara"), 0);
}

#[test]
fn sorts_by_every_key() {
    let (_dir, tree) = sample();
    let sorted = |key, descending| {
        let sort = Sort { key, descending };
        let query = Query {
            sort,
            ..Query::new(View::Files)
        };
        names(&tree, &query)
    };
    let by_name = ["archive.zip", "Clip.MP4", "movie.mp4", "notes.txt"];
    let by_age = ["movie.mp4", "notes.txt", "archive.zip", "Clip.MP4"];
    let by_size = ["notes.txt", "Clip.MP4", "archive.zip", "movie.mp4"];
    for (key, expected) in [
        (SortKey::Name, by_name),
        (SortKey::Modified, by_age),
        (SortKey::Size, by_size),
    ] {
        assert_eq!(sorted(key, false), expected);
        let mut reversed = expected;
        reversed.reverse();
        assert_eq!(sorted(key, true), reversed);
    }
}

#[test]
fn views_select_the_right_entries() {
    let (_dir, tree) = sample();
    let count = |view| tree.query(&Query::new(view)).len();
    let parent = FileTree::ROOT;
    assert_eq!(count(View::Children { parent }), 5);
    assert_eq!(count(View::Files), 4);
    assert_eq!(count(View::Folders), 1);
}
