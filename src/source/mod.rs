pub mod browser;
pub mod dir;
pub mod file;
pub mod stdin;

use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

use crate::model::entry::LogEntry;

pub type SourceId = u64;

pub enum SourceEvent {
    /// New parsed log entries from a source.
    NewEntries(SourceId, Vec<LogEntry>),
    /// A source encountered an error.
    Error(SourceId, String),
    /// A source has finished (EOF on file, stdin closed).
    Closed(SourceId),
    /// A directory watcher found a new file. Contains the dir's SourceId, the new file's SourceId, and the path.
    NewFile {
        dir_source_id: SourceId,
        file_source_id: SourceId,
        path: PathBuf,
    },
}

static NEXT_SOURCE_ID: AtomicU64 = AtomicU64::new(1);

pub fn next_source_id() -> SourceId {
    NEXT_SOURCE_ID.fetch_add(1, Ordering::Relaxed)
}
