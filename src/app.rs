use std::path::{Path, PathBuf};

use crossterm::event::{Event, KeyCode, KeyEvent, KeyModifiers};
use ratatui::Frame;
use ratatui::layout::{Constraint, Layout};

use tokio::sync::mpsc;

use crate::filter::field::FieldFilter;
use crate::filter::level::LevelFilter;
use crate::filter::where_expr::WhereExpr;
use crate::model::entry::Level;
use crate::parse;
use crate::query::PipelineStage as _;
use crate::source::browser::FileBrowserState;
use crate::source::file::spawn_file_source;
use crate::source::{SourceEvent, SourceId};
use crate::state::input::InputMode;
use crate::state::tab::{TabKind, TabState};
use crate::ui::command_bar::render_command_bar;
use crate::ui::file_browser::render_file_browser;
use crate::ui::filter_bar::render_filter_bar;
use crate::ui::help::render_help;
use crate::ui::log_detail::render_log_detail;
use crate::ui::log_view::render_log_view;
use crate::ui::search_bar::render_search_bar;
use crate::ui::status_bar::render_status_bar;
use crate::ui::tab_bar::render_tab_bar;
use crate::ui::table_view::render_table_view;

pub struct App {
    pub tabs: Vec<TabState>,
    pub active_tab: usize,
    pub input_mode: InputMode,
    pub should_quit: bool,
    pub source_tx: Option<mpsc::Sender<SourceEvent>>,
    pub empty_state_message: Option<String>,
    /// Transient status message shown in the status bar (e.g., error feedback).
    pub status_message: Option<String>,
    /// Command history for `:` commands.
    pub command_history: Vec<String>,
    /// Current position in command history (when browsing with Up/Down).
    pub history_cursor: Option<usize>,
}

impl App {
    pub fn new() -> Self {
        Self {
            tabs: Vec::new(),
            active_tab: 0,
            input_mode: InputMode::Normal,
            should_quit: false,
            source_tx: None,
            empty_state_message: None,
            status_message: None,
            command_history: Vec::new(),
            history_cursor: None,
        }
    }

    pub fn active_tab(&self) -> Option<&TabState> {
        self.tabs.get(self.active_tab)
    }

    pub fn active_tab_mut(&mut self) -> Option<&mut TabState> {
        self.tabs.get_mut(self.active_tab)
    }

    /// Returns the content tab (resolving through directory sub-tabs).
    pub fn active_content_tab(&self) -> Option<&TabState> {
        self.active_tab().map(|t| t.active_content_tab())
    }

    /// Mutable version of active_content_tab.
    pub fn active_content_tab_mut(&mut self) -> Option<&mut TabState> {
        self.active_tab_mut().map(|t| t.active_content_tab_mut())
    }

    /// Load a log file, detect its format, parse it, and add it as a tab.
    pub fn load_file(&mut self, path: &Path) -> Result<(), Box<dyn std::error::Error>> {
        let content = std::fs::read_to_string(path)?;
        let lines: Vec<&str> = content.lines().collect();

        if lines.is_empty() {
            let label = path
                .file_name()
                .map(|n| n.to_string_lossy().to_string())
                .unwrap_or_else(|| path.display().to_string());
            let mut tab = TabState::new(label);
            tab.refilter();
            self.tabs.push(tab);
            return Ok(());
        }

        let format = parse::detect_format(&lines[..5.min(lines.len())])
            .ok_or("could not detect log format")?;

        let mut parser = parse::create_parser(format);
        let mut entries: Vec<_> = lines.iter().flat_map(|l| parser.feed_line(l)).collect();
        if let Some(e) = parser.flush() {
            entries.push(e);
        }

        let label = path
            .file_name()
            .map(|n| n.to_string_lossy().to_string())
            .unwrap_or_else(|| path.display().to_string());
        let mut tab = TabState::new(label);
        for entry in entries {
            tab.push_entry(entry);
        }
        tab.refilter();

        self.tabs.push(tab);
        Ok(())
    }

    /// Open all files in a directory as individual tabs.
    pub fn open_dir_files(&mut self, dir: &Path, tx: mpsc::Sender<SourceEvent>) {
        let mut files: Vec<_> = std::fs::read_dir(dir)
            .into_iter()
            .flatten()
            .flatten()
            .filter(|e| e.path().is_file())
            .collect();
        files.sort_by_key(|e| e.path());

        for entry in files {
            let path = entry.path();
            let label = path
                .file_name()
                .map(|n| n.to_string_lossy().to_string())
                .unwrap_or_else(|| path.display().to_string());
            let source_id = spawn_file_source(path, tx.clone());
            self.add_source_tab(label, source_id);
        }
    }

    /// Create a new tab associated with an async source.
    pub fn add_source_tab(&mut self, label: String, source_id: SourceId) {
        let mut tab = TabState::new(label);
        tab.source_id = Some(source_id);
        tab.is_live = true;
        tab.refilter();
        self.tabs.push(tab);
    }

    /// Create a directory tab with initial file sub-tabs.
    pub fn add_dir_tab(
        &mut self,
        label: String,
        dir_source_id: SourceId,
        initial_files: Vec<(SourceId, PathBuf)>,
    ) {
        let sub_tabs: Vec<TabState> = initial_files
            .into_iter()
            .map(|(file_id, path)| {
                let file_label = path
                    .file_name()
                    .map(|n| n.to_string_lossy().to_string())
                    .unwrap_or_else(|| path.display().to_string());
                let mut sub = TabState::new(file_label);
                sub.source_id = Some(file_id);
                sub.is_live = true;
                sub.refilter();
                sub
            })
            .collect();

        let mut tab = TabState::new(label);
        tab.source_id = Some(dir_source_id);
        tab.is_live = true;
        tab.kind = TabKind::Directory {
            sub_tabs,
            active_sub_tab: 0,
        };
        tab.refilter();
        self.tabs.push(tab);
    }

    pub fn next_tab(&mut self) {
        if !self.tabs.is_empty() {
            self.active_tab = (self.active_tab + 1) % self.tabs.len();
        }
    }

    pub fn prev_tab(&mut self) {
        if !self.tabs.is_empty() {
            self.active_tab = if self.active_tab == 0 {
                self.tabs.len() - 1
            } else {
                self.active_tab - 1
            };
        }
    }

    fn next_sub_tab(&mut self) {
        if let Some(tab) = self.tabs.get_mut(self.active_tab)
            && let TabKind::Directory {
                sub_tabs,
                active_sub_tab,
            } = &mut tab.kind
            && !sub_tabs.is_empty()
        {
            *active_sub_tab = (*active_sub_tab + 1) % sub_tabs.len();
        }
    }

