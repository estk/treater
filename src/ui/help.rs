use ratatui::Frame;
use ratatui::layout::{Constraint, Layout, Rect};
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Borders, Clear, Paragraph};

/// Render the help overlay as a centered popup.
pub fn render_help(frame: &mut Frame, area: Rect) {
    let popup_area = centered_rect(80, 70, area);
    frame.render_widget(Clear, popup_area);

    let block = Block::default()
        .borders(Borders::ALL)
        .title(" Help ")
        .style(Style::default().bg(Color::Black));

    let key_style = Style::default()
        .fg(Color::Cyan)
        .add_modifier(Modifier::BOLD);
    let desc_style = Style::default().fg(Color::White);
    let header_style = Style::default()
        .fg(Color::Yellow)
        .add_modifier(Modifier::BOLD);

    let lines = vec![
        Line::from(Span::styled("Navigation", header_style)),
        help_line("j / ↓", "Scroll down", key_style, desc_style),
        help_line("k / ↑", "Scroll up", key_style, desc_style),
        help_line("Ctrl+d / PageDown", "Page down", key_style, desc_style),
        help_line("Ctrl+u / PageUp", "Page up", key_style, desc_style),
        help_line("g", "Go to top", key_style, desc_style),
        help_line("G", "Go to bottom", key_style, desc_style),
        Line::from(""),
        Line::from(Span::styled("Tabs", header_style)),
        help_line("Tab", "Next tab", key_style, desc_style),
        help_line("Shift+Tab", "Previous tab", key_style, desc_style),
        help_line("l", "Next sub-tab (directory)", key_style, desc_style),
        help_line("h", "Previous sub-tab (directory)", key_style, desc_style),
        Line::from(""),
        Line::from(Span::styled("Filtering", header_style)),
        help_line(
            "1-5",
            "Toggle TRACE/DEBUG/INFO/WARN/ERROR",
            key_style,
            desc_style,
        ),
        help_line("/", "Search", key_style, desc_style),
        help_line(
            ":filter <field> <op> <val>",
            "Field filter",
            key_style,
            desc_style,
        ),
        help_line(
            ":where <expr>",
            "Boolean filter (AND/OR/NOT)",
            key_style,
            desc_style,
        ),
        help_line(":clear", "Clear all filters", key_style, desc_style),
        help_line(":clear N", "Remove filter #N", key_style, desc_style),
        help_line(":clear search", "Clear search only", key_style, desc_style),
        help_line(
            ":clear levels",
            "Reset level filters",
            key_style,
            desc_style,
        ),
        Line::from(""),
        Line::from(Span::styled("Query Pipeline", header_style)),
        help_line(
            ":stats <func> [by <field>]",
            "Aggregate (count, avg, sum...)",
            key_style,
            desc_style,
        ),
        help_line(
            ":top [N] <field>",
            "Most common values",
            key_style,
            desc_style,
        ),
        help_line(
            ":rare [N] <field>",
            "Least common values",
            key_style,
            desc_style,
        ),
        help_line(
            ":sort [-]<field>",
            "Sort entries/results",
            key_style,
            desc_style,
        ),
        help_line(":dedup <field>", "Remove duplicates", key_style, desc_style),
        help_line(":back / Esc", "Exit table view", key_style, desc_style),
        Line::from(""),
        Line::from(Span::styled("View", header_style)),
        help_line("f", "Toggle tail (follow) mode", key_style, desc_style),
        help_line("Enter", "Toggle detail pane", key_style, desc_style),
        help_line("m", "Toggle log/span view mode", key_style, desc_style),
        help_line("o", "Open file browser", key_style, desc_style),
        help_line(
            "  Enter (browser)",
            "Select file/dir",
            key_style,
            desc_style,
        ),
        help_line(
            "  l/→ (browser)",
            "Navigate into dir",
            key_style,
            desc_style,
        ),
        Line::from(""),
        Line::from(Span::styled("General", header_style)),
        help_line("q / :q", "Quit", key_style, desc_style),
        help_line("?", "Toggle this help", key_style, desc_style),
    ];

    let paragraph = Paragraph::new(lines).block(block);
    frame.render_widget(paragraph, popup_area);
}

/// Build a two-column help line: key (padded) | description.
fn help_line<'a>(key: &'a str, desc: &'a str, key_style: Style, desc_style: Style) -> Line<'a> {
    Line::from(vec![
        Span::raw("  "),
        Span::styled(format!("{key:<28}"), key_style),
        Span::styled(desc, desc_style),
    ])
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
