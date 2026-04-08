use crossterm::event::EventStream;
use futures::StreamExt as _;
use tokio::sync::mpsc;

use crate::source::SourceEvent;

const TICK_INTERVAL: std::time::Duration = std::time::Duration::from_millis(200);

pub enum AppEvent {
    Terminal(crossterm::event::Event),
    Source(SourceEvent),
    Tick,
}

pub struct EventLoop {
    source_rx: mpsc::Receiver<SourceEvent>,
    terminal_stream: EventStream,
    tick_interval: tokio::time::Interval,
}

impl EventLoop {
    pub fn new(source_rx: mpsc::Receiver<SourceEvent>) -> Self {
        Self {
            source_rx,
            terminal_stream: EventStream::new(),
            tick_interval: tokio::time::interval(TICK_INTERVAL),
        }
    }

    /// Await the next event from any source: terminal input, a log source, or
    /// a periodic tick.
    pub async fn next(&mut self) -> AppEvent {
        tokio::select! {
            maybe_evt = self.terminal_stream.next() => {
                match maybe_evt {
                    Some(Ok(evt)) => AppEvent::Terminal(evt),
                    // Stream ended or errored; fall back to tick
                    _ => AppEvent::Tick,
                }
            }
            maybe_source = self.source_rx.recv() => {
                match maybe_source {
                    Some(source_evt) => AppEvent::Source(source_evt),
                    // All senders dropped; fall back to tick
                    None => AppEvent::Tick,
                }
            }
            _ = self.tick_interval.tick() => {
                AppEvent::Tick
            }
        }
    }
}
