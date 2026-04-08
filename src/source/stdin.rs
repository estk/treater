use tokio::io::{AsyncBufReadExt as _, BufReader};
use tokio::sync::mpsc;

use crate::parse;

use super::{SourceEvent, SourceId, next_source_id};

const BATCH_SIZE: usize = 100;
const FORMAT_DETECT_LINES: usize = 5;

/// Spawn a tokio task that reads stdin line-by-line, detects format, parses
/// entries, and sends them through the channel. Returns the SourceId immediately.
pub fn spawn_stdin_source(tx: mpsc::Sender<SourceEvent>) -> SourceId {
    let id = next_source_id();
    tokio::spawn(run_stdin_source(id, tx));
    id
}

async fn run_stdin_source(id: SourceId, tx: mpsc::Sender<SourceEvent>) {
    if let Err(e) = run_stdin_source_inner(id, &tx).await {
        let _ = tx.send(SourceEvent::Error(id, e.to_string())).await;
    }
    let _ = tx.send(SourceEvent::Closed(id)).await;
}

async fn run_stdin_source_inner(
    id: SourceId,
    tx: &mpsc::Sender<SourceEvent>,
) -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
    let stdin = tokio::io::stdin();
    let mut reader = BufReader::new(stdin);

    // Buffer initial lines for format detection
    let mut detect_buf: Vec<String> = Vec::with_capacity(FORMAT_DETECT_LINES);
    let mut line_buf = String::new();

    while detect_buf.len() < FORMAT_DETECT_LINES {
        line_buf.clear();
        let n = reader.read_line(&mut line_buf).await?;
        if n == 0 {
            break; // EOF
        }
        let trimmed = line_buf.trim_end_matches('\n').trim_end_matches('\r');
        detect_buf.push(trimmed.to_string());
    }

    if detect_buf.is_empty() {
        return Ok(());
    }

    let refs: Vec<&str> = detect_buf.iter().map(|s| s.as_str()).collect();
    let format = parse::detect_format(&refs).ok_or("could not detect log format from stdin")?;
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

    // Continue reading until EOF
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
        tx.send(SourceEvent::NewEntries(id, batch)).await?;
    }

    Ok(())
}