    fn prev_sub_tab(&mut self) {
        if let Some(tab) = self.tabs.get_mut(self.active_tab)
            && let TabKind::Directory {
                sub_tabs,
                active_sub_tab,
            } = &mut tab.kind
            && !sub_tabs.is_empty()
        {
            *active_sub_tab = if *active_sub_tab == 0 {
                sub_tabs.len() - 1
            } else {
                *active_sub_tab - 1
            };
        }
    }

    /// Handle an event from an async source (file tailer, stdin reader, directory watcher).
    pub fn handle_source_event(&mut self, event: SourceEvent) {
        match event {
            SourceEvent::NewEntries(source_id, entries) => {
                // Search top-level tabs first, then sub-tabs within directory tabs
                for tab in &mut self.tabs {
                    if tab.source_id == Some(source_id) {
                        for entry in entries {
                            tab.push_entry(entry);
                        }
                        tab.refilter();
                        return;
                    }
                    if let TabKind::Directory { sub_tabs, .. } = &mut tab.kind
                        && let Some(sub) =
                            sub_tabs.iter_mut().find(|s| s.source_id == Some(source_id))
                    {
                        for entry in entries {
                            sub.push_entry(entry);
                        }
                        sub.refilter();
                        return;
                    }
                }
            }
            SourceEvent::Closed(source_id) => {
                for tab in &mut self.tabs {
                    if tab.source_id == Some(source_id) {
                        tab.is_live = false;
                        return;
                    }
                    if let TabKind::Directory { sub_tabs, .. } = &mut tab.kind
                        && let Some(sub) =
                            sub_tabs.iter_mut().find(|s| s.source_id == Some(source_id))
                    {
                        sub.is_live = false;
                        return;
                    }
                }
            }
            SourceEvent::Error(_source_id, _msg) => {
                // Could show in status bar in the future
            }
            SourceEvent::NewFile {
                dir_source_id,
                file_source_id,
                path,
            } => {
                if let Some(tab) = self
                    .tabs
                    .iter_mut()
                    .find(|t| t.source_id == Some(dir_source_id))
                {
                    let file_label = path
                        .file_name()
                        .map(|n| n.to_string_lossy().to_string())
                        .unwrap_or_else(|| path.display().to_string());
                    let mut sub = TabState::new(file_label);
                    sub.source_id = Some(file_source_id);
                    sub.is_live = true;
                    sub.refilter();
                    tab.add_sub_tab(sub);
                }
            }
        }
    }

    /// Handle a crossterm event. Returns true if the screen should be redrawn.
    pub fn handle_event(&mut self, event: Event) -> bool {
        match event {
            Event::Key(key) => self.handle_key(key),
            Event::Resize(_, _) => true,
            _ => false,
        }
    }

    fn handle_key(&mut self, key: KeyEvent) -> bool {
        // Only handle key press events — crossterm reports both press and release
        // on many terminals, which would double every keystroke.
        if key.kind != crossterm::event::KeyEventKind::Press {
            return false;
        }
        // Clear transient status message on any keypress
        self.status_message = None;
        match &self.input_mode {
            InputMode::Normal => self.handle_normal_key(key),
            InputMode::Search { .. } => self.handle_search_key(key),
            InputMode::Command { .. } => self.handle_command_key(key),
            InputMode::FileBrowser(_) => self.handle_file_browser_key(key),
            InputMode::Help => self.handle_help_key(key),
        }
    }

    fn handle_normal_key(&mut self, key: KeyEvent) -> bool {
        let total = self
            .active_content_tab()
            .map(|t| t.filtered_ids.len())
            .unwrap_or(0);

        match key.code {
            KeyCode::Char('q') => {
                self.should_quit = true;
                false
            }
            KeyCode::Tab => {
                self.next_tab();
                true
            }
            KeyCode::BackTab => {
                self.prev_tab();
                true
            }
            KeyCode::Char('l') => {
                self.next_sub_tab();
                true
            }
            KeyCode::Char('h') => {
                self.prev_sub_tab();
                true
            }
            KeyCode::Char('j') | KeyCode::Down => {
                if let Some(tab) = self.active_content_tab_mut() {
                    tab.view.scroll_down(total);
                    tab.view.tail_mode = false;
                }
                true
            }
            KeyCode::Char('k') | KeyCode::Up => {
                if let Some(tab) = self.active_content_tab_mut() {
                    tab.view.scroll_up();
                    tab.view.tail_mode = false;
                }
                true
            }
            KeyCode::Char('d') if key.modifiers.contains(KeyModifiers::CONTROL) => {
                if let Some(tab) = self.active_content_tab_mut() {
                    tab.view.page_down(20, total);
                    tab.view.tail_mode = false;
                }
                true
            }
            KeyCode::PageDown => {
                if let Some(tab) = self.active_content_tab_mut() {
                    tab.view.page_down(20, total);
                    tab.view.tail_mode = false;
                }
                true
            }
            KeyCode::Char('u') if key.modifiers.contains(KeyModifiers::CONTROL) => {
                if let Some(tab) = self.active_content_tab_mut() {
                    tab.view.page_up(20);
                    tab.view.tail_mode = false;
                }
                true
            }
            KeyCode::PageUp => {
                if let Some(tab) = self.active_content_tab_mut() {
                    tab.view.page_up(20);
                    tab.view.tail_mode = false;
                }
                true
            }
            KeyCode::Char('g') => {
                if let Some(tab) = self.active_content_tab_mut() {
                    tab.view.go_to_top();
                    tab.view.tail_mode = false;
                }
                true
            }
            KeyCode::Char('G') => {
                if let Some(tab) = self.active_content_tab_mut() {
                    tab.view.go_to_bottom(total);
                }
                true
            }
            KeyCode::Char('f') => {
                if let Some(tab) = self.active_content_tab_mut() {
                    tab.view.toggle_tail();
                }
                true
            }
            KeyCode::Enter => {
                if let Some(tab) = self.active_content_tab_mut() {
                    tab.view.toggle_detail();
                }
                true
            }
            // Level filter toggles: 1=TRACE, 2=DEBUG, 3=INFO, 4=WARN, 5=ERROR
            KeyCode::Char('1') => {
                if let Some(tab) = self.active_content_tab_mut() {
                    tab.toggle_level(Level::Trace);
                }
                true
            }
            KeyCode::Char('2') => {
                if let Some(tab) = self.active_content_tab_mut() {
                    tab.toggle_level(Level::Debug);
                }
                true
            }
            KeyCode::Char('3') => {
                if let Some(tab) = self.active_content_tab_mut() {
                    tab.toggle_level(Level::Info);
                }
                true
            }
            KeyCode::Char('4') => {
                if let Some(tab) = self.active_content_tab_mut() {
                    tab.toggle_level(Level::Warn);
                }
                true
            }
            KeyCode::Char('5') => {
                if let Some(tab) = self.active_content_tab_mut() {
                    tab.toggle_level(Level::Error);
                }
                true
            }
            KeyCode::Char('/') => {
                self.input_mode = InputMode::Search {
                    input: String::new(),
                    cursor: 0,
                };
                true
            }
            KeyCode::Char(':') => {
                self.input_mode = InputMode::Command {
                    input: String::new(),
                    cursor: 0,
                };
                true
            }
            KeyCode::Char('m') => {
                if let Some(tab) = self.active_content_tab_mut() {
                    tab.view.toggle_mode();
                    if matches!(tab.view.mode, crate::state::view::ViewMode::SpanCentric) {
                        tab.build_span_tree();
                    }
                }
                true
            }
            KeyCode::Char('o') => {
                let cwd = std::env::current_dir().unwrap_or_else(|_| PathBuf::from("/"));
                self.input_mode = InputMode::FileBrowser(FileBrowserState::new(cwd));
                true
            }
            KeyCode::Char('?') => {
                self.input_mode = InputMode::Help;
                true
            }
            KeyCode::Esc => {
                // In table view, Esc returns to log-centric mode
                if let Some(tab) = self.active_content_tab_mut()
                    && matches!(tab.view.mode, crate::state::view::ViewMode::Table)
                {
                    tab.clear_query();
                    return true;
                }
                false
            }
            _ => false,
        }
    }

