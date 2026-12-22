//! What was moved to the Recycle Bin, stored in a file on this computer.
//!
//! The file only grows, one JSON value per line. An item is written down before
//! it is moved, so it can be found even if the app stops in between.

use std::collections::HashMap;
use std::fs::{File, OpenOptions};
use std::io::{self, ErrorKind, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};

use reclaim_core::{LeftReason, Moved, is_on_drive, is_same_item};
use serde::{Deserialize, Serialize};

const FILE_NAME: &str = "history.jsonl";

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Item {
    pub path: PathBuf,
    /// Size on disk.
    pub bytes: u64,
    /// What emptying the bin frees. Less than `bytes` if data has other names.
    pub to_free: u64,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(
    rename_all = "camelCase",
    rename_all_fields = "camelCase",
    tag = "event"
)]
enum Event {
    Started {
        id: String,
        time: i64,
        item: Item,
    },
    Moved {
        id: String,
        recycled: PathBuf,
        /// As text, because JSON numbers are not that large.
        file_id: Option<String>,
    },
    Left {
        id: String,
        reason: LeftReason,
    },
}

/// Where a moved item is now.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Status {
    InBin,
    Restored,
    /// Neither here nor there, but not deleted either: it was restored and then
    /// moved, or its data has another name. Its space is not free.
    OnDrive,
    /// Deleted from the bin, so its space is free.
    Gone,
    /// Left in its place, see the reason.
    Left,
    /// The drive is not connected, or the app stopped before the end.
    Unknown,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Entry {
    time: i64,
    path: String,
    bytes: u64,
    status: Status,
    reason: Option<LeftReason>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct History {
    moved_bytes: u64,
    freed_bytes: u64,
    total: usize,
    /// Newest first, limited to the number that was asked for.
    entries: Vec<Entry>,
}

/// Adds one group of items to the history.
pub struct Log {
    file: File,
    time: i64,
    count: usize,
}

impl Log {
    pub fn open(folder: &Path, time: i64) -> io::Result<Self> {
        std::fs::create_dir_all(folder)?;
        let mut file = OpenOptions::new()
            .read(true)
            .append(true)
            .create(true)
            .open(folder.join(FILE_NAME))?;
        // An unfinished last line must not swallow the next one.
        if file.metadata()?.len() > 0 {
            file.seek(SeekFrom::End(-1))?;
            let mut last = [0];
            file.read_exact(&mut last)?;
            if last != *b"\n" {
                file.write_all(b"\n")?;
            }
        }
        Ok(Self {
            file,
            time,
            count: 0,
        })
    }

    /// Returns the id that the result has to refer to.
    pub fn start(&mut self, item: Item) -> io::Result<String> {
        self.count += 1;
        let id = format!("{}-{}", self.time, self.count);
        self.write(&Event::Started {
            id: id.clone(),
            time: self.time,
            item,
        })?;
        Ok(id)
    }

    pub fn finish(&mut self, id: String, result: &Result<Moved, LeftReason>) -> io::Result<()> {
        self.write(&match result {
            Ok(moved) => Event::Moved {
                id,
                recycled: moved.recycled.clone(),
                file_id: moved.file_id.map(|id| id.to_string()),
            },
            Err(reason) => Event::Left {
                id,
                reason: *reason,
            },
        })
    }

    fn write(&mut self, event: &Event) -> io::Result<()> {
        let mut line = serde_json::to_vec(event)?;
        line.push(b'\n');
        self.file.write_all(&line)?;
        self.file.sync_data()
    }
}

enum Outcome {
    Moved(PathBuf, Option<u128>),
    Left(LeftReason),
}

pub fn load(folder: &Path, limit: usize) -> io::Result<History> {
    let text = match std::fs::read(folder.join(FILE_NAME)) {
        Ok(bytes) => String::from_utf8_lossy(&bytes).into_owned(),
        Err(error) if error.kind() == ErrorKind::NotFound => String::new(),
        Err(error) => return Err(error),
    };
    let mut started = Vec::new();
    let mut outcomes = HashMap::new();
    // Damaged lines are left out, but stay in the file.
    for event in text.lines().filter_map(|l| serde_json::from_str(l).ok()) {
        match event {
            Event::Started { id, time, item } => started.push((id, time, item)),
            Event::Moved {
                id,
                recycled,
                file_id,
            } => {
                let file_id = file_id.and_then(|id| id.parse().ok());
                outcomes.insert(id, Outcome::Moved(recycled, file_id));
            }
            Event::Left { id, reason } => {
                outcomes.insert(id, Outcome::Left(reason));
            }
        }
    }

    let mut history = History {
        moved_bytes: 0,
        freed_bytes: 0,
        total: started.len(),
        entries: Vec::new(),
    };
    for (id, time, item) in started.into_iter().rev() {
        let (status, reason) = match outcomes.get(&id) {
            Some(Outcome::Moved(recycled, file_id)) => {
                history.moved_bytes += item.bytes;
                (status_of(&item.path, recycled, *file_id), None)
            }
            Some(Outcome::Left(reason)) => (Status::Left, Some(*reason)),
            None => (Status::Unknown, None),
        };
        if status == Status::Gone {
            history.freed_bytes += item.to_free;
        }
        if history.entries.len() < limit {
            history.entries.push(Entry {
                time,
                path: item.path.display().to_string(),
                bytes: item.bytes,
                status,
                reason,
            });
        }
    }
    Ok(history)
}

fn status_of(path: &Path, recycled: &Path, file_id: Option<u128>) -> Status {
    let is_missing = |path: &Path| match path.symlink_metadata() {
        Ok(_) => Some(false),
        Err(error) if error.kind() == ErrorKind::NotFound => Some(true),
        Err(_) => None,
    };
    // A missing record in the bin alone does not mean that the space is free.
    let is_on_drive = || is_on_drive(recycled.parent()?, file_id?);
    match is_missing(recycled) {
        Some(false) => Status::InBin,
        Some(true) if is_same_item(path, file_id) => Status::Restored,
        Some(true) => match is_on_drive() {
            Some(true) => Status::OnDrive,
            Some(false) => Status::Gone,
            None => Status::Unknown,
        },
        None => Status::Unknown,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use reclaim_core::file_id;
    use std::fs;
    use tempfile::TempDir;

    fn item(path: &Path, bytes: u64) -> Item {
        Item {
            path: path.to_owned(),
            bytes,
            to_free: bytes / 2,
        }
    }

    fn statuses(folder: &Path) -> Vec<Status> {
        let entries = load(folder, 100).unwrap().entries;
        entries.iter().map(|entry| entry.status).collect()
    }

    #[test]
    fn moved_and_freed_space_are_counted_separately() {
        let dir = TempDir::new().unwrap();
        let bin = dir.path().join("bin");
        fs::create_dir(&bin).unwrap();
        let mut log = Log::open(dir.path(), 5).unwrap();
        for (name, bytes) in [("a", 100), ("b", 40)] {
            fs::write(bin.join(name), "x").unwrap();
            let id = log.start(item(&dir.path().join(name), bytes)).unwrap();
            let moved = Moved {
                recycled: bin.join(name),
                file_id: file_id(&bin.join(name)),
            };
            log.finish(id, &Ok(moved)).unwrap();
        }
        let id = log.start(item(&dir.path().join("c"), 9)).unwrap();
        log.finish(id, &Err(LeftReason::InUse)).unwrap();

        let history = load(dir.path(), 100).unwrap();
        assert_eq!((history.moved_bytes, history.freed_bytes), (140, 0));
        assert_eq!(history.entries[0].reason, Some(LeftReason::InUse));
        // Someone empties the bin.
        fs::remove_file(bin.join("b")).unwrap();
        let history = load(dir.path(), 1).unwrap();
        assert_eq!((history.moved_bytes, history.freed_bytes), (140, 20));
        assert_eq!((history.total, history.entries.len()), (3, 1));
        assert_eq!(
            statuses(dir.path()),
            [Status::Left, Status::Gone, Status::InBin]
        );
        // The whole drive is missing, so nobody knows.
        fs::remove_dir_all(&bin).unwrap();
        assert_eq!(statuses(dir.path())[1], Status::Unknown);
    }

    #[test]
    fn restored_items_never_count_as_freed() {
        let dir = TempDir::new().unwrap();
        let bin = dir.path().join("bin");
        let original = dir.path().join("a");
        fs::create_dir(&bin).unwrap();
        fs::write(&original, "x").unwrap();
        let id_of_file = file_id(&original);
        let mut log = Log::open(dir.path(), 1).unwrap();
        let mut recycle = |name: &str| {
            let id = log.start(item(&original, 10)).unwrap();
            let recycled = bin.join(name);
            fs::rename(&original, &recycled).unwrap();
            let file_id = id_of_file;
            log.finish(id, &Ok(Moved { recycled, file_id })).unwrap();
        };
        let check = |expected: &[Status], freed: u64| {
            assert_eq!(statuses(dir.path()), expected);
            assert_eq!(load(dir.path(), 9).unwrap().freed_bytes, freed);
        };
        recycle("1");
        check(&[Status::InBin], 0);
        fs::rename(bin.join("1"), &original).unwrap();
        check(&[Status::Restored], 0);
        let renamed = dir.path().join("new name");
        fs::rename(&original, &renamed).unwrap();
        check(&[Status::OnDrive], 0);
        fs::rename(&renamed, &original).unwrap();
        recycle("2");
        check(&[Status::InBin, Status::OnDrive], 0);
        // A new file with the old name is not the restored one.
        fs::write(&original, "other").unwrap();
        check(&[Status::InBin, Status::OnDrive], 0);
    }

    #[test]
    fn unfinished_and_damaged_lines_do_not_hide_the_rest() {
        let dir = TempDir::new().unwrap();
        assert!(load(dir.path(), 10).unwrap().entries.is_empty());
        let mut log = Log::open(dir.path(), 1).unwrap();
        log.start(item(Path::new("a"), 1)).unwrap();
        log.file.write_all(b"{\"event\":\"mov").unwrap();
        let mut log = Log::open(dir.path(), 2).unwrap();
        let id = log.start(item(Path::new("b"), 1)).unwrap();
        log.finish(id, &Err(LeftReason::Os(5))).unwrap();
        assert_eq!(statuses(dir.path()), [Status::Left, Status::Unknown]);
    }
}
