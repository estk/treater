use std::collections::HashSet;
use std::path::PathBuf;

use tokio::sync::mpsc;

use super::file::spawn_file_source;
use super::{SourceEvent, SourceId, next_source_id};

const DIR_POLL_INTERVAL: std::time::Duration = std::time::Duration::from_millis(500);

/// Spawn a directory-watching source. Lists all files in the directory,
/// spawns a file source for each, and polls for new files every 500ms.
///
/// Returns the directory's SourceId and a vec of (file_source_id, path) for
/// each initially-discovered file.
pub fn spawn_dir_source(
    dir: PathBuf,
    tx: mpsc::Sender<SourceEvent>,
) -> (SourceId, Vec<(SourceId, PathBuf)>) {
    let dir_id = next_source_id();

    let mut initial_files = Vec::new();
    let mut known_files = HashSet::new();

    if let Ok(entries) = std::fs::read_dir(&dir) {
        for entry in entries.flatten() {
            let path = entry.path();
            if path.is_file() {
                let file_id = spawn_file_source(path.clone(), tx.clone());
                known_files.insert(path.clone());
                initial_files.push((file_id, path));
            }
        }
    }

    // Sort initial files by path for deterministic ordering
    initial_files.sort_by(|a, b| a.1.cmp(&b.1));

    tokio::spawn(watch_dir(dir_id, dir, tx, known_files));

    (dir_id, initial_files)
}

async fn watch_dir(
    dir_id: SourceId,
    dir: PathBuf,
    tx: mpsc::Sender<SourceEvent>,
    mut known_files: HashSet<PathBuf>,
) {
    let mut interval = tokio::time::interval(DIR_POLL_INTERVAL);

    loop {
        interval.tick().await;

        let entries = match tokio::fs::read_dir(&dir).await {
            Ok(entries) => entries,
            Err(_) => {
                // Directory may have been removed; close the source
                let _ = tx.send(SourceEvent::Closed(dir_id)).await;
                return;
            }
        };

        let mut entries = entries;
        while let Ok(Some(entry)) = entries.next_entry().await {
            let path = entry.path();
            if path.is_file() && !known_files.contains(&path) {
                known_files.insert(path.clone());
                let file_id = spawn_file_source(path.clone(), tx.clone());
                let _ = tx
                    .send(SourceEvent::NewFile {
                        dir_source_id: dir_id,
                        file_source_id: file_id,
                        path,
                    })
                    .await;
            }
        }
    }
}
