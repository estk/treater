use ratatui::Frame;
use ratatui::layout::{Constraint, Layout, Rect};
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Borders, Clear, Paragraph};

/// Render the help overlay as a centered popup with scroll support.
pub fn render_help(frame: &mut Frame, area: Rect, scroll_offset: usize) {
    let popup_area = centered_rect(80, 70, area);
    frame.render_widget(Clear, popup_area);

    let inner_height = popup_area.height.saturating_sub(2) as usize; // -2 for borders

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
        help_line("e", "Edit query bar (inline DSL)", key_style, desc_style),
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
        help_line(
            ":timechart [span=<dur>] <func>",
            "Time-bucketed aggregation",
            key_style,
            desc_style,
        ),
        help_line(
            ":rex \"<pattern>\"",
            "Extract fields via regex",
            key_style,
            desc_style,
        ),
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
        help_line(":q / :quit", "Quit", key_style, desc_style),
        help_line("?", "Toggle this help", key_style, desc_style),
        help_line("!", "Show last error/status message", key_style, desc_style),
        help_line(
            ":error",
            "Show last error/status message",
            key_style,
            desc_style,
        ),
        Line::from(""),
        Line::from(Span::styled("Unified Query DSL", header_style)),
        help_line(
            ":query <dsl>",
            "Replace all filters+pipeline",
            key_style,
            desc_style,
        ),
        help_line(
            "e",
            "Edit query bar (inline DSL edit)",
            key_style,
            desc_style,
        ),
        Line::from(""),
        Line::from(Span::styled("Query Syntax Reference", header_style)),
        help_line(
            "\"text\"",
            "Substring search on message",
            key_style,
            desc_style,
        ),
        help_line("/regex/", "Regex search on message", key_style, desc_style),
        help_line("level=ERROR", "Single level filter", key_style, desc_style),
        help_line(
            "level IN (WARN, ERROR)",
            "Multi-level filter",
            key_style,
            desc_style,
        ),
        help_line(
            "target~\"glob*\"",
            "Target glob include",
            key_style,
            desc_style,
        ),
        help_line(
            "target!~\"glob*\"",
            "Target glob exclude",
            key_style,
            desc_style,
        ),
        help_line("field == value", "Field comparison", key_style, desc_style),
        help_line(
            "field contains text",
            "Substring match on field",
            key_style,
            desc_style,
        ),
        help_line(
            "(a OR b) AND NOT c",
            "Boolean logic with parens",
            key_style,
            desc_style,
        ),
        Line::from(""),
        Line::from(Span::styled("Pipeline Stages (after |)", header_style)),
        help_line("| where <expr>", "Filter entries", key_style, desc_style),
        help_line(
            "| stats <func> [by <field>]",
            "Aggregate (count,avg,sum..)",
            key_style,
            desc_style,
        ),
        help_line(
            "| sort [-]<field>",
            "Sort entries/results",
            key_style,
            desc_style,
        ),
        help_line(
            "| dedup <field>",
            "Remove duplicates",
            key_style,
            desc_style,
        ),
        help_line(
            "| top [N] <field>",
            "Most common values",
            key_style,
            desc_style,
        ),
        help_line(
            "| rare [N] <field>",
            "Least common values",
            key_style,
            desc_style,
        ),
        help_line(
            "| timechart span=<dur> <func>",
            "Time-bucketed aggregation",
            key_style,
            desc_style,
        ),
        help_line(
            "| rex \"<pattern>\"",
            "Extract fields via regex",
            key_style,
            desc_style,
        ),
        Line::from(""),
        Line::from(Span::styled("Operators", header_style)),
        help_line(
            "==  !=  >  <  >=  <=  contains",
            "Comparison operators",
            key_style,
            desc_style,
        ),
        Line::from(""),
        Line::from(Span::styled("Examples", header_style)),
        Line::from(Span::styled(
            "  :query level IN (WARN, ERROR) \"timeout\"",
            desc_style,
        )),
        Line::from(Span::styled(
            "  :query \"conn\" | stats count by target",
            desc_style,
        )),
        Line::from(Span::styled(
            "  :query level=ERROR | where dur > 100 | sort -dur",
            desc_style,
        )),
        Line::from(""),
        Line::from(Span::styled(
            "Input Navigation (/, :, e modes)",
            header_style,
        )),
        help_line("← / →", "Move cursor", key_style, desc_style),
        help_line(
            "Opt+← / Opt+→",
            "Move cursor by word",
            key_style,
            desc_style,
        ),
        help_line("Home / End", "Jump to start / end", key_style, desc_style),
        help_line("Tab", "Complete keyword / cycle", key_style, desc_style),
        help_line(
            "↑ / ↓ (query edit)",
            "Browse query history",
            key_style,
            desc_style,
        ),
        Line::from(""),
        Line::from(Span::styled("Help Navigation", header_style)),
        help_line("j / k", "Scroll down / up", key_style, desc_style),
        help_line("Ctrl+d / Ctrl+u", "Page down / up", key_style, desc_style),
        help_line(
            "PageDown / PageUp",
            "Page down / up (large)",
            key_style,
            desc_style,
        ),
        help_line("g / G", "Top / Bottom", key_style, desc_style),
    ];

    let total_lines = lines.len();
    let max_scroll = total_lines.saturating_sub(inner_height);
    let effective_scroll = scroll_offset.min(max_scroll);

    let title = if total_lines > inner_height {
        format!(" Help [{}/{}] ", effective_scroll + 1, max_scroll + 1)
    } else {
        " Help ".to_string()
    };

    let block = Block::default()
        .borders(Borders::ALL)
        .title(title)
        .style(Style::default().bg(Color::Black));

    let paragraph = Paragraph::new(lines)
        .block(block)
        .scroll((effective_scroll as u16, 0));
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
