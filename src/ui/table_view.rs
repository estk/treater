use ratatui::Frame;
use ratatui::layout::Rect;
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Borders, List, ListItem};

use crate::query::{AggregateTable, ColumnAlignment};
use crate::state::view::ViewState;

/// Render an aggregate table in the given area.
pub fn render_table_view(
    frame: &mut Frame,
    area: Rect,
    table: &AggregateTable,
    view: &ViewState,
    title: &str,
) {
    let visible_height = area.height.saturating_sub(3) as usize; // borders + header
    let total = table.num_rows();

    let block = Block::default()
        .borders(Borders::ALL)
        .title(format!(" {title} "));

    if total == 0 {
        let empty = List::new(vec![ListItem::new(Line::from(Span::styled(
            "No results",
            Style::default().add_modifier(Modifier::DIM),
        )))])
        .block(block);
        frame.render_widget(empty, area);
        return;
    }

    // Compute column widths: max of header name length and all cell values
    let col_widths: Vec<usize> = (0..table.num_cols())
        .map(|col_idx| {
            let header_width = table.columns[col_idx].name.len();
            let max_cell = table
                .rows
                .iter()
                .map(|row| format!("{}", row[col_idx]).len())
                .max()
                .unwrap_or(0);
            header_width.max(max_cell)
        })
        .collect();

    // Build header line
    let header_cells: Vec<Span> = table
        .columns
        .iter()
        .enumerate()
        .flat_map(|(i, col)| {
            let width = col_widths[i];
            let text = match col.alignment {
                ColumnAlignment::Right => format!("{:>width$}", col.name),
                ColumnAlignment::Left => format!("{:<width$}", col.name),
            };
            let sep = if i + 1 < table.num_cols() { " | " } else { "" };
            vec![
                Span::styled(
                    text,
                    Style::default()
                        .fg(Color::Cyan)
                        .add_modifier(Modifier::BOLD),
                ),
                Span::styled(sep, Style::default().add_modifier(Modifier::DIM)),
            ]
        })
        .collect();

    let header_item = ListItem::new(Line::from(header_cells));

    // Build separator
    let sep_width: usize = col_widths.iter().sum::<usize>() + (table.num_cols() - 1) * 3;
    let separator = ListItem::new(Line::from(Span::styled(
        "─".repeat(sep_width),
        Style::default().add_modifier(Modifier::DIM),
    )));

    // Build visible data rows
    let start = view.scroll_offset;
    let end = (start + visible_height.saturating_sub(2)).min(total); // -2 for header + sep

    let mut items = vec![header_item, separator];

    for row_idx in start..end {
        let row = &table.rows[row_idx];
        let cells: Vec<Span> = row
            .iter()
            .enumerate()
            .flat_map(|(col_idx, val)| {
                let width = col_widths[col_idx];
                let text = match table.columns[col_idx].alignment {
                    ColumnAlignment::Right => format!("{:>width$}", val),
                    ColumnAlignment::Left => format!("{:<width$}", val),
                };
                let sep = if col_idx + 1 < table.num_cols() {
                    " | "
                } else {
                    ""
                };
                vec![
                    Span::raw(text),
                    Span::styled(sep, Style::default().add_modifier(Modifier::DIM)),
                ]
            })
            .collect();

        let style = if row_idx == view.selected {
            Style::default()
                .bg(Color::DarkGray)
                .add_modifier(Modifier::BOLD)
        } else {
            Style::default()
        };

        items.push(ListItem::new(Line::from(cells)).style(style));
    }

    let list = List::new(items).block(block);
    frame.render_widget(list, area);
}
