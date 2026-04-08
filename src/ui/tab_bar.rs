use ratatui::Frame;
use ratatui::layout::Rect;
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::Paragraph;

use crate::app::App;
use crate::state::tab::TabKind;

pub fn render_tab_bar(frame: &mut Frame, area: Rect, app: &App) {
    if app.tabs.is_empty() {
        return;
    }

    let mut spans = Vec::new();

    for (i, tab) in app.tabs.iter().enumerate() {
        if i > 0 {
            spans.push(Span::styled(
                " | ",
                Style::default().add_modifier(Modifier::DIM),
            ));
        }

        let is_active = i == app.active_tab;

        let label = match &tab.kind {
            TabKind::Directory {
                sub_tabs,
                active_sub_tab,
            } => {
                if sub_tabs.is_empty() {
                    format!("{}/", tab.label)
                } else {
                    let sub_label = &sub_tabs
                        .get(*active_sub_tab)
                        .map(|s| s.label.as_str())
                        .unwrap_or("?");
                    format!("{}/{sub_label}", tab.label)
                }
            }
            _ => tab.label.clone(),
        };

        let live_dot = if tab.is_live
            || matches!(&tab.kind, TabKind::Directory { sub_tabs, .. } if sub_tabs.iter().any(|s| s.is_live))
        {
            "\u{2022} " // bullet dot
        } else {
            ""
        };

        let display = format!("{live_dot}{label}");

        let style = if is_active {
            Style::default()
                .add_modifier(Modifier::BOLD)
                .add_modifier(Modifier::UNDERLINED)
        } else {
            Style::default().add_modifier(Modifier::DIM)
        };

        spans.push(Span::styled(display, style));
    }

    let line = Line::from(spans);
    let paragraph = Paragraph::new(line);
    frame.render_widget(paragraph, area);
}
