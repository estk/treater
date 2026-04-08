use ratatui::Frame;
use ratatui::layout::Rect;
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Borders, List, ListItem};

use crate::model::entry::LogEntry;
use crate::state::tab::TabState;
use crate::state::view::ViewState;

use super::level_color;

/// Format a single log entry into a styled Line.
fn format_entry(entry: &LogEntry) -> Line<'_> {
    let mut spans = Vec::new();

    // Timestamp
    if let Some(ts) = &entry.timestamp {
        spans.push(Span::styled(
            format!("{} ", ts.format("%H:%M:%S%.3f")),
            Style::default().add_modifier(Modifier::DIM),
        ));
    }

    // Level
    let level_str = format!("{:>5} ", entry.level);
    spans.push(Span::styled(
        level_str,
        Style::default()
            .fg(level_color(entry.level))
            .add_modifier(Modifier::BOLD),
    ));

    // Target
    if !entry.target.is_empty() {
        spans.push(Span::styled(
            format!("{}: ", entry.target),
            Style::default().add_modifier(Modifier::DIM),
        ));
    }

    // Message
    spans.push(Span::raw(&entry.message));

    // Fields
    if !entry.fields.is_empty() {
        let fields_str: String = entry
            .fields
            .iter()
            .map(|(k, v)| format!("{k}={v}"))
            .collect::<Vec<_>>()
            .join(", ");
        spans.push(Span::styled(
            format!(" {{{fields_str}}}"),
            Style::default().add_modifier(Modifier::DIM),
        ));
    }

    // Span context (dimmed, compact)
    if !entry.spans.is_empty() {
        let span_str: String = entry
            .spans
            .iter()
            .map(|s| s.name.as_str())
            .collect::<Vec<_>>()
            .join(":");
        spans.push(Span::styled(
            format!(" [{span_str}]"),
            Style::default()
                .fg(ratatui::style::Color::DarkGray)
                .add_modifier(Modifier::DIM),
        ));
    }

    Line::from(spans)
}

pub fn render_log_view(frame: &mut Frame, area: Rect, tab: &TabState, view: &ViewState) {
    let visible_height = area.height.saturating_sub(2) as usize; // account for block borders
    let total = tab.filtered_ids.len();

    let block = Block::default()
        .borders(Borders::ALL)
        .title(format!(" {} ", tab.label));

    if total == 0 {
        let empty = List::new(vec![ListItem::new(Line::from(Span::styled(
            "No log entries",
            Style::default().add_modifier(Modifier::DIM),
        )))])
        .block(block);
        frame.render_widget(empty, area);
        return;
    }

    // Determine the window of entries to display
    let start = view.scroll_offset;
    let end = (start + visible_height).min(total);

    let items: Vec<ListItem> = (start..end)
        .map(|i| {
            let entry = tab.visible_entry(i);
            let line = match entry {
                Some(e) => format_entry(e),
                None => Line::from(Span::raw("???")),
            };

            let style = if i == view.selected {
                Style::default()
                    .bg(ratatui::style::Color::DarkGray)
                    .add_modifier(Modifier::BOLD)
            } else {
                Style::default()
            };

            ListItem::new(line).style(style)
        })
        .collect();

    let list = List::new(items).block(block);
    frame.render_widget(list, area);
}
