use ratatui::Frame;
use ratatui::layout::Rect;
use ratatui::style::{Color, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::Paragraph;

pub fn render_command_bar(frame: &mut Frame, area: Rect, input: &str, cursor: usize) {
    let spans = vec![
        Span::styled(": ", Style::default().fg(Color::Cyan)),
        Span::styled(input, Style::default().fg(Color::Cyan)),
    ];
    let paragraph = Paragraph::new(Line::from(spans)).style(Style::default().bg(Color::DarkGray));
    frame.render_widget(paragraph, area);

    // Position the cursor after the ": " prefix (2 chars) plus the cursor offset in the input.
    let char_offset = input[..cursor].chars().count();
    let cursor_x = area.x + 2 + char_offset as u16;
    let cursor_y = area.y;
    frame.set_cursor_position((cursor_x, cursor_y));
}
