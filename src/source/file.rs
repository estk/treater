use std::path::PathBuf;

use tokio::io::{AsyncBufReadExt as _, AsyncSeekExt as _, BufReader};
use tokio::sync::mpsc;

use crate::parse;
use crate::parse::LineParser;

use super::{SourceEvent, SourceId, next_source_id};

const BATCH_SIZE: usize = 100;
const TAIL_POLL_INTERVAL: std::time::Duration = std::time::Duration::from_millis(200);
const FORMAT_DETECT_LINES: usize = 5;

/// Spawn a tokio task that reads a file, parses log entries, and sends them
/// through the channel. After reaching EOF, polls for new content (tailing).
/// Returns the assigned SourceId immediately.
pub fn spawn_file_source(path: PathBuf, tx: mpsc::Sender<SourceEvent>) -> SourceId {
    let id = next_source_id();
    tokio::spawn(run_file_source(id, path, tx));
    id
}

async fn run_file_source(id: SourceId, path: PathBuf, tx: mpsc::Sender<SourceEvent>) {
    if let Err(e) = run_file_source_inner(id, &path, &tx).await {
        let _ = tx.send(SourceEvent::Error(id, e.to_string())).await;
    }
    let _ = tx.send(SourceEvent::Closed(id)).await;
}

async fn run_file_source_inner(
    id: SourceId,
    path: &PathBuf,
    tx: &mpsc::Sender<SourceEvent>,
) -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
    let file = tokio::fs::File::open(path).await?;
    let mut reader = BufReader::new(file);

    // Buffer initial lines for format detection
    let mut detect_buf: Vec<String> = Vec::with_capacity(FORMAT_DETECT_LINES);
    let mut line_buf = String::new();

    while detect_buf.len() < FORMAT_DETECT_LINES {
        line_buf.clear();
        let n = reader.read_line(&mut line_buf).await?;
        if n == 0 {
            break; // EOF before we got enough lines
        }
        let trimmed = line_buf.trim_end_matches('\n').trim_end_matches('\r');
        detect_buf.push(trimmed.to_string());
    }

    if detect_buf.is_empty() {
        return Ok(());
    }

    let refs: Vec<&str> = detect_buf.iter().map(|s| s.as_str()).collect();
    let format = parse::detect_format(&refs).ok_or("could not detect log format")?;
    let mut parser = parse::create_parser(format);

    // Parse the buffered lines
    let mut batch = Vec::with_capacity(BATCH_SIZE);
    for line in &detect_buf {
        let entries = parser.feed_line(line);
        batch.extend(entries);
        if batch.len() >= BATCH_SIZE {
            tx.send(SourceEvent::NewEntries(id, std::mem::take(&mut batch)))
                .await?;
        }
    }

    // Continue reading the rest of the file
    loop {
        line_buf.clear();
        let n = reader.read_line(&mut line_buf).await?;
        if n == 0 {
            break; // EOF
        }
        let trimmed = line_buf.trim_end_matches('\n').trim_end_matches('\r');
        let entries = parser.feed_line(trimmed);
        batch.extend(entries);
        if batch.len() >= BATCH_SIZE {
            tx.send(SourceEvent::NewEntries(id, std::mem::take(&mut batch)))
                .await?;
        }
    }

    // Flush parser and send remaining batch
    if let Some(entry) = parser.flush() {
        batch.push(entry);
    }
    if !batch.is_empty() {
        tx.send(SourceEvent::NewEntries(id, std::mem::take(&mut batch)))
            .await?;
    }

    // Record position for tailing
    let pos = reader.stream_position().await?;
    tail_file(id, path, tx, pos, parser).await
}

