use std::collections::HashSet;

use crate::model::span_tree::{SpanNodeId, SpanTree};

/// Represents a single visible row in the flattened span tree view.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SpanRow {
    /// A span node at a given indentation depth.
    SpanNode { id: SpanNodeId, depth: usize },
    /// A log entry under an expanded span, shown at a given indentation depth.
    Entry {
        store_id: usize,
        depth: usize,
        parent_span: SpanNodeId,
    },
}

pub struct SpanViewState {
    pub selected: usize,
    pub scroll_offset: usize,
    pub expanded: HashSet<SpanNodeId>,
}

impl SpanViewState {
    pub fn new() -> Self {
        Self {
            selected: 0,
            scroll_offset: 0,
            expanded: HashSet::new(),
        }
    }

    pub fn scroll_down(&mut self, total_rows: usize) {
        if total_rows == 0 {
            return;
        }
        if self.selected + 1 < total_rows {
            self.selected += 1;
        }
    }

    pub fn scroll_up(&mut self) {
        self.selected = self.selected.saturating_sub(1);
    }

    pub fn toggle_expand(&mut self, node_id: SpanNodeId) {
        if self.expanded.contains(&node_id) {
            self.expanded.remove(&node_id);
        } else {
            self.expanded.insert(node_id);
        }
    }

    pub fn expand_all(&mut self, tree: &SpanTree) {
        for (id, _) in tree.nodes.iter().enumerate() {
            self.expanded.insert(id);
        }
    }

    pub fn collapse_all(&mut self) {
        self.expanded.clear();
    }

    /// Flatten the tree into visible rows based on which nodes are expanded.
    pub fn flatten_visible(&self, tree: &SpanTree) -> Vec<SpanRow> {
        let mut rows = Vec::new();
        for &root_id in &tree.roots {
            self.flatten_node(tree, root_id, 0, &mut rows);
        }
        rows
    }

    fn flatten_node(
        &self,
        tree: &SpanTree,
        node_id: SpanNodeId,
        depth: usize,
        rows: &mut Vec<SpanRow>,
    ) {
        rows.push(SpanRow::SpanNode { id: node_id, depth });

        if self.expanded.contains(&node_id) {
            let node = tree.get_node(node_id);

            // Show child spans first
            for &child_id in &node.children {
                self.flatten_node(tree, child_id, depth + 1, rows);
            }

            // Then show direct entries
            for &store_id in &node.entry_ids {
                rows.push(SpanRow::Entry {
                    store_id,
                    depth: depth + 1,
                    parent_span: node_id,
                });
            }
        }
    }

    /// Ensure scroll_offset keeps the selected line visible within visible_height rows.
    pub fn clamp_scroll(&mut self, visible_height: usize) {
        if visible_height == 0 {
            return;
        }
        if self.selected < self.scroll_offset {
            self.scroll_offset = self.selected;
        }
        if self.selected >= self.scroll_offset + visible_height {
            self.scroll_offset = self.selected - visible_height + 1;
        }
    }
}

impl Default for SpanViewState {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use crate::model::entry::FieldMap;

    use crate::model::entry::{Level, LogEntry, SpanContext, Value};
    use crate::model::store::{LogStore as _, VecStore};

    use super::*;

    fn span(name: &str, fields: Vec<(&str, Value)>) -> SpanContext {
        SpanContext {
            name: name.to_string(),
            fields: fields
                .into_iter()
                .map(|(k, v)| (k.to_string(), v))
                .collect(),
        }
    }

    fn make_entry_with_spans(message: &str, spans: Vec<SpanContext>) -> LogEntry {
        LogEntry {
            timestamp: None,
            level: Level::Info,
            target: String::new(),
            message: message.to_string(),
            fields: FieldMap::new(),
            spans,
            source_location: None,
            raw: message.to_string(),
        }
    }