    fn handle_help_key(&mut self, key: KeyEvent) -> bool {
        match key.code {
            KeyCode::Char('?') | KeyCode::Esc | KeyCode::Char('q') => {
                self.input_mode = InputMode::Normal;
                true
            }
            _ => false,
        }
    }

    fn handle_search_key(&mut self, key: KeyEvent) -> bool {
        match key.code {
            KeyCode::Esc => {
                self.input_mode = InputMode::Normal;
                true
            }
            KeyCode::Enter => {
                // Apply search
                let search_text = self.input_mode.input_text().map(|s| s.to_string());
                if let Some(tab) = self.active_content_tab_mut() {
                    let text = search_text.filter(|s| !s.is_empty());
                    tab.set_search(text);
                }
                self.input_mode = InputMode::Normal;
                true
            }
            KeyCode::Backspace => {
                self.input_mode.delete_char();
                true
            }
            KeyCode::Char(c) => {
                self.input_mode.insert_char(c);
                true
            }
            _ => false,
        }
    }

    fn handle_command_key(&mut self, key: KeyEvent) -> bool {
        match key.code {
            KeyCode::Esc => {
                self.input_mode = InputMode::Normal;
                self.history_cursor = None;
                true
            }
            KeyCode::Enter => {
                let cmd = self.input_mode.input_text().map(|s| s.to_string());
                if let Some(cmd) = cmd {
                    self.execute_command(&cmd);
                }
                self.input_mode = InputMode::Normal;
                true
            }
            KeyCode::Up => {
                self.history_prev();
                true
            }
            KeyCode::Down => {
                self.history_next();
                true
            }
            KeyCode::Backspace => {
                self.input_mode.delete_char();
                true
            }
            KeyCode::Char(c) => {
                self.input_mode.insert_char(c);
                true
            }
            _ => false,
        }
    }

    fn history_prev(&mut self) {
        if self.command_history.is_empty() {
            return;
        }
        let new_cursor = match self.history_cursor {
            None => self.command_history.len() - 1,
            Some(0) => 0,
            Some(n) => n - 1,
        };
        self.history_cursor = Some(new_cursor);
        let cmd = self.command_history[new_cursor].clone();
        let cursor = cmd.len();
        self.input_mode = InputMode::Command { input: cmd, cursor };
    }

    fn history_next(&mut self) {
        let Some(current) = self.history_cursor else {
            return;
        };
        if current + 1 >= self.command_history.len() {
            // Past the end — show empty command line
            self.history_cursor = None;
            self.input_mode = InputMode::Command {
                input: String::new(),
                cursor: 0,
            };
        } else {
            let new_cursor = current + 1;
            self.history_cursor = Some(new_cursor);
            let cmd = self.command_history[new_cursor].clone();
            let cursor = cmd.len();
            self.input_mode = InputMode::Command { input: cmd, cursor };
        }
    }

    fn handle_file_browser_key(&mut self, key: KeyEvent) -> bool {
        match key.code {
            KeyCode::Esc => {
                self.input_mode = InputMode::Normal;
                true
            }
            KeyCode::Char('j') | KeyCode::Down => {
                if let InputMode::FileBrowser(ref mut state) = self.input_mode {
                    state.scroll_down();
                }
                true
            }
            KeyCode::Char('k') | KeyCode::Up => {
                if let InputMode::FileBrowser(ref mut state) = self.input_mode {
                    state.scroll_up();
                }
                true
            }
            KeyCode::Enter => {
                // Enter always means "select this item":
                // - File → open as source tab
                // - Directory → watch as dir source tab
                let selected = if let InputMode::FileBrowser(ref state) = self.input_mode {
                    state.selected_entry().map(|e| (e.path.clone(), e.is_dir))
                } else {
                    None
                };

                if let Some((path, is_dir)) = selected {
                    if let Some(tx) = &self.source_tx {
                        if is_dir {
                            // Open each file in the directory as its own tab
                            self.open_dir_files(&path, tx.clone());
                        } else {
                            let label = path
                                .file_name()
                                .map(|n| n.to_string_lossy().to_string())
                                .unwrap_or_else(|| path.display().to_string());
                            let source_id = spawn_file_source(path, tx.clone());
                            self.add_source_tab(label, source_id);
                        }
                    }
                    self.input_mode = InputMode::Normal;
                }
                true
            }
            // l/Right: navigate into a directory (descend)
            KeyCode::Char('l') | KeyCode::Right => {
                if let InputMode::FileBrowser(ref mut state) = self.input_mode {
                    // Only descend if selected entry is a dir
                    if state.selected_entry().is_some_and(|e| e.is_dir) {
                        state.enter();
                    }
                }
                true
            }
            KeyCode::Backspace | KeyCode::Char('h') | KeyCode::Left => {
                if let InputMode::FileBrowser(ref mut state) = self.input_mode {
                    state.go_up();
                }
                true
            }
            _ => false,
        }
    }

