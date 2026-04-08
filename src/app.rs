use std::path::{Path, PathBuf};

use crossterm::event::{Event, KeyCode, KeyEvent, KeyModifiers};
use ratatui::Frame;
use ratatui::layout::{Constraint, Layout};

use tokio::sync::mpsc;

use crate::filter::where_expr::WhereExpr;
use crate::model::entry::Level;
use crate::parse;
use crate::query::PipelineStage as _;
use crate::query::ast::FilterTerm;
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

/// State for Tab-cycling completion in query edit mode.
#[derive(Debug, Clone)]
pub struct CompletionState {
    pub candidates: Vec<String>,
    pub index: usize,
    /// Byte position in the input where the completed word starts.
    pub insert_pos: usize,
    /// The original prefix the user typed (before any completion was applied).
    pub prefix_len: usize,
}

pub struct App {
    pub tabs: Vec<TabState>,
    pub active_tab: usize,
    pub input_mode: InputMode,
    pub should_quit: bool,
    pub source_tx: Option<mpsc::Sender<SourceEvent>>,
    pub empty_state_message: Option<String>,
    /// Transient status message shown in the status bar (e.g., error feedback).
    pub status_message: Option<String>,
    /// Preserved copy of the last status message for `:error` / `!` recall.
    pub last_status_message: Option<String>,
    /// Persistent query error shown in status bar until query is fixed or cleared.
    pub query_error: Option<String>,
    /// Command history for `:` commands.
    pub command_history: Vec<String>,
    /// Current position in command history (when browsing with Up/Down).
    pub history_cursor: Option<usize>,
    /// Tab-completion state for query edit mode.
    pub completion: Option<CompletionState>,
    /// Query edit history (for Up/Down browsing in QueryEdit mode).
    pub query_history: Vec<String>,
    /// Current position in query history.
    pub query_history_cursor: Option<usize>,
    /// Scroll offset for the help overlay.
    pub help_scroll: usize,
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
            help_scroll: 0,
            last_status_message: None,
            query_error: None,
            completion: None,
            query_history: Vec::new(),
            query_history_cursor: None,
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
        // Preserve status message for `:error` recall, then clear it
        if self.status_message.is_some() {
            self.last_status_message.clone_from(&self.status_message);
        }
        self.status_message = None;
        match &self.input_mode {
            InputMode::Normal => self.handle_normal_key(key),
            InputMode::Search { .. } => self.handle_search_key(key),
            InputMode::Command { .. } => self.handle_command_key(key),
            InputMode::QueryEdit { .. } => self.handle_query_edit_key(key),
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
            // Quit via :q command only (no bare 'q' shortcut)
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
            KeyCode::Char('e') => {
                self.query_error = None;
                let prefill = self
                    .active_content_tab()
                    .map(|tab| tab.query.to_string())
                    .unwrap_or_default();
                let cursor = prefill.len();
                let error = crate::query::ast::Query::parse(&prefill).err();
                self.input_mode = InputMode::QueryEdit {
                    input: prefill,
                    cursor,
                    error,
                };
                true
            }
            KeyCode::Char('?') => {
                self.help_scroll = 0;
                self.input_mode = InputMode::Help;
                true
            }
            KeyCode::Char('!') => {
                self.status_message = self.last_status_message.clone();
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
            KeyCode::Char('?') | KeyCode::Esc => {
                self.input_mode = InputMode::Normal;
                true
            }
            KeyCode::Char('j') | KeyCode::Down => {
                self.help_scroll = self.help_scroll.saturating_add(1);
                true
            }
            KeyCode::Char('k') | KeyCode::Up => {
                self.help_scroll = self.help_scroll.saturating_sub(1);
                true
            }
            KeyCode::Char('d') if key.modifiers.contains(KeyModifiers::CONTROL) => {
                self.help_scroll = self.help_scroll.saturating_add(10);
                true
            }
            KeyCode::PageDown => {
                self.help_scroll = self.help_scroll.saturating_add(20);
                true
            }
            KeyCode::Char('u') if key.modifiers.contains(KeyModifiers::CONTROL) => {
                self.help_scroll = self.help_scroll.saturating_sub(10);
                true
            }
            KeyCode::PageUp => {
                self.help_scroll = self.help_scroll.saturating_sub(20);
                true
            }
            KeyCode::Char('g') => {
                self.help_scroll = 0;
                true
            }
            KeyCode::Char('G') => {
                self.help_scroll = usize::MAX;
                true
            }
            _ => false,
        }
    }