    fn build_test_tree() -> (VecStore, SpanTree) {
        let mut store = VecStore::new();
        // Entry 0: outer -> direct event
        store.push(make_entry_with_spans(
            "outer event",
            vec![span("outer", vec![])],
        ));
        // Entry 1: outer -> inner -> event
        store.push(make_entry_with_spans(
            "inner event",
            vec![span("outer", vec![]), span("inner", vec![])],
        ));
        let tree = SpanTree::build_from_store(&store);
        (store, tree)
    }

    #[test]
    fn collapsed_tree_shows_only_roots() {
        let (_store, tree) = build_test_tree();
        let state = SpanViewState::new();
        let rows = state.flatten_visible(&tree);

        assert_eq!(rows.len(), 1);
        assert_eq!(
            rows[0],
            SpanRow::SpanNode {
                id: tree.roots[0],
                depth: 0
            }
        );
    }

    #[test]
    fn expand_root_shows_children_and_entries() {
        let (_store, tree) = build_test_tree();
        let mut state = SpanViewState::new();
        state.toggle_expand(tree.roots[0]);

        let rows = state.flatten_visible(&tree);
        // outer (expanded) -> inner (collapsed) -> entry 0
        assert_eq!(rows.len(), 3);
        assert_eq!(
            rows[0],
            SpanRow::SpanNode {
                id: tree.roots[0],
                depth: 0
            }
        );
        // Child span "inner"
        let inner_id = tree.get_node(tree.roots[0]).children[0];
        assert_eq!(
            rows[1],
            SpanRow::SpanNode {
                id: inner_id,
                depth: 1
            }
        );
        // Direct entry of "outer"
        assert_eq!(
            rows[2],
            SpanRow::Entry {
                store_id: 0,
                depth: 1,
                parent_span: tree.roots[0],
            }
        );
    }

    #[test]
    fn expand_all_shows_everything() {
        let (_store, tree) = build_test_tree();
        let mut state = SpanViewState::new();
        state.expand_all(&tree);

        let rows = state.flatten_visible(&tree);
        // outer -> inner -> entry1 (inner's entry) -> entry0 (outer's direct entry)
        assert_eq!(rows.len(), 4);
    }

    #[test]
    fn collapse_all_hides_everything() {
        let (_store, tree) = build_test_tree();
        let mut state = SpanViewState::new();
        state.expand_all(&tree);
        state.collapse_all();

        let rows = state.flatten_visible(&tree);
        assert_eq!(rows.len(), 1); // only root
    }

    #[test]
    fn scroll_down_up_navigation() {
        let mut state = SpanViewState::new();
        assert_eq!(state.selected, 0);

        state.scroll_down(5);
        assert_eq!(state.selected, 1);

        state.scroll_down(5);
        assert_eq!(state.selected, 2);

        state.scroll_up();
        assert_eq!(state.selected, 1);

        state.scroll_up();
        assert_eq!(state.selected, 0);

        // Should not go below 0
        state.scroll_up();
        assert_eq!(state.selected, 0);
    }

    #[test]
    fn scroll_down_clamps_at_end() {
        let mut state = SpanViewState::new();
        state.selected = 4;
        state.scroll_down(5);
        assert_eq!(state.selected, 4); // stays at last
    }

    #[test]
    fn scroll_down_noop_when_empty() {
        let mut state = SpanViewState::new();
        state.scroll_down(0);
        assert_eq!(state.selected, 0);
    }

    #[test]
    fn toggle_expand_toggles() {
        let mut state = SpanViewState::new();
        assert!(!state.expanded.contains(&0));
        state.toggle_expand(0);
        assert!(state.expanded.contains(&0));
        state.toggle_expand(0);
        assert!(!state.expanded.contains(&0));
    }

    #[test]
    fn clamp_scroll_follows_selection() {
        let mut state = SpanViewState::new();
        state.selected = 15;
        state.scroll_offset = 0;
        state.clamp_scroll(10);
        assert_eq!(state.scroll_offset, 6);

        state.selected = 2;
        state.scroll_offset = 5;
        state.clamp_scroll(10);
        assert_eq!(state.scroll_offset, 2);
    }
}
