use std::collections::BTreeMap;

use crate::model::entry::Value;
use crate::model::store::VecStore;

pub type SpanNodeId = usize;

#[derive(Debug)]
pub struct SpanNode {
    pub name: String,
    /// Merged fields from all occurrences of this span.
    pub fields: BTreeMap<String, Vec<Value>>,
    pub children: Vec<SpanNodeId>,
    pub parent: Option<SpanNodeId>,
    /// IDs of log entries that occurred directly within this span (not in children).
    pub entry_ids: Vec<usize>,
    /// Total count of entries in this span and all descendants.
    pub total_entry_count: usize,
}

impl SpanNode {
    /// Summarize field values for display.
    ///
    /// For integer ranges, shows "min-max". For small sets, shows comma-separated values.
    /// For single values, shows just the value.
    pub fn field_summary(&self, field_name: &str) -> String {
        let Some(values) = self.fields.get(field_name) else {
            return String::new();
        };
        if values.is_empty() {
            return String::new();
        }
        if values.len() == 1 {
            return values[0].to_string();
        }

        // Try integer range summary
        let as_ints: Option<Vec<i64>> = values
            .iter()
            .map(|v| match v {
                Value::Integer(n) => Some(*n),
                _ => None,
            })
            .collect();

        if let Some(ints) = as_ints {
            let min = ints.iter().copied().min().unwrap();
            let max = ints.iter().copied().max().unwrap();
            if min == max {
                return min.to_string();
            }
            return format!("{min}-{max}");
        }

        // Fall back to comma-separated list (capped for readability)
        const MAX_DISPLAY: usize = 5;
        let displayed: Vec<String> = values
            .iter()
            .take(MAX_DISPLAY)
            .map(|v| v.to_string())
            .collect();
        if values.len() > MAX_DISPLAY {
            format!("{}, ...", displayed.join(", "))
        } else {
            displayed.join(", ")
        }
    }
}

#[derive(Debug)]
pub struct SpanTree {
    pub roots: Vec<SpanNodeId>,
    pub nodes: Vec<SpanNode>,
}

impl SpanTree {
    /// Build a span tree from all entries in a VecStore.
    ///
    /// Walks each entry's `spans` vec (root-to-leaf). At each level, finds or creates
    /// a child node matching the span name. The leaf span gets the entry added to
    /// its `entry_ids`.
    pub fn build_from_store(store: &VecStore) -> SpanTree {
        let mut tree = SpanTree {
            roots: Vec::new(),
            nodes: Vec::new(),
        };

        for (entry_id, entry) in store.iter() {
            if entry.spans.is_empty() {
                // Entries without span context are not included in the span tree
                continue;
            }

            let mut current_parent: Option<SpanNodeId> = None;

            for (depth, span_ctx) in entry.spans.iter().enumerate() {
                let siblings = match current_parent {
                    None => &tree.roots,
                    Some(pid) => &tree.nodes[pid].children,
                };

                // Find existing child with matching name
                let existing = siblings
                    .iter()
                    .find(|&&nid| tree.nodes[nid].name == span_ctx.name)
                    .copied();

                let node_id = match existing {
                    Some(nid) => {
                        // Merge fields: add unique values
                        for (key, value) in &span_ctx.fields {
                            let values = tree.nodes[nid].fields.entry(key.clone()).or_default();
                            if !values.iter().any(|v| v == value) {
                                values.push(value.clone());
                            }
                        }
                        nid
                    }
                    None => {
                        // Create a new node
                        let nid = tree.nodes.len();
                        let fields: BTreeMap<String, Vec<Value>> = span_ctx
                            .fields
                            .iter()
                            .map(|(k, v)| (k.clone(), vec![v.clone()]))
                            .collect();
                        tree.nodes.push(SpanNode {
                            name: span_ctx.name.clone(),
                            fields,
                            children: Vec::new(),
                            parent: current_parent,
                            entry_ids: Vec::new(),
                            total_entry_count: 0,
                        });
                        match current_parent {
                            None => tree.roots.push(nid),
                            Some(pid) => tree.nodes[pid].children.push(nid),
                        }
                        nid
                    }
                };

                let is_leaf = depth == entry.spans.len() - 1;
                if is_leaf {
                    tree.nodes[node_id].entry_ids.push(entry_id);
                }

                current_parent = Some(node_id);
            }
        }

        // Compute total_entry_count bottom-up via post-order traversal
        tree.compute_entry_counts();

        tree
    }

    fn compute_entry_counts(&mut self) {
        // Process nodes in reverse order (children before parents, given our append-order)
        // Actually, we need a proper post-order traversal since children could be
        // at any index. Use a simple recursive approach via a stack.
        let root_ids: Vec<SpanNodeId> = self.roots.clone();
        for &root_id in &root_ids {
            self.compute_count_recursive(root_id);
        }
    }

    fn compute_count_recursive(&mut self, node_id: SpanNodeId) -> usize {
        let child_ids: Vec<SpanNodeId> = self.nodes[node_id].children.clone();
        let mut total = self.nodes[node_id].entry_ids.len();
        for child_id in child_ids {
            total += self.compute_count_recursive(child_id);
        }
        self.nodes[node_id].total_entry_count = total;
        total
    }