    fn handle_query_edit_key(&mut self, key: KeyEvent) -> bool {
        if let Some(handled) = self.handle_input_navigation(&key) {
            return handled;
        }
        match key.code {
            KeyCode::Esc => {
                // Persist query error so it's visible after exiting edit mode
                if let InputMode::QueryEdit { error, .. } = &self.input_mode {
                    self.query_error = error
                        .as_ref()
                        .map(|e| format!("query error: {}", e.message));
                }
                self.input_mode = InputMode::Normal;
                true
            }
            KeyCode::Enter => {
                let query_text = self.input_mode.input_text().map(|s| s.to_string());
                if let Some(text) = query_text {
                    // Save to query history (dedup consecutive)
                    if !text.trim().is_empty()
                        && self.query_history.last().map(|s| s.as_str()) != Some(text.trim())
                    {
                        self.query_history.push(text.trim().to_string());
                    }
                    self.query_history_cursor = None;

                    if let Some(msg) = self.apply_dsl_query(&text) {
                        self.status_message = Some(msg.clone());
                        self.query_error = Some(msg);
                    } else {
                        self.query_error = None;
                    }
                }
                self.input_mode = InputMode::Normal;
                true
            }
            KeyCode::Up => {
                self.query_history_prev();
                self.revalidate_query_edit();
                true
            }
            KeyCode::Down => {
                self.query_history_next();
                self.revalidate_query_edit();
                true
            }
            KeyCode::Tab => {
                self.handle_tab_completion();
                true
            }
            KeyCode::Backspace => {
                self.completion = None;
                self.input_mode.delete_char();
                self.revalidate_query_edit();
                true
            }
            KeyCode::Char(c) => {
                self.completion = None;
                self.input_mode.insert_char(c);
                self.revalidate_query_edit();
                true
            }
            _ => false,
        }
    }

    /// Re-parse the query edit input and update the inline error.
    fn revalidate_query_edit(&mut self) {
        if let InputMode::QueryEdit { input, error, .. } = &mut self.input_mode {
            let trimmed = input.trim();
            *error = if trimmed.is_empty() {
                None
            } else {
                crate::query::ast::Query::parse(trimmed).err()
            };
        }
    }

    fn handle_tab_completion(&mut self) {
        let (input, cursor) = match &self.input_mode {
            InputMode::QueryEdit { input, cursor, .. } => (input.clone(), *cursor),
            _ => return,
        };

        if let Some(ref mut state) = self.completion {
            // Cycling: undo the previous completion, apply the next one
            state.index = (state.index + 1) % state.candidates.len();
            let candidate = &state.candidates[state.index];
            let mut new_input = input[..state.insert_pos].to_string();
            new_input.push_str(candidate);
            new_input.push_str(&input[state.insert_pos + state.prefix_len..]);
            let new_cursor = state.insert_pos + candidate.len();
            state.prefix_len = candidate.len();
            self.input_mode = InputMode::QueryEdit {
                input: new_input,
                cursor: new_cursor,
                error: None,
            };
        } else {
            // First Tab: compute candidates from the active tab's store
            let empty_store = crate::model::store::VecStore::new();
            let store = self
                .active_content_tab()
                .map(|t| &t.store)
                .unwrap_or(&empty_store);
            let candidates = crate::query::complete::completions(&input, cursor, store);
            if candidates.is_empty() {
                return;
            }
            let insert_pos = crate::query::complete::prefix_start(&input, cursor);

            // Apply first candidate
            let first = candidates[0].clone();
            let mut new_input = input[..insert_pos].to_string();
            new_input.push_str(&first);
            new_input.push_str(&input[cursor..]);
            let new_cursor = insert_pos + first.len();
            let first_len = first.len();

            self.completion = Some(CompletionState {
                candidates,
                index: 0,
                insert_pos,
                prefix_len: first_len,
            });
            self.input_mode = InputMode::QueryEdit {
                input: new_input,
                cursor: new_cursor,
                error: None,
            };
        }
        self.revalidate_query_edit();
    }

    fn query_history_prev(&mut self) {
        if self.query_history.is_empty() {
            return;
        }
        let new_cursor = match self.query_history_cursor {
            None => self.query_history.len() - 1,
            Some(0) => 0,
            Some(n) => n - 1,
        };
        self.query_history_cursor = Some(new_cursor);
        let q = self.query_history[new_cursor].clone();
        let cursor = q.len();
        self.input_mode = InputMode::QueryEdit {
            input: q,
            cursor,
            error: None,
        };
    }