    fn execute_command(&mut self, cmd: &str) {
        let cmd = cmd.trim();
        if cmd.is_empty() {
            return;
        }

        // Add to command history
        if self.command_history.last().map(|s| s.as_str()) != Some(cmd) {
            self.command_history.push(cmd.to_string());
        }
        self.history_cursor = None;
        self.status_message = None;

        if cmd == "q" {
            self.should_quit = true;
        } else if cmd == "clear" {
            if let Some(tab) = self.active_content_tab_mut() {
                tab.clear_filters();
            }
        } else if let Some(rest) = cmd.strip_prefix("clear ") {
            // :clear N — remove a specific filter by combined index (1-based):
            // field_filters first, then where_exprs.
            match rest.trim().parse::<usize>() {
                Ok(n) if n >= 1 => {
                    if let Some(tab) = self.active_content_tab_mut() {
                        let idx = n - 1;
                        let num_field = tab.field_filters.len();
                        let num_where = tab.where_exprs.len();
                        if idx < num_field {
                            tab.field_filters.remove(idx);
                            tab.filter_dirty = true;
                            tab.refilter();
                        } else if idx < num_field + num_where {
                            tab.where_exprs.remove(idx - num_field);
                            tab.filter_dirty = true;
                            tab.refilter();
                        } else {
                            self.status_message =
                                Some(format!("no filter #{n} (have {})", num_field + num_where));
                        }
                    }
                }
                _ => {
                    // :clear search — clear just the search
                    // :clear levels — reset level filters
                    // :clear where — clear where expressions only
                    match rest.trim() {
                        "search" => {
                            if let Some(tab) = self.active_content_tab_mut() {
                                tab.set_search(None);
                            }
                        }
                        "levels" => {
                            if let Some(tab) = self.active_content_tab_mut() {
                                tab.level_filter = LevelFilter::all();
                                tab.filter_dirty = true;
                                tab.refilter();
                            }
                        }
                        "where" => {
                            if let Some(tab) = self.active_content_tab_mut() {
                                tab.where_exprs.clear();
                                tab.filter_dirty = true;
                                tab.refilter();
                            }
                        }
                        other => {
                            self.status_message = Some(format!("unknown clear target: '{other}'"));
                        }
                    }
                }
            }
        } else if let Some(rest) = cmd.strip_prefix("filter ") {
            match FieldFilter::parse(rest) {
                Ok(filter) => {
                    if let Some(tab) = self.active_content_tab_mut() {
                        tab.add_field_filter(filter);
                    }
                }
                Err(e) => {
                    self.status_message = Some(format!("filter error: {e}"));
                }
            }
        } else if let Some(rest) = cmd.strip_prefix("search ") {
            let text = rest.trim();
            if let Some(tab) = self.active_content_tab_mut() {
                if text.is_empty() {
                    tab.set_search(None);
                } else {
                    tab.set_search(Some(text.to_string()));
                }
            }
        } else if let Some(rest) = cmd.strip_prefix("where ") {
            let expr_str = rest.trim();
            if expr_str.is_empty() {
                self.status_message = Some("where: expected expression".to_string());
            } else {
                match WhereExpr::parse(expr_str) {
                    Ok(expr) => {
                        if let Some(tab) = self.active_content_tab_mut() {
                            tab.add_where_expr(expr);
                        }
                    }
                    Err(e) => {
                        self.status_message = Some(format!("where error: {e}"));
                    }
                }
            }
        } else if let Some(rest) = cmd
            .strip_prefix("stats ")
            .or_else(|| if cmd == "stats" { Some("") } else { None })
        {
            match crate::query::aggregate::StatsStage::parse(rest) {
                Ok(stage) => {
                    if let Some(tab) = self.active_content_tab_mut() {
                        tab.refilter();
                        let ids = tab.filtered_ids.clone();
                        match stage.apply(crate::query::StageInput::EntryIds(ids), &tab.store) {
                            Ok(crate::query::StageOutput::Table(table)) => {
                                tab.query_result =
                                    Some(crate::query::QueryResult::Aggregate(table));
                                tab.view.mode = crate::state::view::ViewMode::Table;
                                tab.view.selected = 0;
                                tab.view.scroll_offset = 0;
                            }
                            Ok(crate::query::StageOutput::EntryIds(_)) => {
                                self.status_message =
                                    Some("stats: unexpected entry output".to_string());
                            }
                            Err(e) => {
                                self.status_message = Some(format!("stats error: {e}"));
                            }
                        }
                    }
                }
                Err(e) => {
                    self.status_message = Some(format!("stats error: {e}"));
                }
            }
        } else if let Some(rest) = cmd.strip_prefix("sort ") {
            match crate::query::sort::SortStage::parse(rest) {
                Ok(stage) => {
                    if let Some(tab) = self.active_content_tab_mut() {
                        // If in table mode with aggregate result, sort the table
                        if let Some(crate::query::QueryResult::Aggregate(ref table)) =
                            tab.query_result
                        {
                            let input = crate::query::StageInput::Table(table.clone());
                            match stage.apply(input, &tab.store) {
                                Ok(crate::query::StageOutput::Table(sorted)) => {
                                    tab.query_result =
                                        Some(crate::query::QueryResult::Aggregate(sorted));
                                    tab.view.selected = 0;
                                    tab.view.scroll_offset = 0;
                                }
                                Ok(_) => {
                                    self.status_message =
                                        Some("sort: unexpected output".to_string());
                                }
                                Err(e) => {
                                    self.status_message = Some(format!("sort error: {e}"));
                                }
                            }
                        } else {
                            // Sort filtered entry IDs
                            let ids = tab.filtered_ids.clone();
                            match stage.apply(crate::query::StageInput::EntryIds(ids), &tab.store) {
                                Ok(crate::query::StageOutput::EntryIds(sorted)) => {
                                    tab.filtered_ids = sorted;
                                    tab.view.selected = 0;
                                    tab.view.scroll_offset = 0;
                                }
                                Ok(_) => {
                                    self.status_message =
                                        Some("sort: unexpected output".to_string());
                                }
                                Err(e) => {
                                    self.status_message = Some(format!("sort error: {e}"));
                                }
                            }
                        }
                    }
                }
                Err(e) => {
                    self.status_message = Some(format!("sort error: {e}"));
                }
            }
        } else if let Some(rest) = cmd.strip_prefix("dedup ") {
            match crate::query::dedup::DedupStage::parse(rest) {
                Ok(stage) => {
                    if let Some(tab) = self.active_content_tab_mut() {
                        let ids = tab.filtered_ids.clone();
                        match stage.apply(crate::query::StageInput::EntryIds(ids), &tab.store) {
                            Ok(crate::query::StageOutput::EntryIds(deduped)) => {
                                tab.filtered_ids = deduped;
                                tab.view.selected = 0;
                                tab.view.scroll_offset = 0;
                            }
                            Ok(_) => {
                                self.status_message = Some("dedup: unexpected output".to_string());
                            }
                            Err(e) => {
                                self.status_message = Some(format!("dedup error: {e}"));
                            }
                        }
                    }
                }
                Err(e) => {
                    self.status_message = Some(format!("dedup error: {e}"));
                }
            }
        } else if let Some(rest) = cmd
            .strip_prefix("top ")
            .or_else(|| if cmd == "top" { Some("") } else { None })
        {
            match crate::query::top::TopStage::parse(rest, false) {
                Ok(stage) => {
                    if let Some(tab) = self.active_content_tab_mut() {
                        tab.refilter();
                        let ids = tab.filtered_ids.clone();
                        match stage.apply(crate::query::StageInput::EntryIds(ids), &tab.store) {
                            Ok(crate::query::StageOutput::Table(table)) => {
                                tab.query_result =
                                    Some(crate::query::QueryResult::Aggregate(table));
                                tab.view.mode = crate::state::view::ViewMode::Table;
                                tab.view.selected = 0;
                                tab.view.scroll_offset = 0;
                            }
                            Ok(_) => {
                                self.status_message = Some("top: unexpected output".to_string());
                            }
                            Err(e) => {
                                self.status_message = Some(format!("top error: {e}"));
                            }
                        }
                    }
                }
                Err(e) => {
                    self.status_message = Some(format!("top error: {e}"));
                }
            }
        } else if let Some(rest) = cmd
            .strip_prefix("rare ")
            .or_else(|| if cmd == "rare" { Some("") } else { None })
        {
            match crate::query::top::TopStage::parse(rest, true) {
                Ok(stage) => {
                    if let Some(tab) = self.active_content_tab_mut() {
                        tab.refilter();
                        let ids = tab.filtered_ids.clone();
                        match stage.apply(crate::query::StageInput::EntryIds(ids), &tab.store) {
                            Ok(crate::query::StageOutput::Table(table)) => {
                                tab.query_result =
                                    Some(crate::query::QueryResult::Aggregate(table));
                                tab.view.mode = crate::state::view::ViewMode::Table;
                                tab.view.selected = 0;
                                tab.view.scroll_offset = 0;
                            }
                            Ok(_) => {
                                self.status_message = Some("rare: unexpected output".to_string());
                            }
                            Err(e) => {
                                self.status_message = Some(format!("rare error: {e}"));
                            }
                        }
                    }
                }
                Err(e) => {
                    self.status_message = Some(format!("rare error: {e}"));
                }
            }
        } else if let Some(rest) = cmd.strip_prefix("rex ") {
            match crate::query::rex::RexStage::parse(rest) {
                Ok(stage) => {
                    if let Some(tab) = self.active_content_tab_mut() {
                        stage.apply_to_store(&mut tab.store);
                        tab.filter_dirty = true;
                        tab.refilter();
                        self.status_message =
                            Some(format!("rex: extracted fields {:?}", stage.capture_names));
                    }
                }
                Err(e) => {
                    self.status_message = Some(format!("rex error: {e}"));
                }
            }
        } else if let Some(rest) = cmd.strip_prefix("timechart ") {
            match crate::query::timechart::TimechartStage::parse(rest) {
                Ok(stage) => {
                    if let Some(tab) = self.active_content_tab_mut() {
                        tab.refilter();
                        let ids = tab.filtered_ids.clone();
                        match stage.apply(crate::query::StageInput::EntryIds(ids), &tab.store) {
                            Ok(crate::query::StageOutput::Table(table)) => {
                                tab.query_result =
                                    Some(crate::query::QueryResult::Aggregate(table));
                                tab.view.mode = crate::state::view::ViewMode::Table;
                                tab.view.selected = 0;
                                tab.view.scroll_offset = 0;
                            }
                            Ok(_) => {
                                self.status_message =
                                    Some("timechart: unexpected output".to_string());
                            }
                            Err(e) => {
                                self.status_message = Some(format!("timechart error: {e}"));
                            }
                        }
                    }
                }
                Err(e) => {
                    self.status_message = Some(format!("timechart error: {e}"));
                }
            }
        } else if cmd == "back" {
            if let Some(tab) = self.active_content_tab_mut() {
                tab.clear_query();
            }
        } else {
            self.status_message = Some(format!("unknown command: '{cmd}'"));
        }
    }

