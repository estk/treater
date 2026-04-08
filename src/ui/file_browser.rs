use ratatui::Frame;
use ratatui::layout::{Constraint, Layout, Rect};
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Borders, Clear, List, ListItem};

use crate::source::browser::FileBrowserState;

/// Render the file browser as a centered overlay popup.
pub fn render_file_browser(frame: &mut Frame, area: Rect, state: &FileBrowserState) {
    let popup_area = centered_rect(60, 70, area);

    // Clear the area behind the popup
    frame.render_widget(Clear, popup_area);

    let title = format!(" {} ", state.current_dir.display());
    let block = Block::default()
        .borders(Borders::ALL)
        .title(title)
        .style(Style::default().bg(Color::Black));

    let visible_height = popup_area.height.saturating_sub(2) as usize;
    let total = state.entries.len();
    let start = state.scroll_offset;
    let end = (start + visible_height).min(total);

    let items: Vec<ListItem> = if total == 0 {
        vec![ListItem::new(Line::from(Span::styled(
            "(empty directory)",
            Style::default().add_modifier(Modifier::DIM),
        )))]
    } else {
        (start..end)
            .map(|i| {
                let entry = &state.entries[i];
                let icon = if entry.is_dir { "\u{1F4C1} " } else { "  " };
                let name_style = if entry.is_dir {
                    Style::default()
                        .fg(Color::Cyan)
                        .add_modifier(Modifier::BOLD)
                } else {
                    Style::default()
                };

                let line = Line::from(vec![Span::raw(icon), Span::styled(&entry.name, name_style)]);

                let item_style = if i == state.selected {
                    Style::default()
                        .bg(Color::DarkGray)
                        .add_modifier(Modifier::BOLD)
                } else {
                    Style::default()
                };

                ListItem::new(line).style(item_style)
            })
            .collect()
    };

    // Hint line at the bottom of the popup
    let inner = block.inner(popup_area);
    let list = List::new(items).block(block);
    frame.render_widget(list, popup_area);

    // Render hint below the list if there's room
    if inner.height > 1 {
        let hint_area = Rect {
            x: inner.x,
            y: inner.y + inner.height.saturating_sub(1),
            width: inner.width,
            height: 1,
        };
        let hint = Line::from(vec![
            Span::styled("Enter", Style::default().add_modifier(Modifier::BOLD)),
            Span::raw(": select  "),
            Span::styled("l/→", Style::default().add_modifier(Modifier::BOLD)),
            Span::raw(": into dir  "),
            Span::styled("h/←", Style::default().add_modifier(Modifier::BOLD)),
            Span::raw(": parent  "),
            Span::styled("Esc", Style::default().add_modifier(Modifier::BOLD)),
            Span::raw(": close"),
        ]);
        frame.render_widget(
            ratatui::widgets::Paragraph::new(hint)
                .style(Style::default().add_modifier(Modifier::DIM)),
            hint_area,
        );
    }
}

/// Create a centered rectangle of the given percentage width and height.
fn centered_rect(percent_x: u16, percent_y: u16, area: Rect) -> Rect {
    let vertical = Layout::vertical([
        Constraint::Percentage((100 - percent_y) / 2),
        Constraint::Percentage(percent_y),
        Constraint::Percentage((100 - percent_y) / 2),
    ])
    .split(area);

    Layout::horizontal([
        Constraint::Percentage((100 - percent_x) / 2),
        Constraint::Percentage(percent_x),
        Constraint::Percentage((100 - percent_x) / 2),
    ])
    .split(vertical[1])[1]
}
