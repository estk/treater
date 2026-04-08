use super::view::ViewState;
use crate::filter::where_expr::WhereExpr;
use crate::model::entry::{Level, LogEntry};
use crate::model::span_tree::SpanTree;
use crate::model::store::{LogStore as _, VecStore};
use crate::query::QueryResult;
use crate::query::ast::{FilterTerm, LevelSet, Query, Stage};
use crate::source::SourceId;
use crate::state::span_view_state::SpanViewState;

pub enum TabKind {
    File,
    Stdin,
    Directory {
        sub_tabs: Vec<TabState>,
        active_sub_tab: usize,
    },
}

pub struct TabState {
    pub label: String,
    pub store: VecStore,
    pub view: ViewState,
    pub filtered_ids: Vec<usize>,
    /// Per-level counts of filtered entries, indexed by `Level::index()`.
    /// Order: [Trace, Debug, Info, Warn, Error].
    pub level_counts: [usize; 5],
    pub filter_dirty: bool,
    pub source_id: Option<SourceId>,
    /// True while a source is actively sending data.
    pub is_live: bool,
    pub kind: TabKind,
    pub span_tree: Option<SpanTree>,
    pub span_view_state: SpanViewState,
    /// Result of the last query pipeline execution (e.g., :stats).
    pub query_result: Option<QueryResult>,
    /// Unified DSL query — the single source of truth for all filtering and
    /// pipeline state.
    pub query: Query,
}

impl TabState {
    pub fn new(label: impl Into<String>) -> Self {
        Self {
            label: label.into(),
            store: VecStore::new(),
            view: ViewState::new(),
            filtered_ids: Vec::new(),
            level_counts: [0; 5],
            filter_dirty: true,
            source_id: None,
            is_live: false,
            kind: TabKind::File,
            span_tree: None,
            span_view_state: SpanViewState::new(),
            query_result: None,
            query: Query::default(),
        }
    }

    /// Returns the tab that holds viewable content: self for File/Stdin,
    /// or the active sub-tab for Directory.
    pub fn active_content_tab(&self) -> &TabState {
        match &self.kind {
            TabKind::File | TabKind::Stdin => self,
            TabKind::Directory {
                sub_tabs,
                active_sub_tab,
            } => sub_tabs.get(*active_sub_tab).unwrap_or(self),
        }
    }

    /// Mutable version of `active_content_tab`.
    ///
    /// Returns a mutable reference to the active sub-tab for Directory tabs,
    /// or self for File/Stdin tabs.
    pub fn active_content_tab_mut(&mut self) -> &mut TabState {
        // Copy the sub-tab index out to avoid holding a borrow on self.kind
        let sub_idx = match &self.kind {
            TabKind::Directory {
                sub_tabs,
                active_sub_tab,
            } if *active_sub_tab < sub_tabs.len() => Some(*active_sub_tab),
            _ => None,
        };
        match sub_idx {
            Some(idx) => {
                let TabKind::Directory { sub_tabs, .. } = &mut self.kind else {
                    unreachable!()
                };
                &mut sub_tabs[idx]
            }
            None => self,
        }
    }

    /// Add a sub-tab to a Directory tab. Panics if called on non-Directory tabs.
    pub fn add_sub_tab(&mut self, sub: TabState) {
        match &mut self.kind {
            TabKind::Directory { sub_tabs, .. } => {
                sub_tabs.push(sub);
            }
            _ => panic!("add_sub_tab called on non-Directory tab"),
        }
    }

    pub fn push_entry(&mut self, entry: LogEntry) {
        self.store.push(entry);
        self.filter_dirty = true;
    }

    /// Rebuild filtered_ids from the store using the current query filter.
    pub fn refilter(&mut self) {
        self.execute_query();
    }

    /// Execute the unified query against the store.
    pub fn execute_query(&mut self) {
        let predicates = match self.query.filter.compile() {
            Ok(p) => p,
            Err(_) => return,
        };

        self.filtered_ids = Vec::new();
        self.level_counts = [0; 5];

        for (id, entry) in self.store.iter() {
            if predicates.iter().all(|p| p.matches(entry)) {
                self.filtered_ids.push(id);
                self.level_counts[entry.level.index()] += 1;
            }
        }

        self.filter_dirty = false;

        // Clamp selected index to valid range
        if !self.filtered_ids.is_empty() {
            if self.view.selected >= self.filtered_ids.len() {
                self.view.selected = self.filtered_ids.len() - 1;
            }
        } else {
            self.view.selected = 0;
        }
    }

    /// Look up a LogEntry by its index in the filtered view.
    pub fn visible_entry(&self, idx: usize) -> Option<&LogEntry> {
        let store_id = self.filtered_ids.get(idx)?;
        self.store.get(*store_id)
    }

    // --- Query mutation helpers ---