    /// Render the full UI.
    pub fn view(&self, frame: &mut Frame) {
        let area = frame.area();

        if self.tabs.is_empty() {
            // Render overlays even with no tabs (file browser, help)
            if let InputMode::FileBrowser(ref state) = self.input_mode {
                render_file_browser(frame, area, state);
            } else if matches!(self.input_mode, InputMode::Help) {
                render_help(frame, area);
            } else {
                let msg = ratatui::widgets::Paragraph::new(
                    "No files loaded. Press 'o' to browse, or pass files as arguments.",
                )
                .style(
                    ratatui::style::Style::default().add_modifier(ratatui::style::Modifier::DIM),
                );
                frame.render_widget(msg, area);
            }
            return;
        }

        let has_active_filters = self
            .active_content_tab()
            .is_some_and(|tab| tab.has_active_filters());

        let detail_open = self
            .active_content_tab()
            .is_some_and(|tab| tab.view.detail_open);

        let filter_bar_height = if has_active_filters { 1 } else { 0 };

        let chunks = if detail_open {
            Layout::vertical([
                Constraint::Length(1),                 // tab bar
                Constraint::Percentage(50),            // log view
                Constraint::Min(3),                    // detail pane
                Constraint::Length(filter_bar_height), // filter bar (conditional)
                Constraint::Length(1),                 // status/search/command bar
            ])
            .split(area)
        } else {
            Layout::vertical([
                Constraint::Length(1),                 // tab bar
                Constraint::Min(3),                    // log view
                Constraint::Length(0),                 // detail pane (hidden)
                Constraint::Length(filter_bar_height), // filter bar (conditional)
                Constraint::Length(1),                 // status/search/command bar
            ])
            .split(area)
        };

        render_tab_bar(frame, chunks[0], self);

        if let Some(tab) = self.active_content_tab() {
            match tab.view.mode {
                crate::state::view::ViewMode::LogCentric => {
                    render_log_view(frame, chunks[1], tab, &tab.view);

                    if detail_open && let Some(entry) = tab.visible_entry(tab.view.selected) {
                        render_log_detail(frame, chunks[2], entry);
                    }
                }
                crate::state::view::ViewMode::SpanCentric => {
                    if let Some(ref tree) = tab.span_tree {
                        crate::ui::span_view::render_span_view(
                            frame,
                            chunks[1],
                            &tab.store,
                            tree,
                            &tab.span_view_state,
                        );
                    } else {
                        let msg = ratatui::widgets::Paragraph::new("Press 'm' to build span tree")
                            .style(
                                ratatui::style::Style::default()
                                    .add_modifier(ratatui::style::Modifier::DIM),
                            );
                        frame.render_widget(msg, chunks[1]);
                    }
                }
                crate::state::view::ViewMode::Table => {
                    if let Some(ref result) = tab.query_result {
                        match result {
                            crate::query::QueryResult::Aggregate(table) => {
                                render_table_view(frame, chunks[1], table, &tab.view, &tab.label);
                            }
                            crate::query::QueryResult::Entries(_) => {
                                render_log_view(frame, chunks[1], tab, &tab.view);
                            }
                        }
                    } else {
                        render_log_view(frame, chunks[1], tab, &tab.view);
                    }
                }
            }

            if has_active_filters {
                render_filter_bar(frame, chunks[3], tab);
            }
        }

        match &self.input_mode {
            InputMode::Search { input, cursor } => {
                render_search_bar(frame, chunks[4], input, *cursor);
            }
            InputMode::Command { input, cursor } => {
                render_command_bar(frame, chunks[4], input, *cursor);
            }
            InputMode::Normal | InputMode::FileBrowser(_) | InputMode::Help => {
                render_status_bar(frame, chunks[4], self);
            }
        }

        // File browser overlay (rendered on top of everything)
        if let InputMode::FileBrowser(ref state) = self.input_mode {
            render_file_browser(frame, area, state);
        }

        // Help overlay (rendered on top of everything)
        if matches!(self.input_mode, InputMode::Help) {
            render_help(frame, area);
        }
    }
}