    fn query_history_next(&mut self) {
        let Some(current) = self.query_history_cursor else {
            return;
        };
        if current + 1 >= self.query_history.len() {
            self.query_history_cursor = None;
            self.input_mode = InputMode::QueryEdit {
                input: String::new(),
                cursor: 0,
                error: None,
            };
        } else {
            let new_cursor = current + 1;
            self.query_history_cursor = Some(new_cursor);
            let q = self.query_history[new_cursor].clone();
            let cursor = q.len();
            self.input_mode = InputMode::QueryEdit {
                input: q,
                cursor,
                error: None,
            };
        }
    }

    /// Parse a DSL string and apply it as the current tab's query.
    /// Returns an error message if parsing or execution fails.
    fn apply_dsl_query(&mut self, dsl: &str) -> Option<String> {
        let dsl = dsl.trim();
        if dsl.is_empty() {
            if let Some(tab) = self.active_content_tab_mut() {
                tab.clear_filters();
            }
            return None;
        }

        match crate::query::ast::Query::parse(dsl) {
            Ok(query) => {
                if let Some(tab) = self.active_content_tab_mut() {
                    tab.query = query;
                    tab.filter_dirty = true;
                    tab.refilter();

                    if !tab.query.stages.is_empty() {
                        let pre_pipeline_count = tab.filtered_ids.len();
                        match tab.query.compile_stages() {
                            Ok(pipeline) => {
                                let ids = tab.filtered_ids.clone();
                                match pipeline.execute(ids, &tab.store) {
                                    Ok(result) => match result {
                                        crate::query::QueryResult::Aggregate(table) => {
                                            tab.view.mode = crate::state::view::ViewMode::Table;
                                            tab.view.selected = 0;
                                            tab.view.scroll_offset = 0;
                                            tab.query_result =
                                                Some(crate::query::QueryResult::Aggregate(table));
                                        }
                                        crate::query::QueryResult::Entries(ids) => {
                                            let post_count = ids.len();
                                            tab.filtered_ids = ids;
                                            tab.view.selected = 0;
                                            tab.view.scroll_offset = 0;
                                            if post_count == 0 && pre_pipeline_count > 0 {
                                                let field_hint =
                                                    diagnose_missing_fields(&tab.query, &tab.store);
                                                return Some(format!(
                                                    "pipeline matched 0 of {pre_pipeline_count} entries{field_hint}"
                                                ));
                                            }
                                        }
                                    },
                                    Err(e) => return Some(format!("query error: {e}")),
                                }
                            }
                            Err(e) => return Some(e.message),
                        }
                    }
                }
                None
            }
            Err(e) => Some(format!("query error: {e}")),
        }
    }

    /// Handle navigation keys shared by all text input modes (Search, Command, QueryEdit).
    /// Returns Some(true) if handled, None if not a navigation key.
    fn handle_input_navigation(&mut self, key: &KeyEvent) -> Option<bool> {
        match key.code {
            KeyCode::Left if key.modifiers.contains(KeyModifiers::ALT) => {
                self.input_mode.cursor_word_left();
                Some(true)
            }
            KeyCode::Right if key.modifiers.contains(KeyModifiers::ALT) => {
                self.input_mode.cursor_word_right();
                Some(true)
            }
            KeyCode::Left => {
                self.input_mode.cursor_left();
                Some(true)
            }
            KeyCode::Right => {
                self.input_mode.cursor_right();
                Some(true)
            }
            KeyCode::Home => {
                self.input_mode.cursor_home();
                Some(true)
            }
            KeyCode::End => {
                self.input_mode.cursor_end();
                Some(true)
            }
            _ => None,
        }
    }

