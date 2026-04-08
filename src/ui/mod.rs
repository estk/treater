pub mod command_bar;
pub mod file_browser;
pub mod filter_bar;
pub mod help;
pub mod histogram;
pub mod log_detail;
pub mod log_view;
pub mod search_bar;
pub mod span_view;
pub mod status_bar;
pub mod tab_bar;
pub mod table_view;

use ratatui::style::Color;

use crate::model::entry::Level;

/// Color for a given log level.
pub fn level_color(level: Level) -> Color {
    match level {
        Level::Trace => Color::Magenta,
        Level::Debug => Color::Blue,
        Level::Info => Color::Green,
        Level::Warn => Color::Yellow,
        Level::Error => Color::Red,
    }
}
