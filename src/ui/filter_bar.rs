use ratatui::Frame;
use ratatui::layout::Rect;
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::Paragraph;

use crate::query::dsl::DslError;
use crate::state::tab::TabState;

const QUERY_PREFIX: &str = "QUERY: ";

/// State passed from the app to render the query edit bar.
pub struct QueryEditState<'a> {
    pub input: &'a str,
    pub cursor: usize,
    pub error: Option<&'a DslError>,
}

pub fn render_filter_bar(
    frame: &mut Frame,
    area: Rect,
    tab: &TabState,
    edit_state: Option<QueryEditState<'_>>,
    query_error: Option<&str>,
) {
    let prefix = Span::styled(
        QUERY_PREFIX,
        Style::default()
            .fg(Color::Yellow)
            .add_modifier(Modifier::BOLD),
    );

    // Edit mode: render as an editable input bar with error line
    if let Some(state) = edit_state {
        let input = state.input;
        let cursor = state.cursor;

        // Row 0: the editable query, with error region underlined in red
        let input_spans = if let Some(err) = state.error {
            let offset = err.offset.min(input.len());
            vec![
                prefix,
                Span::styled(&input[..offset], Style::default().fg(Color::Yellow)),
                Span::styled(
                    &input[offset..],
                    Style::default()
                        .fg(Color::Red)
                        .add_modifier(Modifier::UNDERLINED),
                ),
            ]
        } else {
            vec![
                prefix,
                Span::styled(input, Style::default().fg(Color::Yellow)),
            ]
        };

        let paragraph =
            Paragraph::new(Line::from(input_spans)).style(Style::default().bg(Color::DarkGray));
        let row0 = Rect { height: 1, ..area };
        frame.render_widget(paragraph, row0);

        // Cursor positioning
        let prefix_len = QUERY_PREFIX.len() as u16;
        let char_offset = input[..cursor].chars().count() as u16;
        let cursor_x =
            (area.x + prefix_len + char_offset).min(area.x + area.width.saturating_sub(1));
        frame.set_cursor_position((cursor_x, area.y));

        // Row 1: error caret + message (always allocated in edit mode)
        if area.height >= 2
            && let Some(err) = state.error
        {
            render_error_line(frame, area, input, err.offset, &err.message);
        }
        return;
    }

    // Read-only mode: show the raw DSL string
    let query_str = tab.query.to_string();
    let spans = if query_str.is_empty() {
        vec![
            prefix,
            Span::styled(
                "(press e to edit)",
                Style::default()
                    .fg(Color::DarkGray)
                    .add_modifier(Modifier::DIM),
            ),
        ]
    } else {
        vec![
            prefix,
            Span::styled(query_str, Style::default().fg(Color::Cyan)),
        ]
    };

    let paragraph = Paragraph::new(Line::from(spans));
    let row0 = Rect { height: 1, ..area };
    frame.render_widget(paragraph, row0);

    // Row 1: persistent query error (shown even in read-only mode)
    if let Some(err_msg) = query_error
        && area.height >= 2
    {
        let error_spans = vec![
            Span::styled(
                "  ^ ",
                Style::default().fg(Color::Red).add_modifier(Modifier::BOLD),
            ),
            Span::styled(err_msg, Style::default().fg(Color::Red)),
        ];
        let error_line =
            Paragraph::new(Line::from(error_spans)).style(Style::default().bg(Color::DarkGray));
        let row1 = Rect {
            y: area.y + 1,
            height: 1,
            ..area
        };
        frame.render_widget(error_line, row1);
    }
}

/// Render the error caret line at row 1 of the given area.
fn render_error_line(frame: &mut Frame, area: Rect, input: &str, offset: usize, message: &str) {
    let offset = offset.min(input.len());
    let caret_col = QUERY_PREFIX.len() + input[..offset].chars().count();
    let padding = " ".repeat(caret_col);
    let error_spans = vec![
        Span::raw(padding),
        Span::styled(
            "^ ",
            Style::default().fg(Color::Red).add_modifier(Modifier::BOLD),
        ),
        Span::styled(message, Style::default().fg(Color::Red)),
    ];
    let error_line =
        Paragraph::new(Line::from(error_spans)).style(Style::default().bg(Color::DarkGray));
    let row1 = Rect {
        y: area.y + 1,
        height: 1,
        ..area
    };
    frame.render_widget(error_line, row1);
}