    /// Toggle a specific log level in the query and refilter.
    pub fn toggle_level(&mut self, level: Level) {
        // Find existing Level term or create one
        let existing = self
            .query
            .filter
            .terms
            .iter_mut()
            .find(|t| matches!(t, FilterTerm::Level(_)));

        if let Some(FilterTerm::Level(set)) = existing {
            set.toggle(level);
            // If all levels are now enabled, remove the term entirely
            if set.is_all() {
                self.query
                    .filter
                    .terms
                    .retain(|t| !matches!(t, FilterTerm::Level(_)));
            }
        } else {
            // No existing level term — all were enabled. Create one with this level disabled.
            let mut set = LevelSet::all();
            set.toggle(level);
            self.query.filter.terms.insert(0, FilterTerm::Level(set));
        }

        self.filter_dirty = true;
        self.refilter();
    }

    /// Set search text in the query and refilter.
    pub fn set_search(&mut self, text: Option<String>) {
        // Remove existing text search terms
        self.query
            .filter
            .terms
            .retain(|t| !matches!(t, FilterTerm::TextSearch(_)));

        if let Some(text) = text
            && !text.is_empty()
        {
            // Insert after level term (if any), before other terms
            let insert_pos = self
                .query
                .filter
                .terms
                .iter()
                .position(|t| !matches!(t, FilterTerm::Level(_)))
                .unwrap_or(self.query.filter.terms.len());
            self.query
                .filter
                .terms
                .insert(insert_pos, FilterTerm::TextSearch(text));
        }

        self.filter_dirty = true;
        self.refilter();
    }

    /// Add a field filter (as a WhereExpr) to the query and refilter.
    pub fn add_field_filter_expr(&mut self, expr: WhereExpr) {
        self.query.filter.terms.push(FilterTerm::Expr(expr));
        self.filter_dirty = true;
        self.refilter();
    }

    /// Add a where expression to the query and refilter.
    pub fn add_where_expr(&mut self, expr: WhereExpr) {
        self.query.filter.terms.push(FilterTerm::Expr(expr));
        self.filter_dirty = true;
        self.refilter();
    }

    /// Add a pipeline stage to the query.
    pub fn add_stage(&mut self, stage: Stage) {
        self.query.stages.push(stage);
    }

    /// Clear all filters and pipeline stages, and refilter.
    pub fn clear_filters(&mut self) {
        self.query = Query::default();
        self.query_result = None;
        self.filter_dirty = true;
        self.refilter();
    }

    /// Remove a filter term or stage by combined index (0-based).
    /// Filter terms come first, then pipeline stages.
    pub fn clear_filter_by_index(&mut self, idx: usize) -> Result<(), String> {
        let num_terms = self.query.filter.terms.len();
        if idx < num_terms {
            self.query.filter.terms.remove(idx);
            self.filter_dirty = true;
            self.refilter();
            Ok(())
        } else if idx < num_terms + self.query.stages.len() {
            self.query.stages.remove(idx - num_terms);
            Ok(())
        } else {
            Err(format!(
                "no filter #{} (have {})",
                idx + 1,
                num_terms + self.query.stages.len()
            ))
        }
    }

    /// Exit table/aggregate view and return to log-centric mode.
    pub fn clear_query(&mut self) {
        self.query.stages.clear();
        self.query_result = None;
        self.view.mode = crate::state::view::ViewMode::LogCentric;
        self.view.selected = 0;
        self.view.scroll_offset = 0;
    }

    /// Returns true if any non-default filter is active.
    pub fn has_active_filters(&self) -> bool {
        self.query != Query::default() || self.query_result.is_some()
    }

    /// Get the current level set from the query, or all-levels if none specified.
    pub fn level_set(&self) -> LevelSet {
        self.query
            .filter
            .terms
            .iter()
            .find_map(|t| {
                if let FilterTerm::Level(set) = t {
                    Some(set.clone())
                } else {
                    None
                }
            })
            .unwrap_or_else(LevelSet::all)
    }

    /// Get the current search text from the query, if any.
    pub fn search_text(&self) -> Option<&str> {
        self.query.filter.terms.iter().find_map(|t| {
            if let FilterTerm::TextSearch(s) = t {
                Some(s.as_str())
            } else {
                None
            }
        })
    }

    /// Build (or rebuild) the span tree from the current store contents.
    pub fn build_span_tree(&mut self) {
        self.span_tree = Some(SpanTree::build_from_store(&self.store));
    }
}

#[cfg(test)]
mod tests {
    use crate::model::entry::FieldMap;

    use super::*;

    fn make_entry(level: Level, message: &str) -> LogEntry {
        LogEntry {
            timestamp: None,
            level,
            target: "test".to_string(),
            message: message.to_string(),
            fields: FieldMap::new(),
            spans: Vec::new(),
            source_location: None,
            raw: message.to_string(),
        }
    }

    #[test]
    fn refilter_shows_all_with_default_filters() {
        let mut tab = TabState::new("test");
        tab.push_entry(make_entry(Level::Info, "one"));
        tab.push_entry(make_entry(Level::Warn, "two"));
        tab.push_entry(make_entry(Level::Error, "three"));
        tab.refilter();

        assert_eq!(tab.filtered_ids.len(), 3);
        assert_eq!(tab.visible_entry(0).unwrap().message, "one");
        assert_eq!(tab.visible_entry(1).unwrap().message, "two");
        assert_eq!(tab.visible_entry(2).unwrap().message, "three");
    }