impl Default for App {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use crossterm::event::{KeyCode, KeyEvent, KeyEventKind, KeyEventState, KeyModifiers};

    use crate::model::entry::{Level, LogEntry};

    use super::*;

    fn make_key(code: KeyCode) -> KeyEvent {
        KeyEvent {
            code,
            modifiers: KeyModifiers::NONE,
            kind: KeyEventKind::Press,
            state: KeyEventState::NONE,
        }
    }

    fn make_key_with_mods(code: KeyCode, modifiers: KeyModifiers) -> KeyEvent {
        KeyEvent {
            code,
            modifiers,
            kind: KeyEventKind::Press,
            state: KeyEventState::NONE,
        }
    }

    fn make_entry(level: Level, message: &str) -> LogEntry {
        LogEntry {
            timestamp: None,
            level,
            target: "test".to_string(),
            message: message.to_string(),
            fields: std::collections::BTreeMap::new(),
            spans: Vec::new(),
            source_location: None,
            raw: message.to_string(),
        }
    }

    fn setup_app_with_entries() -> App {
        let mut app = App::new();
        let mut tab = TabState::new("test");
        for i in 0..20 {
            tab.push_entry(make_entry(Level::Info, &format!("msg {i}")));
        }
        tab.refilter();
        app.tabs.push(tab);
        app
    }

    fn setup_app_with_dir_tab() -> App {
        let mut app = App::new();

        // Create a directory tab with two sub-tabs
        let mut sub1 = TabState::new("file1.log");
        sub1.source_id = Some(10);
        sub1.is_live = true;
        for i in 0..5 {
            sub1.push_entry(make_entry(Level::Info, &format!("sub1 msg {i}")));
        }
        sub1.refilter();

        let mut sub2 = TabState::new("file2.log");
        sub2.source_id = Some(11);
        sub2.is_live = true;
        for i in 0..3 {
            sub2.push_entry(make_entry(Level::Warn, &format!("sub2 msg {i}")));
        }
        sub2.refilter();

        let mut dir_tab = TabState::new("logs");
        dir_tab.source_id = Some(1);
        dir_tab.is_live = true;
        dir_tab.kind = TabKind::Directory {
            sub_tabs: vec![sub1, sub2],
            active_sub_tab: 0,
        };
        app.tabs.push(dir_tab);
        app
    }

    #[test]
    fn quit_on_q() {
        let mut app = setup_app_with_entries();
        app.handle_event(Event::Key(make_key(KeyCode::Char('q'))));
        assert!(app.should_quit);
    }

    #[test]
    fn scroll_down_j() {
        let mut app = setup_app_with_entries();
        assert_eq!(app.active_content_tab().unwrap().view.selected, 0);
        app.handle_event(Event::Key(make_key(KeyCode::Char('j'))));
        assert_eq!(app.active_content_tab().unwrap().view.selected, 1);
    }

    #[test]
    fn scroll_up_k() {
        let mut app = setup_app_with_entries();
        app.active_content_tab_mut().unwrap().view.selected = 5;
        app.handle_event(Event::Key(make_key(KeyCode::Char('k'))));
        assert_eq!(app.active_content_tab().unwrap().view.selected, 4);
    }

    #[test]
    fn go_to_top_g() {
        let mut app = setup_app_with_entries();
        app.active_content_tab_mut().unwrap().view.selected = 10;
        app.handle_event(Event::Key(make_key(KeyCode::Char('g'))));
        assert_eq!(app.active_content_tab().unwrap().view.selected, 0);
    }

    #[test]
    fn go_to_bottom_shift_g() {
        let mut app = setup_app_with_entries();
        app.handle_event(Event::Key(make_key(KeyCode::Char('G'))));
        assert_eq!(app.active_content_tab().unwrap().view.selected, 19);
    }

    #[test]
    fn page_down_ctrl_d() {
        let mut app = setup_app_with_entries();
        app.handle_event(Event::Key(make_key_with_mods(
            KeyCode::Char('d'),
            KeyModifiers::CONTROL,
        )));
        // Page size is 20, so should go to min(20, 19) = 19
        assert!(app.active_content_tab().unwrap().view.selected > 0);
    }

    #[test]
    fn toggle_tail_f() {
        let mut app = setup_app_with_entries();
        assert!(!app.active_content_tab().unwrap().view.tail_mode);
        app.handle_event(Event::Key(make_key(KeyCode::Char('f'))));
        assert!(app.active_content_tab().unwrap().view.tail_mode);
        app.handle_event(Event::Key(make_key(KeyCode::Char('f'))));
        assert!(!app.active_content_tab().unwrap().view.tail_mode);
    }

    #[test]
    fn toggle_detail_enter() {
        let mut app = setup_app_with_entries();
        assert!(!app.active_content_tab().unwrap().view.detail_open);
        app.handle_event(Event::Key(make_key(KeyCode::Enter)));
        assert!(app.active_content_tab().unwrap().view.detail_open);
    }

