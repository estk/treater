use ratatui::Frame;
use ratatui::layout::Rect;
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Borders, Paragraph, Wrap};

use crate::model::entry::LogEntry;

use super::level_color;

/// Render a detail pane showing all information about a log entry.
pub fn render_log_detail(frame: &mut Frame, area: Rect, entry: &LogEntry) {
    let mut lines: Vec<Line> = Vec::new();

    // Timestamp (full precision)
    if let Some(ts) = &entry.timestamp {
        lines.push(Line::from(vec![
            Span::styled("Timestamp: ", Style::default().add_modifier(Modifier::BOLD)),
            Span::raw(ts.to_rfc3339()),
        ]));
    }

    // Level (colored)
    lines.push(Line::from(vec![
        Span::styled("Level: ", Style::default().add_modifier(Modifier::BOLD)),
        Span::styled(
            format!("{}", entry.level),
            Style::default()
                .fg(level_color(entry.level))
                .add_modifier(Modifier::BOLD),
        ),
    ]));

    // Target
    if !entry.target.is_empty() {
        lines.push(Line::from(vec![
            Span::styled("Target: ", Style::default().add_modifier(Modifier::BOLD)),
            Span::raw(&entry.target),
        ]));
    }

    // Message (full text)
    lines.push(Line::from(vec![
        Span::styled("Message: ", Style::default().add_modifier(Modifier::BOLD)),
        Span::raw(&entry.message),
    ]));

    // Fields
    if !entry.fields.is_empty() {
        lines.push(Line::from(""));
        lines.push(Line::from(Span::styled(
            "Fields:",
            Style::default().add_modifier(Modifier::BOLD),
        )));
        for (key, value) in &entry.fields {
            lines.push(Line::from(vec![
                Span::raw("  "),
                Span::styled(
                    format!("{key}: "),
                    Style::default().add_modifier(Modifier::BOLD),
                ),
                Span::raw(format!("{value}")),
            ]));
        }
    }

    // Span context (hierarchical)
    if !entry.spans.is_empty() {
        lines.push(Line::from(""));
        lines.push(Line::from(Span::styled(
            "Spans:",
            Style::default().add_modifier(Modifier::BOLD),
        )));
        for (depth, span) in entry.spans.iter().enumerate() {
            let indent = "  ".repeat(depth + 1);
            lines.push(Line::from(Span::styled(
                format!("{indent}{}", span.name),
                Style::default().add_modifier(Modifier::BOLD),
            )));
            for (key, value) in &span.fields {
                let field_indent = "  ".repeat(depth + 2);
                lines.push(Line::from(vec![
                    Span::raw(field_indent),
                    Span::styled(
                        format!("{key}: "),
                        Style::default().add_modifier(Modifier::BOLD),
                    ),
                    Span::raw(format!("{value}")),
                ]));
            }
        }
    }

    // Source location
    if let Some(loc) = &entry.source_location {
        lines.push(Line::from(""));
        let loc_str = match loc.line {
            Some(line) => format!("at {}:{line}", loc.file),
            None => format!("at {}", loc.file),
        };
        lines.push(Line::from(vec![
            Span::styled("Source: ", Style::default().add_modifier(Modifier::BOLD)),
            Span::raw(loc_str),
        ]));
    }

    // Raw text (dimmed, at the bottom)
    lines.push(Line::from(""));
    lines.push(Line::from(Span::styled(
        "Raw:",
        Style::default().add_modifier(Modifier::BOLD),
    )));
    lines.push(Line::from(Span::styled(
        entry.raw.as_str(),
        Style::default().add_modifier(Modifier::DIM),
    )));

    let block = Block::default().borders(Borders::ALL).title(" Detail ");

    let paragraph = Paragraph::new(lines)
        .block(block)
        .wrap(Wrap { trim: false });

    frame.render_widget(paragraph, area);
}