    #[test]
    fn toggle_level_filters_entries() {
        let mut tab = TabState::new("test");
        tab.push_entry(make_entry(Level::Info, "info msg"));
        tab.push_entry(make_entry(Level::Warn, "warn msg"));
        tab.push_entry(make_entry(Level::Error, "error msg"));
        tab.refilter();
        assert_eq!(tab.filtered_ids.len(), 3);

        tab.toggle_level(Level::Info);
        assert_eq!(tab.filtered_ids.len(), 2);
        assert_eq!(tab.visible_entry(0).unwrap().message, "warn msg");
        assert_eq!(tab.visible_entry(1).unwrap().message, "error msg");
    }

    #[test]
    fn search_filters_entries() {
        let mut tab = TabState::new("test");
        tab.push_entry(make_entry(Level::Info, "hello world"));
        tab.push_entry(make_entry(Level::Info, "goodbye world"));
        tab.push_entry(make_entry(Level::Info, "hello again"));
        tab.refilter();
        assert_eq!(tab.filtered_ids.len(), 3);

        tab.set_search(Some("hello".to_string()));
        assert_eq!(tab.filtered_ids.len(), 2);
        assert_eq!(tab.visible_entry(0).unwrap().message, "hello world");
        assert_eq!(tab.visible_entry(1).unwrap().message, "hello again");

        tab.set_search(None);
        assert_eq!(tab.filtered_ids.len(), 3);
    }

    #[test]
    fn combined_level_and_search_filter() {
        let mut tab = TabState::new("test");
        tab.push_entry(make_entry(Level::Info, "hello world"));
        tab.push_entry(make_entry(Level::Warn, "hello warning"));
        tab.push_entry(make_entry(Level::Info, "goodbye world"));
        tab.refilter();
        assert_eq!(tab.filtered_ids.len(), 3);

        tab.toggle_level(Level::Info);
        tab.set_search(Some("hello".to_string()));
        assert_eq!(tab.filtered_ids.len(), 1);
        assert_eq!(tab.visible_entry(0).unwrap().message, "hello warning");
    }

    #[test]
    fn selected_index_clamps_on_refilter() {
        let mut tab = TabState::new("test");
        tab.push_entry(make_entry(Level::Info, "one"));
        tab.push_entry(make_entry(Level::Warn, "two"));
        tab.push_entry(make_entry(Level::Error, "three"));
        tab.refilter();
        tab.view.selected = 2;

        // Filter down to 1 entry
        tab.toggle_level(Level::Warn);
        tab.toggle_level(Level::Error);
        assert_eq!(tab.filtered_ids.len(), 1);
        assert_eq!(tab.view.selected, 0);
    }

    #[test]
    fn visible_entry_out_of_bounds_returns_none() {
        let tab = TabState::new("test");
        assert!(tab.visible_entry(0).is_none());
    }

    #[test]
    fn query_string_reflects_level_toggle() {
        let mut tab = TabState::new("test");
        tab.toggle_level(Level::Info); // disable INFO
        let qs = tab.query.to_string();
        assert!(qs.contains("level IN"), "query string was: {qs}");
        assert!(
            !qs.contains("INFO"),
            "query string should not contain INFO: {qs}"
        );
    }

    #[test]
    fn query_string_reflects_search() {
        let mut tab = TabState::new("test");
        tab.set_search(Some("hello".to_string()));
        assert_eq!(tab.query.to_string(), "\"hello\"");

        tab.set_search(None);
        assert_eq!(tab.query.to_string(), "");
    }

    #[test]
    fn has_active_filters_with_default() {
        let tab = TabState::new("test");
        assert!(!tab.has_active_filters());
    }

    #[test]
    fn has_active_filters_with_level_toggle() {
        let mut tab = TabState::new("test");
        tab.toggle_level(Level::Debug);
        assert!(tab.has_active_filters());
    }

    #[test]
    fn clear_filters_resets_everything() {
        let mut tab = TabState::new("test");
        tab.push_entry(make_entry(Level::Info, "hello"));
        tab.toggle_level(Level::Warn);
        tab.set_search(Some("hello".to_string()));
        assert!(tab.has_active_filters());

        tab.clear_filters();
        assert!(!tab.has_active_filters());
        assert_eq!(tab.query, Query::default());
    }

    #[test]
    fn level_set_accessor() {
        let mut tab = TabState::new("test");
        let set = tab.level_set();
        assert!(set.is_all());

        tab.toggle_level(Level::Debug);
        let set = tab.level_set();
        assert!(!set.contains(Level::Debug));
        assert!(set.contains(Level::Info));
    }

    #[test]
    fn search_text_accessor() {
        let mut tab = TabState::new("test");
        assert_eq!(tab.search_text(), None);

        tab.set_search(Some("hello".to_string()));
        assert_eq!(tab.search_text(), Some("hello"));
    }
}
