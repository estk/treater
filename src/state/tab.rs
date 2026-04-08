use super::view::ViewState;
use crate::filter::field::FieldFilter;
use crate::filter::level::LevelFilter;
use crate::filter::predicate::FilterPredicate as _;
use crate::filter::search::SearchFilter;
use crate::filter::where_expr::WhereExpr;
use crate::model::entry::{Level, LogEntry};
use crate::model::span_tree::SpanTree;
use crate::model::store::{LogStore as _, VecStore};
use crate::query::QueryResult;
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
    pub level_filter: LevelFilter,
    pub search_text: Option<String>,
    pub field_filters: Vec<FieldFilter>,
    pub where_exprs: Vec<WhereExpr>,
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
}

impl TabState {
    pub fn new(label: impl Into<String>) -> Self {
        Self {
            label: label.into(),
            store: VecStore::new(),
            view: ViewState::new(),
            level_filter: LevelFilter::all(),
            search_text: None,
            field_filters: Vec::new(),
            where_exprs: Vec::new(),
            filtered_ids: Vec::new(),
            level_counts: [0; 5],
            filter_dirty: true,
            source_id: None,
            is_live: false,
            kind: TabKind::File,
            span_tree: None,
            span_view_state: SpanViewState::new(),
            query_result: None,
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

    /// Rebuild filtered_ids from the store using the current level_filter, search_text,
    /// and field_filters.
    pub fn refilter(&mut self) {
        let search_filter = self
            .search_text
            .as_ref()
            .filter(|s| !s.is_empty())
            .map(|s| SearchFilter::text(s, false));

        self.filtered_ids = Vec::new();
        self.level_counts = [0; 5];

        for (id, entry) in self.store.iter() {
            if !self.level_filter.matches(entry) {
                continue;
            }
            if let Some(ref sf) = search_filter
                && !sf.matches(entry)
            {
                continue;
            }
            if !self.field_filters.iter().all(|ff| ff.matches(entry)) {
                continue;
            }
            if !self.where_exprs.iter().all(|w| w.matches(entry)) {
                continue;
            }
            self.filtered_ids.push(id);
            self.level_counts[entry.level.index()] += 1;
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

    /// Toggle a specific log level and refilter.
    pub fn toggle_level(&mut self, level: Level) {
        self.level_filter.toggle(level);
        self.filter_dirty = true;
        self.refilter();
    }

    /// Set search text and refilter.
    pub fn set_search(&mut self, text: Option<String>) {
        self.search_text = text;
        self.filter_dirty = true;
        self.refilter();
    }

    /// Add a field filter and refilter.
    pub fn add_field_filter(&mut self, filter: FieldFilter) {
        self.field_filters.push(filter);
        self.filter_dirty = true;
        self.refilter();
    }

    /// Clear all filters (search_text, field_filters, where_exprs, level_filter) and refilter.
    pub fn clear_filters(&mut self) {
        self.search_text = None;
        self.field_filters.clear();
        self.where_exprs.clear();
        self.level_filter = LevelFilter::all();
        self.query_result = None;
        self.filter_dirty = true;
        self.refilter();
    }

    /// Exit table/aggregate view and return to log-centric mode.
    pub fn clear_query(&mut self) {
        self.query_result = None;
        self.view.mode = crate::state::view::ViewMode::LogCentric;
        self.view.selected = 0;
        self.view.scroll_offset = 0;
    }

    /// Returns true if any non-default filter is active.
    pub fn has_active_filters(&self) -> bool {
        !self.level_filter.is_all()
            || self.search_text.is_some()
            || !self.field_filters.is_empty()
            || !self.where_exprs.is_empty()
            || self.query_result.is_some()
    }

    /// Add a where expression and refilter.
    pub fn add_where_expr(&mut self, expr: WhereExpr) {
        self.where_exprs.push(expr);
        self.filter_dirty = true;
        self.refilter();
    }

    /// Build (or rebuild) the span tree from the current store contents.
    pub fn build_span_tree(&mut self) {
        self.span_tree = Some(SpanTree::build_from_store(&self.store));
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use super::*;

    fn make_entry(level: Level, message: &str) -> LogEntry {
        LogEntry {
            timestamp: None,
            level,
            target: "test".to_string(),
            message: message.to_string(),
            fields: BTreeMap::new(),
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
}
