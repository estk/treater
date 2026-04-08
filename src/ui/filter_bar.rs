use ratatui::Frame;
use ratatui::layout::Rect;
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::Paragraph;

use crate::filter::predicate::FilterPredicate as _;
use crate::model::entry::Level;
use crate::state::tab::TabState;

use super::level_color;

pub fn render_filter_bar(frame: &mut Frame, area: Rect, tab: &TabState) {
    let mut spans: Vec<Span> = Vec::new();

    spans.push(Span::styled(
        "FILTERS: ",
        Style::default()
            .fg(Color::White)
            .add_modifier(Modifier::BOLD),
    ));

    // Level filter indicators: T/D/I/W/E — dimmed when disabled
    let levels = [
        (Level::Trace, "T"),
        (Level::Debug, "D"),
        (Level::Info, "I"),
        (Level::Warn, "W"),
        (Level::Error, "E"),
    ];
    for (level, label) in levels {
        if tab.level_filter.is_enabled(level) {
            spans.push(Span::styled(
                label,
                Style::default()
                    .fg(level_color(level))
                    .add_modifier(Modifier::BOLD),
            ));
        } else {
            spans.push(Span::styled(
                label,
                Style::default()
                    .fg(Color::DarkGray)
                    .add_modifier(Modifier::DIM | Modifier::CROSSED_OUT),
            ));
        }
    }

    // Search text
    if let Some(ref search) = tab.search_text {
        spans.push(Span::raw(" "));
        spans.push(Span::styled(
            format!("/{search}/"),
            Style::default().fg(Color::Yellow),
        ));
    }

    // Field filters (numbered for :clear N)
    let mut filter_idx = 1;
    for ff in tab.field_filters.iter() {
        spans.push(Span::raw(" "));
        spans.push(Span::styled(
            format!("[{filter_idx}]"),
            Style::default()
                .fg(Color::DarkGray)
                .add_modifier(Modifier::DIM),
        ));
        spans.push(Span::styled(
            ff.description(),
            Style::default().fg(Color::Magenta),
        ));
        filter_idx += 1;
    }

    // Where expressions (numbered continuing from field_filters for :clear N)
    for w in tab.where_exprs.iter() {
        spans.push(Span::raw(" "));
        spans.push(Span::styled(
            format!("[{filter_idx}]"),
            Style::default()
                .fg(Color::DarkGray)
                .add_modifier(Modifier::DIM),
        ));
        spans.push(Span::styled(
            format!("where {}", w.description()),
            Style::default().fg(Color::Cyan),
        ));
        filter_idx += 1;
    }

    let paragraph = Paragraph::new(Line::from(spans));
    frame.render_widget(paragraph, area);
}