/// Periodically poll the file for new content appended after `pos`.
async fn tail_file(
    id: SourceId,
    path: &PathBuf,
    tx: &mpsc::Sender<SourceEvent>,
    mut pos: u64,
    mut parser: Box<dyn LineParser>,
) -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
    let mut interval = tokio::time::interval(TAIL_POLL_INTERVAL);

    loop {
        interval.tick().await;

        // Check if file still exists
        let metadata = match tokio::fs::metadata(path).await {
            Ok(m) => m,
            Err(_) => return Ok(()), // File deleted, we'll close
        };

        let file_len = metadata.len();
        if file_len <= pos {
            // File might have been truncated — reset if smaller
            if file_len < pos {
                pos = 0;
            }
            continue;
        }

        // Read new content
        let file = tokio::fs::File::open(path).await?;
        let mut reader = BufReader::new(file);
        reader.seek(std::io::SeekFrom::Start(pos)).await?;

        let mut batch = Vec::with_capacity(BATCH_SIZE);
        let mut line_buf = String::new();

        loop {
            line_buf.clear();
            let n = reader.read_line(&mut line_buf).await?;
            if n == 0 {
                break;
            }
            let trimmed = line_buf.trim_end_matches('\n').trim_end_matches('\r');
            let entries = parser.feed_line(trimmed);
            batch.extend(entries);
            if batch.len() >= BATCH_SIZE {
                tx.send(SourceEvent::NewEntries(id, std::mem::take(&mut batch)))
                    .await?;
            }
        }

        if let Some(entry) = parser.flush() {
            batch.push(entry);
        }
        if !batch.is_empty() {
            tx.send(SourceEvent::NewEntries(id, std::mem::take(&mut batch)))
                .await?;
        }

        pos = reader.stream_position().await?;
    }
}

#[cfg(test)]
mod tests {
    use std::io::Write as _;

    use tempfile::NamedTempFile;
    use tokio::sync::mpsc;

    use super::*;
    use crate::source::SourceEvent;

    #[tokio::test]
    async fn file_source_reads_entries() {
        let mut tmp = NamedTempFile::new().unwrap();
        writeln!(
            tmp,
            "2022-02-15T18:40:14.289898Z  INFO fmt: preparing to shave yaks number_of_yaks=3"
        )
        .unwrap();
        writeln!(
            tmp,
            "2022-02-15T18:40:14.289984Z  WARN fmt: could not shave yak yak=1"
        )
        .unwrap();
        tmp.flush().unwrap();

        let (tx, mut rx) = mpsc::channel(100);
        let _source_id = spawn_file_source(tmp.path().to_path_buf(), tx);

        // Collect entries with a timeout (the source enters tailing mode after
        // reading the file, so it won't send Closed while the file still exists)
        let mut total_entries = 0;
        while let Ok(Some(event)) =
            tokio::time::timeout(std::time::Duration::from_secs(2), rx.recv()).await
        {
            match event {
                SourceEvent::NewEntries(_, entries) => {
                    total_entries += entries.len();
                    // We expect 2 entries; stop collecting once we have them
                    if total_entries >= 2 {
                        break;
                    }
                }
                SourceEvent::Error(_, msg) => panic!("unexpected error: {msg}"),
                SourceEvent::Closed(_) => break,
                _ => {}
            }
        }
        assert_eq!(total_entries, 2);
    }

    #[tokio::test]
    async fn file_source_detects_appended_content() {
        let mut tmp = NamedTempFile::new().unwrap();
        writeln!(tmp, "2022-02-15T18:40:14.289898Z  INFO fmt: first line").unwrap();
        tmp.flush().unwrap();

        let (tx, mut rx) = mpsc::channel(100);
        let path = tmp.path().to_path_buf();
        let _source_id = spawn_file_source(path.clone(), tx);

        // Wait for initial entries
        let mut total_entries = 0;
        let event = tokio::time::timeout(std::time::Duration::from_secs(2), rx.recv())
            .await
            .unwrap()
            .unwrap();
        if let SourceEvent::NewEntries(_, entries) = event {
            total_entries += entries.len();
        }
        assert_eq!(total_entries, 1);

        // Append a new line to the file
        {
            let mut f = std::fs::OpenOptions::new()
                .append(true)
                .open(&path)
                .unwrap();
            writeln!(f, "2022-02-15T18:40:14.289984Z  WARN fmt: appended line").unwrap();
            f.flush().unwrap();
        }

        // Wait for the tail to pick it up
        let event = tokio::time::timeout(std::time::Duration::from_secs(2), rx.recv())
            .await
            .unwrap()
            .unwrap();
        if let SourceEvent::NewEntries(_, entries) = event {
            total_entries += entries.len();
        }
        assert_eq!(total_entries, 2);
    }
}