    fn handle_search_key(&mut self, key: KeyEvent) -> bool {
        if let Some(handled) = self.handle_input_navigation(&key) {
            return handled;
        }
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
        if let Some(handled) = self.handle_input_navigation(&key) {
            return handled;
        }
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

        if cmd == "q" || cmd == "quit" {
            self.should_quit = true;
        } else if cmd == "clear" {
            if let Some(tab) = self.active_content_tab_mut() {
                tab.clear_filters();
            }
        } else if let Some(rest) = cmd.strip_prefix("clear ") {
            // :clear N — remove a specific filter/stage by combined index (1-based).
            match rest.trim().parse::<usize>() {
                Ok(n) if n >= 1 => {
                    if let Some(tab) = self.active_content_tab_mut()
                        && let Err(msg) = tab.clear_filter_by_index(n - 1)
                    {
                        self.status_message = Some(msg);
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
                                tab.query
                                    .filter
                                    .terms
                                    .retain(|t| !matches!(t, FilterTerm::Level(_)));
                                tab.filter_dirty = true;
                                tab.refilter();
                            }
                        }
                        "where" => {
                            if let Some(tab) = self.active_content_tab_mut() {
                                tab.query
                                    .filter
                                    .terms
                                    .retain(|t| !matches!(t, FilterTerm::Expr(_)));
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
            match WhereExpr::parse(rest) {
                Ok(expr) => {
                    if let Some(tab) = self.active_content_tab_mut() {
                        tab.add_field_filter_expr(expr);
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
        } else if let Some(rest) = cmd.strip_prefix("query ") {
            let dsl = rest.trim();
            if dsl.is_empty() {
                self.status_message = Some("query: expected DSL expression".to_string());
            } else if let Some(msg) = self.apply_dsl_query(dsl) {
                self.status_message = Some(msg.clone());
                self.query_error = Some(msg);
            } else {
                self.query_error = None;
            }
        } else if cmd == "error" || cmd == "err" {
            self.status_message = self
                .last_status_message
                .clone()
                .or_else(|| Some("no recent messages".to_string()));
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
                render_help(frame, area, self.help_scroll);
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

        let detail_open = self
            .active_content_tab()
            .is_some_and(|tab| tab.view.detail_open);

        let in_query_edit = matches!(&self.input_mode, InputMode::QueryEdit { .. });
        let filter_bar_height: u16 = if in_query_edit || self.query_error.is_some() {
            2
        } else {
            1
        };

        let chunks = if detail_open {
            Layout::vertical([
                Constraint::Length(1),                 // tab bar
                Constraint::Percentage(50),            // log view
                Constraint::Min(3),                    // detail pane
                Constraint::Length(filter_bar_height), // filter bar
                Constraint::Length(1),                 // status/search/command bar
            ])
            .split(area)
        } else {
            Layout::vertical([
                Constraint::Length(1),                 // tab bar
                Constraint::Min(3),                    // log view
                Constraint::Length(0),                 // detail pane (hidden)
                Constraint::Length(filter_bar_height), // filter bar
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

            let edit_state = match &self.input_mode {
                InputMode::QueryEdit {
                    input,
                    cursor,
                    error,
                } => Some(crate::ui::filter_bar::QueryEditState {
                    input: input.as_str(),
                    cursor: *cursor,
                    error: error.as_ref(),
                }),
                _ => None,
            };
            render_filter_bar(
                frame,
                chunks[3],
                tab,
                edit_state,
                self.query_error.as_deref(),
            );
        }

        match &self.input_mode {
            InputMode::Search { input, cursor } => {
                render_search_bar(frame, chunks[4], input, *cursor);
            }
            InputMode::Command { input, cursor } => {
                render_command_bar(frame, chunks[4], input, *cursor);
            }
            InputMode::Normal
            | InputMode::FileBrowser(_)
            | InputMode::Help
            | InputMode::QueryEdit { .. } => {
                render_status_bar(frame, chunks[4], self);
            }
        }

        // File browser overlay (rendered on top of everything)
        if let InputMode::FileBrowser(ref state) = self.input_mode {
            render_file_browser(frame, area, state);
        }

        // Help overlay (rendered on top of everything)
        if matches!(self.input_mode, InputMode::Help) {
            render_help(frame, area, self.help_scroll);
        }
    }
}

impl Default for App {
    fn default() -> Self {
        Self::new()
    }
}

/// Check if any field names referenced in pipeline where-stages are absent
/// from the log store. Returns a hint string for the error message.
fn diagnose_missing_fields(
    query: &crate::query::ast::Query,
    store: &crate::model::store::VecStore,
) -> String {
    let mut referenced_fields: Vec<String> = Vec::new();
    for stage in &query.stages {
        if let crate::query::ast::Stage::Where(args, _) = stage
            && let Ok(expr) = WhereExpr::parse(args)
        {
            collect_expr_fields(&expr, &mut referenced_fields);
        }
    }
    if referenced_fields.is_empty() {
        return String::new();
    }

    // Sample up to 100 entries to check which fields exist
    let sample: Vec<_> = store.iter().take(100).map(|(_, e)| e).collect();
    if sample.is_empty() {
        return String::new();
    }

    let mut missing: Vec<&str> = Vec::new();
    for field in &referenced_fields {
        if matches!(field.as_str(), "level" | "target" | "message") {
            continue;
        }
        let found = sample.iter().any(|entry| {
            entry.fields.get(field.as_str()).is_some()
                || entry
                    .spans
                    .iter()
                    .any(|s| s.fields.get(field.as_str()).is_some())
        });
        if !found {
            missing.push(field);
        }
    }

    if missing.is_empty() {
        String::new()
    } else {
        let fields = missing.join(", ");
        format!(" — field(s) not found in any entry: {fields}")
    }
}

fn collect_expr_fields(expr: &WhereExpr, out: &mut Vec<String>) {
    match expr {
        WhereExpr::Comparison { field, .. } => {
            out.push(field.clone());
        }
        WhereExpr::And(lhs, rhs) | WhereExpr::Or(lhs, rhs) => {
            collect_expr_fields(lhs, out);
            collect_expr_fields(rhs, out);
        }
        WhereExpr::Not(inner) => {
            collect_expr_fields(inner, out);
        }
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
            fields: crate::model::entry::FieldMap::new(),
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
    fn q_key_does_not_quit() {
        let mut app = setup_app_with_entries();
        app.handle_event(Event::Key(make_key(KeyCode::Char('q'))));
        assert!(!app.should_quit);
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
        assert!(app.active_content_tab().unwrap().has_active_filters());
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
        assert!(tab.search_text().is_none());
        assert!(!tab.has_active_filters());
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
        assert_eq!(tab.search_text(), Some("hello"));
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
        assert!(tab.has_active_filters(), "filter should have been added");
        // Entries with span field yak=1 should match (yak < 2)
        // In full.log: lines with shave{yak=1} are indices 2 and 3
        assert!(
            !tab.filtered_ids.is_empty(),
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
        assert!(tab.has_active_filters());
        // JSON fixture: entries with span yak=1 are indices 2 and 3
        assert_eq!(tab.filtered_ids.len(), 2);
    }

    #[test]
    fn command_query_dsl_replaces_filter() {
        let mut app = setup_app_with_entries();
        assert_eq!(app.active_content_tab().unwrap().filtered_ids.len(), 20);

        // Type :query "msg 0" — should filter to entries containing "msg 0"
        app.handle_event(Event::Key(make_key(KeyCode::Char(':'))));
        for ch in r#"query "msg 0""#.chars() {
            app.handle_event(Event::Key(make_key(KeyCode::Char(ch))));
        }
        app.handle_event(Event::Key(make_key(KeyCode::Enter)));

        let tab = app.active_content_tab().unwrap();
        assert!(tab.has_active_filters());
        assert_eq!(tab.filtered_ids.len(), 1);
        assert_eq!(tab.query.to_string(), r#""msg 0""#);
    }

    #[test]
    fn command_query_invalid_shows_error() {
        let mut app = setup_app_with_entries();

        app.handle_event(Event::Key(make_key(KeyCode::Char(':'))));
        for ch in "query | unknownstage foo".chars() {
            app.handle_event(Event::Key(make_key(KeyCode::Char(ch))));
        }
        app.handle_event(Event::Key(make_key(KeyCode::Enter)));

        assert!(app.status_message.is_some());
    }

    #[test]
    fn query_pipeline_where_filters_entries() {
        let mut app = setup_app_with_entries();
        assert_eq!(app.active_content_tab().unwrap().filtered_ids.len(), 20);

        // Use a pipeline where stage: "msg 1" matches entries, then
        // | where message contains "msg 1" should keep only those with "msg 1" in message
        app.handle_event(Event::Key(make_key(KeyCode::Char(':'))));
        for ch in r#"query | where message contains "msg 1""#.chars() {
            app.handle_event(Event::Key(make_key(KeyCode::Char(ch))));
        }
        app.handle_event(Event::Key(make_key(KeyCode::Enter)));

        let tab = app.active_content_tab().unwrap();
        // "msg 1", "msg 10", "msg 11", ..., "msg 19" = 11 entries
        assert_eq!(tab.filtered_ids.len(), 11);
    }

    #[test]
    fn query_pipeline_where_missing_field_shows_diagnostic() {
        let mut app = setup_app_with_entries();

        app.handle_event(Event::Key(make_key(KeyCode::Char(':'))));
        for ch in r#"query | where nonexistent_field == "foo""#.chars() {
            app.handle_event(Event::Key(make_key(KeyCode::Char(ch))));
        }
        app.handle_event(Event::Key(make_key(KeyCode::Enter)));

        // Should have 0 filtered entries
        assert_eq!(app.active_content_tab().unwrap().filtered_ids.len(), 0);
        // Should show diagnostic mentioning the missing field
        let msg = app
            .status_message
            .as_ref()
            .expect("should have status message");
        assert!(
            msg.contains("nonexistent_field"),
            "diagnostic should mention the missing field, got: {msg}"
        );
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
        assert!(!app.active_content_tab().unwrap().has_active_filters());
    }
}