    #[test]
    fn level_filter_toggle() {
        let mut app = App::new();
        let mut tab = TabState::new("test");
        tab.push_entry(make_entry(Level::Info, "info"));
        tab.push_entry(make_entry(Level::Warn, "warn"));
        tab.push_entry(make_entry(Level::Error, "error"));
        tab.refilter();
        app.tabs.push(tab);

        assert_eq!(app.active_content_tab().unwrap().filtered_ids.len(), 3);

        // Toggle off INFO (key '3')
        app.handle_event(Event::Key(make_key(KeyCode::Char('3'))));
        assert_eq!(app.active_content_tab().unwrap().filtered_ids.len(), 2);

        // Toggle INFO back on
        app.handle_event(Event::Key(make_key(KeyCode::Char('3'))));
        assert_eq!(app.active_content_tab().unwrap().filtered_ids.len(), 3);
    }

    #[test]
    fn enter_search_mode() {
        let mut app = setup_app_with_entries();
        app.handle_event(Event::Key(make_key(KeyCode::Char('/'))));
        assert!(matches!(app.input_mode, InputMode::Search { .. }));
    }

    #[test]
    fn search_and_apply() {
        let mut app = App::new();
        let mut tab = TabState::new("test");
        tab.push_entry(make_entry(Level::Info, "hello world"));
        tab.push_entry(make_entry(Level::Info, "goodbye world"));
        tab.push_entry(make_entry(Level::Info, "hello again"));
        tab.refilter();
        app.tabs.push(tab);

        // Enter search mode
        app.handle_event(Event::Key(make_key(KeyCode::Char('/'))));
        // Type "hello"
        for ch in "hello".chars() {
            app.handle_event(Event::Key(make_key(KeyCode::Char(ch))));
        }
        // Apply search
        app.handle_event(Event::Key(make_key(KeyCode::Enter)));

        assert!(app.input_mode.is_normal());
        assert_eq!(app.active_content_tab().unwrap().filtered_ids.len(), 2);
    }

    #[test]
    fn search_esc_cancels() {
        let mut app = setup_app_with_entries();
        app.handle_event(Event::Key(make_key(KeyCode::Char('/'))));
        app.handle_event(Event::Key(make_key(KeyCode::Char('x'))));
        app.handle_event(Event::Key(make_key(KeyCode::Esc)));
        assert!(app.input_mode.is_normal());
        // Search should not have been applied
        assert_eq!(app.active_content_tab().unwrap().filtered_ids.len(), 20);
    }

    #[test]
    fn command_quit() {
        let mut app = setup_app_with_entries();
        app.handle_event(Event::Key(make_key(KeyCode::Char(':'))));
        app.handle_event(Event::Key(make_key(KeyCode::Char('q'))));
        app.handle_event(Event::Key(make_key(KeyCode::Enter)));
        assert!(app.should_quit);
    }

    #[test]
    fn scroll_disables_tail_mode() {
        let mut app = setup_app_with_entries();
        app.active_content_tab_mut().unwrap().view.tail_mode = true;
        app.handle_event(Event::Key(make_key(KeyCode::Char('j'))));
        assert!(!app.active_content_tab().unwrap().view.tail_mode);
    }

    #[test]
    fn load_file_creates_tab() {
        let mut app = App::new();
        let result = app.load_file(std::path::Path::new("tests/fixtures/full.log"));
        assert!(result.is_ok());
        assert_eq!(app.tabs.len(), 1);
        assert_eq!(app.tabs[0].label, "full.log");
        assert_eq!(app.tabs[0].filtered_ids.len(), 12);
    }

    #[test]
    fn next_tab_cycles() {
        let mut app = App::new();
        app.tabs.push(TabState::new("a"));
        app.tabs.push(TabState::new("b"));
        app.tabs.push(TabState::new("c"));

        assert_eq!(app.active_tab, 0);
        app.next_tab();
        assert_eq!(app.active_tab, 1);
        app.next_tab();
        assert_eq!(app.active_tab, 2);
        app.next_tab();
        assert_eq!(app.active_tab, 0);
    }

    #[test]
    fn prev_tab_cycles() {
        let mut app = App::new();
        app.tabs.push(TabState::new("a"));
        app.tabs.push(TabState::new("b"));
        app.tabs.push(TabState::new("c"));

        assert_eq!(app.active_tab, 0);
        app.prev_tab();
        assert_eq!(app.active_tab, 2);
        app.prev_tab();
        assert_eq!(app.active_tab, 1);
        app.prev_tab();
        assert_eq!(app.active_tab, 0);
    }

    #[test]
    fn tab_key_switches_tabs() {
        let mut app = App::new();
        app.tabs.push(TabState::new("a"));
        app.tabs.push(TabState::new("b"));

        assert_eq!(app.active_tab, 0);
        app.handle_event(Event::Key(make_key(KeyCode::Tab)));
        assert_eq!(app.active_tab, 1);
        app.handle_event(Event::Key(make_key(KeyCode::BackTab)));
        assert_eq!(app.active_tab, 0);
    }

    #[test]
    fn dir_tab_sub_tab_navigation() {
        let mut app = setup_app_with_dir_tab();

        // Verify we start on sub-tab 0
        let content = app.active_content_tab().unwrap();
        assert_eq!(content.label, "file1.log");
        assert_eq!(content.filtered_ids.len(), 5);

        // Press 'l' to go to next sub-tab
        app.handle_event(Event::Key(make_key(KeyCode::Char('l'))));
        let content = app.active_content_tab().unwrap();
        assert_eq!(content.label, "file2.log");
        assert_eq!(content.filtered_ids.len(), 3);

        // Press 'l' again wraps to first sub-tab
        app.handle_event(Event::Key(make_key(KeyCode::Char('l'))));
        let content = app.active_content_tab().unwrap();
        assert_eq!(content.label, "file1.log");

        // Press 'h' wraps to last sub-tab
        app.handle_event(Event::Key(make_key(KeyCode::Char('h'))));
        let content = app.active_content_tab().unwrap();
        assert_eq!(content.label, "file2.log");
    }

    #[test]
    fn dir_tab_source_event_routes_to_sub_tab() {
        let mut app = setup_app_with_dir_tab();

        // Send entries to sub-tab with source_id 11 (file2.log)
        app.handle_source_event(SourceEvent::NewEntries(
            11,
            vec![make_entry(Level::Error, "new error")],
        ));

        // Switch to sub-tab 1 (file2.log) and verify
        app.handle_event(Event::Key(make_key(KeyCode::Char('l'))));
        let content = app.active_content_tab().unwrap();
        assert_eq!(content.label, "file2.log");
        assert_eq!(content.filtered_ids.len(), 4); // was 3, now 4
    }

