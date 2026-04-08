use ratatui::Frame;
use ratatui::layout::Rect;
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::Paragraph;

use crate::model::span_tree::SpanTree;
use crate::model::store::{LogStore as _, VecStore};
use crate::state::span_view_state::{SpanRow, SpanViewState};
use crate::ui::level_color;

/// Render the span-centric tree view.
pub fn render_span_view(
    frame: &mut Frame,
    area: Rect,
    store: &VecStore,
    span_tree: &SpanTree,
    state: &SpanViewState,
) {
    let rows = state.flatten_visible(span_tree);
    let visible_height = area.height as usize;

    if rows.is_empty() {
        let msg = Paragraph::new("No span data available.")
            .style(Style::default().add_modifier(Modifier::DIM));
        frame.render_widget(msg, area);
        return;
    }

    let start = state.scroll_offset;
    let end = (start + visible_height).min(rows.len());

    let lines: Vec<Line> = rows[start..end]
        .iter()
        .enumerate()
        .map(|(i, row)| {
            let abs_idx = start + i;
            let is_selected = abs_idx == state.selected;
            let base_style = if is_selected {
                Style::default().bg(Color::DarkGray)
            } else {
                Style::default()
            };

            match row {
                SpanRow::SpanNode { id, depth } => {
                    let node = span_tree.get_node(*id);
                    let indent = "  ".repeat(*depth);
                    let arrow = if state.expanded.contains(id) {
                        "▼ "
                    } else {
                        "▶ "
                    };

                    // Build field summary
                    let field_summary: Vec<String> = node
                        .fields
                        .keys()
                        .map(|k| format!("{k}: {}", node.field_summary(k)))
                        .collect();
                    let fields_str = if field_summary.is_empty() {
                        String::new()
                    } else {
                        format!(" ({})", field_summary.join(", "))
                    };

                    let count_str = format!(" [{} events]", node.total_entry_count);

                    Line::from(vec![
                        Span::styled(indent, base_style),
                        Span::styled(arrow, base_style.fg(Color::Cyan)),
                        Span::styled(
                            &node.name,
                            base_style.fg(Color::White).add_modifier(Modifier::BOLD),
                        ),
                        Span::styled(fields_str, base_style.add_modifier(Modifier::DIM)),
                        Span::styled(count_str, base_style.fg(Color::DarkGray)),
                    ])
                }
                SpanRow::Entry {
                    store_id, depth, ..
                } => {
                    let indent = "  ".repeat(*depth);
                    if let Some(entry) = store.get(*store_id) {
                        let level_style = base_style.fg(level_color(entry.level));
                        Line::from(vec![
                            Span::styled(indent, base_style),
                            Span::styled("• ", base_style.add_modifier(Modifier::DIM)),
                            Span::styled(format!("{:<5} ", entry.level), level_style),
                            Span::styled(&entry.message, base_style),
                        ])
                    } else {
                        Line::from(Span::styled(
                            format!("{indent}• <missing entry>"),
                            base_style.add_modifier(Modifier::DIM),
                        ))
                    }
                }
            }
        })
        .collect();

    let paragraph = Paragraph::new(lines);
    frame.render_widget(paragraph, area);
}
