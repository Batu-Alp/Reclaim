//! Read-only command line scanner: `cargo run --release --example scan -- <folder>`

use std::path::Path;
use std::process::ExitCode;
use std::time::{Instant, SystemTime, UNIX_EPOCH};

use reclaim_core::{
    CancelToken, EntryId, FileTree, KnownPaths, ProtectionMap, Query, ScanOptions, SkipReason,
    View, display_path, scan, suggestions,
};

const ROWS: usize = 15;

fn main() -> ExitCode {
    let mut args = std::env::args_os().skip(1);
    let Some(root) = args.next() else {
        eprintln!("usage: scan <folder> [excluded folder]...");
        return ExitCode::FAILURE;
    };
    let options = ScanOptions {
        excluded: args.map(Into::into).collect(),
    };

    let started = Instant::now();
    let result = scan(Path::new(&root), &options, &CancelToken::new(), |p| {
        eprint!(
            "\r{} files, {}        ",
            p.files,
            format_size(p.size_on_disk)
        );
    });
    eprintln!();
    let result = match result {
        Ok(result) => result,
        Err(error) => {
            eprintln!("{error}");
            return ExitCode::FAILURE;
        }
    };

    let tree = &result.tree;
    let total = tree.root();
    println!(
        "{} on disk ({} logical), {} files, {:.1} s",
        format_size(total.size_on_disk),
        format_size(total.logical_size),
        total.file_count,
        started.elapsed().as_secs_f64()
    );
    print_rows("Largest folders", tree, &largest(tree, View::Folders));
    print_rows("Largest files", tree, &largest(tree, View::Files));

    let known = KnownPaths::detect();
    let incomplete = result.skipped.iter().map(|(id, _)| *id).collect();
    let protection = ProtectionMap::new(tree, &incomplete, &known);
    let now = SystemTime::now().duration_since(UNIX_EPOCH).unwrap();
    println!("\nSuggestions");
    for s in suggestions(tree, &protection, &known, now.as_millis() as i64) {
        let size = format_size(s.bytes);
        println!(
            "  {size:>10}  {:?}: {:?} ({})",
            s.rule.group(),
            s.rule,
            s.items.len()
        );
    }

    if !result.skipped.is_empty() {
        println!("\nCould not be scanned: {}", result.skipped.len());
        for (id, reason) in result.skipped.iter().take(ROWS) {
            println!("  {}  {}", describe(*reason), display_path(&tree.path(*id)));
        }
    }
    ExitCode::SUCCESS
}

fn largest(tree: &FileTree, view: View) -> Vec<EntryId> {
    let mut ids = tree.query(&Query::new(view));
    ids.truncate(ROWS);
    ids
}

fn print_rows(title: &str, tree: &FileTree, ids: &[EntryId]) {
    println!("\n{title}");
    for id in ids {
        let size = format_size(tree.get(*id).size_on_disk);
        println!("  {size:>10}  {}", display_path(&tree.path(*id)));
    }
}

fn describe(reason: SkipReason) -> String {
    match reason {
        SkipReason::AccessDenied => "access denied".into(),
        SkipReason::CloudOnly => "cloud only".into(),
        SkipReason::Vanished => "no longer exists".into(),
        SkipReason::Os(code) => format!("Windows error {code}"),
    }
}

fn format_size(bytes: u64) -> String {
    const UNITS: [&str; 5] = ["B", "KB", "MB", "GB", "TB"];
    let mut value = bytes as f64;
    let mut unit = 0;
    while value >= 1024.0 && unit < UNITS.len() - 1 {
        value /= 1024.0;
        unit += 1;
    }
    if unit == 0 {
        format!("{bytes} B")
    } else {
        format!("{value:.1} {}", UNITS[unit])
    }
}