    #[test]
    fn dir_tab_new_file_adds_sub_tab() {
        let mut app = setup_app_with_dir_tab();

        // Simulate a new file being discovered
        app.handle_source_event(SourceEvent::NewFile {
            dir_source_id: 1,
            file_source_id: 42,
            path: PathBuf::from("/tmp/logs/file3.log"),
        });

        // The directory tab should now have 3 sub-tabs
        if let TabKind::Directory { sub_tabs, .. } = &app.tabs[0].kind {
            assert_eq!(sub_tabs.len(), 3);
            assert_eq!(sub_tabs[2].label, "file3.log");
            assert_eq!(sub_tabs[2].source_id, Some(42));
            assert!(sub_tabs[2].is_live);
        } else {
            panic!("expected directory tab");
        }
    }

    #[test]
    fn next_prev_tab_no_tabs() {
        let mut app = App::new();
        app.next_tab();
        assert_eq!(app.active_tab, 0);
        app.prev_tab();
        assert_eq!(app.active_tab, 0);
    }

    #[test]
    fn scroll_in_dir_tab_operates_on_sub_tab() {
        let mut app = setup_app_with_dir_tab();

        // Scroll down in the active sub-tab (file1.log with 5 entries)
        app.handle_event(Event::Key(make_key(KeyCode::Char('j'))));
        let content = app.active_content_tab().unwrap();
        assert_eq!(content.view.selected, 1);

        // The directory tab's own view should remain untouched
        assert_eq!(app.tabs[0].view.selected, 0);
    }

    #[test]
    fn command_filter_adds_field_filter() {
        let mut app = App::new();
        let mut tab = TabState::new("test");
        tab.push_entry(make_entry(Level::Info, "msg"));
        tab.refilter();
        app.tabs.push(tab);

        app.handle_event(Event::Key(make_key(KeyCode::Char(':'))));
        for ch in "filter target == test".chars() {
            app.handle_event(Event::Key(make_key(KeyCode::Char(ch))));
        }
        app.handle_event(Event::Key(make_key(KeyCode::Enter)));

        assert!(app.input_mode.is_normal());
        assert_eq!(app.active_content_tab().unwrap().field_filters.len(), 1);
    }

    #[test]
    fn command_clear_resets_all_filters() {
        let mut app = App::new();
        let mut tab = TabState::new("test");
        tab.push_entry(make_entry(Level::Info, "hello"));
        tab.push_entry(make_entry(Level::Warn, "world"));
        tab.refilter();
        app.tabs.push(tab);

        app.active_content_tab_mut()
            .unwrap()
            .set_search(Some("hello".to_string()));
        assert_eq!(app.active_content_tab().unwrap().filtered_ids.len(), 1);

        app.active_content_tab_mut()
            .unwrap()
            .toggle_level(Level::Warn);

        app.handle_event(Event::Key(make_key(KeyCode::Char(':'))));
        for ch in "clear".chars() {
            app.handle_event(Event::Key(make_key(KeyCode::Char(ch))));
        }
        app.handle_event(Event::Key(make_key(KeyCode::Enter)));

        let tab = app.active_content_tab().unwrap();
        assert!(tab.search_text.is_none());
        assert!(tab.field_filters.is_empty());
        assert!(tab.level_filter.is_all());
        assert_eq!(tab.filtered_ids.len(), 2);
    }

    #[test]
    fn command_search_applies_search() {
        let mut app = App::new();
        let mut tab = TabState::new("test");
        tab.push_entry(make_entry(Level::Info, "hello world"));
        tab.push_entry(make_entry(Level::Info, "goodbye world"));
        tab.refilter();
        app.tabs.push(tab);

        app.handle_event(Event::Key(make_key(KeyCode::Char(':'))));
        for ch in "search hello".chars() {
            app.handle_event(Event::Key(make_key(KeyCode::Char(ch))));
        }
        app.handle_event(Event::Key(make_key(KeyCode::Enter)));

        assert!(app.input_mode.is_normal());
        let tab = app.active_content_tab().unwrap();
        assert_eq!(tab.search_text.as_deref(), Some("hello"));
        assert_eq!(tab.filtered_ids.len(), 1);
    }

    #[test]
    fn filter_yak_lt_2_on_full_fixture() {
        let mut app = App::new();
        app.load_file(std::path::Path::new("tests/fixtures/full.log"))
            .unwrap();

        // Type :filter yak < 2
        app.handle_event(Event::Key(make_key(KeyCode::Char(':'))));
        for ch in "filter yak < 2".chars() {
            app.handle_event(Event::Key(make_key(KeyCode::Char(ch))));
        }
        app.handle_event(Event::Key(make_key(KeyCode::Enter)));

        let tab = app.active_content_tab().unwrap();
        assert_eq!(tab.field_filters.len(), 1, "filter should have been added");
        // Entries with span field yak=1 should match (yak < 2)
        // In full.log: lines with shave{yak=1} are indices 2 and 3
        assert!(
            tab.filtered_ids.len() > 0,
            "filter should match entries with yak=1 (which is < 2)"
        );
        assert_eq!(tab.filtered_ids.len(), 2, "exactly 2 entries have yak=1");
    }

    #[test]
    fn filter_yak_lt_2_on_json_fixture() {
        let mut app = App::new();
        app.load_file(std::path::Path::new("tests/fixtures/json.log"))
            .unwrap();

        app.handle_event(Event::Key(make_key(KeyCode::Char(':'))));
        for ch in "filter yak < 2".chars() {
            app.handle_event(Event::Key(make_key(KeyCode::Char(ch))));
        }
        app.handle_event(Event::Key(make_key(KeyCode::Enter)));

        let tab = app.active_content_tab().unwrap();
        assert_eq!(tab.field_filters.len(), 1);
        // JSON fixture: entries with span yak=1 are indices 2 and 3
        assert_eq!(tab.filtered_ids.len(), 2);
    }

    #[test]
    fn command_filter_invalid_dsl_is_ignored() {
        let mut app = setup_app_with_entries();
        let count_before = app.active_content_tab().unwrap().filtered_ids.len();

        app.handle_event(Event::Key(make_key(KeyCode::Char(':'))));
        for ch in "filter no_operator_here".chars() {
            app.handle_event(Event::Key(make_key(KeyCode::Char(ch))));
        }
        app.handle_event(Event::Key(make_key(KeyCode::Enter)));

        assert!(app.input_mode.is_normal());
        assert_eq!(
            app.active_content_tab().unwrap().filtered_ids.len(),
            count_before
        );
        assert!(app.active_content_tab().unwrap().field_filters.is_empty());
    }
}
