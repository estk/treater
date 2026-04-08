use ratatui::Frame;
use ratatui::layout::{Constraint, Layout, Rect};
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::Paragraph;

use crate::app::App;
use crate::model::entry::Level;
use crate::state::input::InputMode;

use super::level_color;

pub fn render_status_bar(frame: &mut Frame, area: Rect, app: &App) {
    let mut spans = Vec::new();

    // Mode indicator -- show STATS when in table view
    let in_table_mode = app
        .active_content_tab()
        .is_some_and(|t| matches!(t.view.mode, crate::state::view::ViewMode::Table));
    let mode_text = if in_table_mode {
        " STATS "
    } else {
        match &app.input_mode {
            InputMode::Normal => " NORMAL ",
            InputMode::Search { .. } => " SEARCH ",
            InputMode::Command { .. } => " COMMAND ",
            InputMode::FileBrowser(_) => " BROWSE ",
            InputMode::Help => " HELP ",
            InputMode::QueryEdit { .. } => " QUERY ",
        }
    };
    let mode_bg = if in_table_mode {
        Color::Magenta
    } else if matches!(app.input_mode, InputMode::QueryEdit { .. }) {
        Color::Yellow
    } else {
        Color::Cyan
    };
    spans.push(Span::styled(
        mode_text,
        Style::default()
            .fg(Color::Black)
            .bg(mode_bg)
            .add_modifier(Modifier::BOLD),
    ));

    spans.push(Span::raw(" "));

    // Active level filter indicators
    if let Some(tab) = app.active_content_tab() {
        let levels = [
            (Level::Trace, "T"),
            (Level::Debug, "D"),
            (Level::Info, "I"),
            (Level::Warn, "W"),
            (Level::Error, "E"),
        ];
        let level_set = tab.level_set();
        for (level, label) in levels {
            if level_set.contains(level) {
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
                        .add_modifier(Modifier::DIM),
                ));
            }
        }

        spans.push(Span::raw(" "));

        // Search text indicator
        if let Some(search) = tab.search_text() {
            spans.push(Span::styled(
                format!("/{search}/ "),
                Style::default().fg(Color::Yellow),
            ));
        }

        // Line count
        let filtered = tab.filtered_ids.len();
        let total = tab.store.iter().count();
        spans.push(Span::styled(
            format!("{filtered}/{total}"),
            Style::default().add_modifier(Modifier::DIM),
        ));

        spans.push(Span::raw(" "));

        // Per-level counts (highest severity first)
        let level_labels = [
            (Level::Error, "E"),
            (Level::Warn, "W"),
            (Level::Info, "I"),
            (Level::Debug, "D"),
            (Level::Trace, "T"),
        ];
        for (level, label) in level_labels {
            let count = tab.level_counts[level.index()];
            spans.push(Span::styled(
                format!("{label}:{count} "),
                Style::default()
                    .fg(level_color(level))
                    .add_modifier(Modifier::DIM),
            ));
        }

        // Tail mode indicator
        if tab.view.tail_mode {
            spans.push(Span::styled(
                "TAIL",
                Style::default()
                    .fg(Color::Black)
                    .bg(Color::Green)
                    .add_modifier(Modifier::BOLD),
            ));
            spans.push(Span::raw(" "));
        }

        // Position indicator
        if in_table_mode {
            if let Some(crate::query::QueryResult::Aggregate(ref table)) = tab.query_result {
                let rows = table.num_rows();
                let pos = tab.view.selected + 1;
                spans.push(Span::styled(
                    format!("{pos}/{rows} rows"),
                    Style::default().add_modifier(Modifier::DIM),
                ));
            }
        } else if !tab.filtered_ids.is_empty() {
            let pos = tab.view.selected + 1;
            let total_filtered = tab.filtered_ids.len();
            spans.push(Span::styled(
                format!("L{pos}/{total_filtered}"),
                Style::default().add_modifier(Modifier::DIM),
            ));
        }
    }

    // Search/command input display
    match &app.input_mode {
        InputMode::Search { input, cursor } => {
            spans.push(Span::raw(" "));
            spans.push(Span::styled(
                format!("/{input}"),
                Style::default().fg(Color::Yellow),
            ));
            // Show cursor position indicator
            let _ = cursor; // cursor rendered by terminal cursor positioning
        }
        InputMode::Command { input, cursor } => {
            spans.push(Span::raw(" "));
            spans.push(Span::styled(
                format!(":{input}"),
                Style::default().fg(Color::Cyan),
            ));
            let _ = cursor;
        }
        InputMode::Normal
        | InputMode::FileBrowser(_)
        | InputMode::Help
        | InputMode::QueryEdit { .. } => {}
    }

    // Build left and right lines for the status bar
    let left_line = Line::from(spans);

    // Show status message, live query error, or help hint
    let right_hint = if let Some(ref msg) = app.status_message {
        Span::styled(format!("{msg} "), Style::default().fg(Color::Red))
    } else if let InputMode::QueryEdit {
        error: Some(err), ..
    } = &app.input_mode
    {
        Span::styled(
            format!("query error: {} ", err.message),
            Style::default().fg(Color::Red),
        )
    } else if matches!(app.input_mode, InputMode::Normal) {
        Span::styled(
            "Press ? for help ",
            Style::default().add_modifier(Modifier::DIM),
        )
    } else {
        Span::raw("")
    };

    let left_width = area.width.saturating_sub(right_hint.width() as u16);
    let chunks =
        Layout::horizontal([Constraint::Length(left_width), Constraint::Min(0)]).split(area);

    frame.render_widget(Paragraph::new(left_line), chunks[0]);
    frame.render_widget(
        Paragraph::new(Line::from(right_hint)).alignment(ratatui::layout::Alignment::Right),
        chunks[1],
    );
}