    pub fn get_node(&self, id: SpanNodeId) -> &SpanNode {
        &self.nodes[id]
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use crate::model::entry::FieldMap;
    use rstest::rstest;

    use crate::model::entry::{Level, LogEntry, SpanContext, Value};
    use crate::model::store::{LogStore as _, VecStore};

    use super::*;

    fn make_entry_with_spans(level: Level, message: &str, spans: Vec<SpanContext>) -> LogEntry {
        LogEntry {
            timestamp: None,
            level,
            target: String::new(),
            message: message.to_string(),
            fields: FieldMap::new(),
            spans,
            source_location: None,
            raw: message.to_string(),
        }
    }

    fn span(name: &str, fields: Vec<(&str, Value)>) -> SpanContext {
        SpanContext {
            name: name.to_string(),
            fields: fields
                .into_iter()
                .map(|(k, v)| (k.to_string(), v))
                .collect(),
        }
    }

    #[test]
    fn empty_store_produces_empty_tree() {
        let store = VecStore::new();
        let tree = SpanTree::build_from_store(&store);
        assert!(tree.roots.is_empty());
        assert!(tree.nodes.is_empty());
    }

    #[test]
    fn entries_without_spans_are_excluded() {
        let mut store = VecStore::new();
        store.push(make_entry_with_spans(Level::Info, "no spans", vec![]));
        let tree = SpanTree::build_from_store(&store);
        assert!(tree.roots.is_empty());
    }

    #[test]
    fn single_span_single_entry() {
        let mut store = VecStore::new();
        store.push(make_entry_with_spans(
            Level::Info,
            "hello",
            vec![span("my_span", vec![("key", Value::Integer(1))])],
        ));

        let tree = SpanTree::build_from_store(&store);
        assert_eq!(tree.roots.len(), 1);
        assert_eq!(tree.nodes.len(), 1);

        let node = tree.get_node(tree.roots[0]);
        assert_eq!(node.name, "my_span");
        assert_eq!(node.entry_ids, vec![0]);
        assert_eq!(node.total_entry_count, 1);
        assert!(node.parent.is_none());
        assert!(node.children.is_empty());
    }

    #[test]
    fn nested_spans_create_hierarchy() {
        let mut store = VecStore::new();
        store.push(make_entry_with_spans(
            Level::Trace,
            "inner event",
            vec![
                span("outer", vec![("x", Value::Integer(1))]),
                span("inner", vec![("y", Value::Integer(2))]),
            ],
        ));

        let tree = SpanTree::build_from_store(&store);
        assert_eq!(tree.roots.len(), 1);
        assert_eq!(tree.nodes.len(), 2);

        let outer = tree.get_node(tree.roots[0]);
        assert_eq!(outer.name, "outer");
        assert!(outer.entry_ids.is_empty()); // entry is on inner, not outer
        assert_eq!(outer.total_entry_count, 1); // includes descendant
        assert_eq!(outer.children.len(), 1);

        let inner = tree.get_node(outer.children[0]);
        assert_eq!(inner.name, "inner");
        assert_eq!(inner.entry_ids, vec![0]);
        assert_eq!(inner.total_entry_count, 1);
        assert_eq!(inner.parent, Some(tree.roots[0]));
    }

    #[test]
    fn multiple_entries_same_span_merge() {
        let mut store = VecStore::new();
        store.push(make_entry_with_spans(
            Level::Info,
            "first",
            vec![span("root", vec![("val", Value::Integer(1))])],
        ));
        store.push(make_entry_with_spans(
            Level::Info,
            "second",
            vec![span("root", vec![("val", Value::Integer(2))])],
        ));

        let tree = SpanTree::build_from_store(&store);
        assert_eq!(tree.roots.len(), 1);
        assert_eq!(tree.nodes.len(), 1);

        let node = tree.get_node(tree.roots[0]);
        assert_eq!(node.entry_ids, vec![0, 1]);
        assert_eq!(node.total_entry_count, 2);
        // Both values should be collected
        let vals = &node.fields["val"];
        assert_eq!(vals.len(), 2);
    }

    #[test]
    fn yak_shaving_fixture_structure() {
        // Mimics the json.log fixture structure
        let mut store = VecStore::new();

        // Entry 0: shaving_yaks -> direct event
        store.push(make_entry_with_spans(
            Level::Info,
            "shaving yaks",
            vec![span("shaving_yaks", vec![("yaks", Value::Integer(3))])],
        ));

        // Entry 1: shaving_yaks -> shave(yak=1) -> trace event
        store.push(make_entry_with_spans(
            Level::Trace,
            "hello! I'm gonna shave a yak",
            vec![
                span("shaving_yaks", vec![("yaks", Value::Integer(3))]),
                span("shave", vec![("yak", Value::Integer(1))]),
            ],
        ));
        // Entry 2: shaving_yaks -> shave(yak=1) -> trace event
        store.push(make_entry_with_spans(
            Level::Trace,
            "yak shaved successfully",
            vec![
                span("shaving_yaks", vec![("yaks", Value::Integer(3))]),
                span("shave", vec![("yak", Value::Integer(1))]),
            ],
        ));

        // Entry 3: shaving_yaks -> debug event
        store.push(make_entry_with_spans(
            Level::Debug,
            "yak=1 shaved=true",
            vec![span("shaving_yaks", vec![("yaks", Value::Integer(3))])],
        ));

        // Entry 4: shaving_yaks -> shave(yak=2) -> trace event
        store.push(make_entry_with_spans(
            Level::Trace,
            "hello! I'm gonna shave a yak",
            vec![
                span("shaving_yaks", vec![("yaks", Value::Integer(3))]),
                span("shave", vec![("yak", Value::Integer(2))]),
            ],
        ));
        // Entry 5: shaving_yaks -> shave(yak=2) -> trace event
        store.push(make_entry_with_spans(
            Level::Trace,
            "yak shaved successfully",
            vec![
                span("shaving_yaks", vec![("yaks", Value::Integer(3))]),
                span("shave", vec![("yak", Value::Integer(2))]),
            ],
        ));

        // Entry 6: shaving_yaks -> debug event
        store.push(make_entry_with_spans(
            Level::Debug,
            "yak=2 shaved=true",
            vec![span("shaving_yaks", vec![("yaks", Value::Integer(3))])],
        ));

        // Entry 7: shaving_yaks -> shave(yak=3) -> trace event
        store.push(make_entry_with_spans(
            Level::Trace,
            "hello! I'm gonna shave a yak",
            vec![
                span("shaving_yaks", vec![("yaks", Value::Integer(3))]),
                span("shave", vec![("yak", Value::Integer(3))]),
            ],
        ));
        // Entry 8: shaving_yaks -> shave(yak=3) -> warn event
        store.push(make_entry_with_spans(
            Level::Warn,
            "could not locate yak",
            vec![
                span("shaving_yaks", vec![("yaks", Value::Integer(3))]),
                span("shave", vec![("yak", Value::Integer(3))]),
            ],
        ));

        // Entry 9: shaving_yaks -> debug event
        store.push(make_entry_with_spans(
            Level::Debug,
            "yak=3 shaved=false",
            vec![span("shaving_yaks", vec![("yaks", Value::Integer(3))])],
        ));

        let tree = SpanTree::build_from_store(&store);

        // One root: shaving_yaks
        assert_eq!(tree.roots.len(), 1);
        let root = tree.get_node(tree.roots[0]);
        assert_eq!(root.name, "shaving_yaks");

        // Root has direct entries and one child span "shave"
        assert_eq!(root.entry_ids.len(), 4); // entries 0,3,6,9
        assert_eq!(root.children.len(), 1); // "shave"
        assert_eq!(root.total_entry_count, 10); // all 10 entries

        let shave = tree.get_node(root.children[0]);
        assert_eq!(shave.name, "shave");
        assert_eq!(shave.entry_ids.len(), 6); // entries 1,2,4,5,7,8
        assert_eq!(shave.total_entry_count, 6);

        // Field values: yak should have seen 1, 2, 3
        let yak_vals = &shave.fields["yak"];
        assert_eq!(yak_vals.len(), 3);
    }

    #[rstest]
    #[case("yak", &[Value::Integer(1), Value::Integer(2), Value::Integer(3)], "1-3")]
    #[case("val", &[Value::Integer(42)], "42")]
    #[case("name", &[Value::String("foo".into()), Value::String("bar".into())], "foo, bar")]
    fn field_summary_formatting(
        #[case] field_name: &str,
        #[case] values: &[Value],
        #[case] expected: &str,
    ) {
        let mut fields = BTreeMap::new();
        fields.insert(field_name.to_string(), values.to_vec());
        let node = SpanNode {
            name: "test".to_string(),
            fields,
            children: Vec::new(),
            parent: None,
            entry_ids: Vec::new(),
            total_entry_count: 0,
        };
        assert_eq!(node.field_summary(field_name), expected);
    }

    #[test]
    fn field_summary_missing_field_returns_empty() {
        let node = SpanNode {
            name: "test".to_string(),
            fields: BTreeMap::new(),
            children: Vec::new(),
            parent: None,
            entry_ids: Vec::new(),
            total_entry_count: 0,
        };
        assert_eq!(node.field_summary("nonexistent"), "");
    }

    #[test]
    fn multiple_root_spans() {
        let mut store = VecStore::new();
        store.push(make_entry_with_spans(
            Level::Info,
            "from A",
            vec![span("span_a", vec![])],
        ));
        store.push(make_entry_with_spans(
            Level::Info,
            "from B",
            vec![span("span_b", vec![])],
        ));

        let tree = SpanTree::build_from_store(&store);
        assert_eq!(tree.roots.len(), 2);
        assert_eq!(tree.get_node(tree.roots[0]).name, "span_a");
        assert_eq!(tree.get_node(tree.roots[1]).name, "span_b");
    }
}
