use std::cmp::Ordering;

use crate::model::entry::Value;
use crate::model::store::{LogStore as _, VecStore};
use crate::query::{PipelineStage, StageInput, StageOutput};

/// A single sort key: a field name and direction.
#[derive(Debug, Clone)]
pub struct SortKey {
    pub field: String,
    pub descending: bool,
}

/// Pipeline stage that sorts entries or aggregate table rows by one or more fields.
pub struct SortStage {
    pub keys: Vec<SortKey>,
}

impl SortStage {
    /// Parse comma-separated sort keys from the command arguments.
    ///
    /// A leading `-` on a field name means descending order.
    /// Example: `"field1, -field2"` -> field1 ascending, field2 descending.
    pub fn parse(args: &str) -> Result<Self, String> {
        let args = args.trim();
        if args.is_empty() {
            return Err("sort: expected at least one field".to_string());
        }

        let keys: Vec<SortKey> = args
            .split(',')
            .map(|part| {
                let part = part.trim();
                if let Some(field) = part.strip_prefix('-') {
                    let field = field.trim();
                    if field.is_empty() {
                        return Err("sort: empty field name after '-'".to_string());
                    }
                    Ok(SortKey {
                        field: field.to_string(),
                        descending: true,
                    })
                } else {
                    if part.is_empty() {
                        return Err("sort: empty field name".to_string());
                    }
                    Ok(SortKey {
                        field: part.to_string(),
                        descending: false,
                    })
                }
            })
            .collect::<Result<Vec<_>, String>>()?;

        if keys.is_empty() {
            return Err("sort: expected at least one field".to_string());
        }

        Ok(SortStage { keys })
    }
}

/// Compare two `Value` instances for ordering.
///
/// Integer and Float cross-compare numerically. String compares lexicographically.
/// Bool compares as false < true. Values of different non-numeric types compare
/// by discriminant order (String < Integer < Float < Bool).
fn compare_values(a: &Value, b: &Value) -> Ordering {
    match (a, b) {
        (Value::Integer(x), Value::Integer(y)) => x.cmp(y),
        (Value::Float(x), Value::Float(y)) => x.total_cmp(y),
        (Value::Integer(x), Value::Float(y)) => (*x as f64).total_cmp(y),
        (Value::Float(x), Value::Integer(y)) => x.total_cmp(&(*y as f64)),
        (Value::String(x), Value::String(y)) => x.cmp(y),
        (Value::Bool(x), Value::Bool(y)) => x.cmp(y),
        // Different non-numeric types: use a stable discriminant ordering
        _ => value_discriminant(a).cmp(&value_discriminant(b)),
    }
}

fn value_discriminant(v: &Value) -> u8 {
    match v {
        Value::String(_) => 0,
        Value::Integer(_) => 1,
        Value::Float(_) => 2,
        Value::Bool(_) => 3,
    }
}

/// Compare two optional values with direction awareness.
///
/// `None` (missing field) always sorts last regardless of ascending/descending.
/// The `descending` flag only reverses the ordering between two present values.
fn compare_optional_values(a: &Option<Value>, b: &Option<Value>, descending: bool) -> Ordering {
    match (a, b) {
        (Some(va), Some(vb)) => {
            let ord = compare_values(va, vb);
            if descending { ord.reverse() } else { ord }
        }
        (Some(_), None) => Ordering::Less,
        (None, Some(_)) => Ordering::Greater,
        (None, None) => Ordering::Equal,
    }
}

impl PipelineStage for SortStage {
    fn apply(&self, input: StageInput, store: &VecStore) -> Result<StageOutput, String> {
        match input {
            StageInput::EntryIds(mut ids) => {
                ids.sort_by(|&a_id, &b_id| {
                    let a_entry = store.get(a_id);
                    let b_entry = store.get(b_id);

                    for key in &self.keys {
                        let a_val = a_entry.and_then(|e| e.resolve_field(&key.field));
                        let b_val = b_entry.and_then(|e| e.resolve_field(&key.field));

                        let ord = compare_optional_values(&a_val, &b_val, key.descending);

                        if ord != Ordering::Equal {
                            return ord;
                        }
                    }
                    Ordering::Equal
                });

                Ok(StageOutput::EntryIds(ids))
            }
            StageInput::Table(mut table) => {
                // Resolve column indices for each sort key
                let col_indices: Vec<(usize, bool)> = self
                    .keys
                    .iter()
                    .map(|key| {
                        let idx = table
                            .columns
                            .iter()
                            .position(|c| c.name == key.field)
                            .ok_or_else(|| {
                                format!("sort: column '{}' not found in table", key.field)
                            })?;
                        Ok((idx, key.descending))
                    })
                    .collect::<Result<Vec<_>, String>>()?;

                table.rows.sort_by(|a_row, b_row| {
                    for &(col_idx, descending) in &col_indices {
                        let ord = compare_values(&a_row[col_idx], &b_row[col_idx]);
                        let ord = if descending { ord.reverse() } else { ord };

                        if ord != Ordering::Equal {
                            return ord;
                        }
                    }
                    Ordering::Equal
                });

                Ok(StageOutput::Table(table))
            }
        }
    }

    fn description(&self) -> String {
        let parts: Vec<String> = self
            .keys
            .iter()
            .map(|k| {
                if k.descending {
                    format!("-{}", k.field)
                } else {
                    k.field.clone()
                }
            })
            .collect();
        format!("sort {}", parts.join(", "))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::entry::{Level, LogEntry, SpanContext};
    use crate::query::{AggregateTable, ColumnAlignment, ColumnDef};
    use rstest::rstest;
    use std::collections::BTreeMap;

    fn make_entry_with_fields(
        level: Level,
        target: &str,
        message: &str,
        fields: &[(&str, Value)],
    ) -> LogEntry {
        let f: BTreeMap<String, Value> = fields
            .iter()
            .map(|(k, v)| (k.to_string(), v.clone()))
            .collect();
        LogEntry {
            timestamp: None,
            level,
            target: target.to_string(),
            message: message.to_string(),
            fields: f,
            spans: Vec::new(),
            source_location: None,
            raw: String::new(),
        }
    }

    fn make_entry_with_span(
        level: Level,
        target: &str,
        span_name: &str,
        span_fields: &[(&str, Value)],
    ) -> LogEntry {
        let sf: BTreeMap<String, Value> = span_fields
            .iter()
            .map(|(k, v)| (k.to_string(), v.clone()))
            .collect();
        LogEntry {
            timestamp: None,
            level,
            target: target.to_string(),
            message: "test".to_string(),
            fields: BTreeMap::new(),
            spans: vec![SpanContext {
                name: span_name.to_string(),
                fields: sf,
            }],
            source_location: None,
            raw: String::new(),
        }
    }

    fn build_store(entries: Vec<LogEntry>) -> VecStore {
        let mut store = VecStore::new();
        for e in entries {
            store.push(e);
        }
        store
    }

    // --- Parser tests ---

    #[rstest]
    #[case("level", &[("level", false)])]
    #[case("-level", &[("level", true)])]
    #[case("field1, -field2", &[("field1", false), ("field2", true)])]
    #[case("-a, b, -c", &[("a", true), ("b", false), ("c", true)])]
    fn parse_sort_keys(#[case] input: &str, #[case] expected: &[(&str, bool)]) {
        let stage = SortStage::parse(input).unwrap();
        assert_eq!(stage.keys.len(), expected.len());
        for (key, &(field, desc)) in stage.keys.iter().zip(expected) {
            assert_eq!(key.field, field);
            assert_eq!(key.descending, desc);
        }
    }

    #[rstest]
    #[case("")]
    #[case("-")]
    #[case(",")]
    fn parse_invalid(#[case] input: &str) {
        assert!(SortStage::parse(input).is_err());
    }

    // --- Sort entries by pseudo-field ---

    #[test]
    fn sort_by_level() {
        let store = build_store(vec![
            make_entry_with_fields(Level::Warn, "a", "w", &[]),
            make_entry_with_fields(Level::Error, "b", "e", &[]),
            make_entry_with_fields(Level::Debug, "c", "d", &[]),
            make_entry_with_fields(Level::Info, "d", "i", &[]),
        ]);

        let stage = SortStage::parse("level").unwrap();
        let result = stage
            .apply(StageInput::EntryIds(vec![0, 1, 2, 3]), &store)
            .unwrap();

        match result {
            StageOutput::EntryIds(ids) => {
                let levels: Vec<String> = ids
                    .iter()
                    .map(|&id| store.get(id).unwrap().level.to_string())
                    .collect();
                // Lexicographic: DEBUG < ERROR < INFO < WARN
                assert_eq!(levels, vec!["DEBUG", "ERROR", "INFO", "WARN"]);
            }
            _ => panic!("expected EntryIds"),
        }
    }

    #[test]
    fn sort_by_target() {
        let store = build_store(vec![
            make_entry_with_fields(Level::Info, "zebra", "z", &[]),
            make_entry_with_fields(Level::Info, "alpha", "a", &[]),
            make_entry_with_fields(Level::Info, "mango", "m", &[]),
        ]);

        let stage = SortStage::parse("target").unwrap();
        let result = stage
            .apply(StageInput::EntryIds(vec![0, 1, 2]), &store)
            .unwrap();

        match result {
            StageOutput::EntryIds(ids) => {
                let targets: Vec<&str> = ids
                    .iter()
                    .map(|&id| store.get(id).unwrap().target.as_str())
                    .collect();
                assert_eq!(targets, vec!["alpha", "mango", "zebra"]);
            }
            _ => panic!("expected EntryIds"),
        }
    }

    // --- Sort by custom fields ---

    #[test]
    fn sort_by_integer_field() {
        let store = build_store(vec![
            make_entry_with_fields(Level::Info, "a", "m", &[("duration", Value::Integer(30))]),
            make_entry_with_fields(Level::Info, "a", "m", &[("duration", Value::Integer(10))]),
            make_entry_with_fields(Level::Info, "a", "m", &[("duration", Value::Integer(20))]),
        ]);

        let stage = SortStage::parse("duration").unwrap();
        let result = stage
            .apply(StageInput::EntryIds(vec![0, 1, 2]), &store)
            .unwrap();

        match result {
            StageOutput::EntryIds(ids) => {
                // 10, 20, 30 -> ids 1, 2, 0
                assert_eq!(ids, vec![1, 2, 0]);
            }
            _ => panic!("expected EntryIds"),
        }
    }

    #[test]
    fn sort_by_string_field() {
        let store = build_store(vec![
            make_entry_with_fields(
                Level::Info,
                "a",
                "m",
                &[("user", Value::String("charlie".into()))],
            ),
            make_entry_with_fields(
                Level::Info,
                "a",
                "m",
                &[("user", Value::String("alice".into()))],
            ),
            make_entry_with_fields(
                Level::Info,
                "a",
                "m",
                &[("user", Value::String("bob".into()))],
            ),
        ]);

        let stage = SortStage::parse("user").unwrap();
        let result = stage
            .apply(StageInput::EntryIds(vec![0, 1, 2]), &store)
            .unwrap();

        match result {
            StageOutput::EntryIds(ids) => {
                // alice, bob, charlie -> ids 1, 2, 0
                assert_eq!(ids, vec![1, 2, 0]);
            }
            _ => panic!("expected EntryIds"),
        }
    }

    #[test]
    fn sort_descending() {
        let store = build_store(vec![
            make_entry_with_fields(Level::Info, "a", "m", &[("x", Value::Integer(1))]),
            make_entry_with_fields(Level::Info, "a", "m", &[("x", Value::Integer(3))]),
            make_entry_with_fields(Level::Info, "a", "m", &[("x", Value::Integer(2))]),
        ]);

        let stage = SortStage::parse("-x").unwrap();
        let result = stage
            .apply(StageInput::EntryIds(vec![0, 1, 2]), &store)
            .unwrap();

        match result {
            StageOutput::EntryIds(ids) => {
                // Descending: 3, 2, 1 -> ids 1, 2, 0
                assert_eq!(ids, vec![1, 2, 0]);
            }
            _ => panic!("expected EntryIds"),
        }
    }

    // --- Multi-key sort ---

    #[test]
    fn multi_key_sort() {
        let store = build_store(vec![
            make_entry_with_fields(Level::Info, "b", "m", &[("x", Value::Integer(1))]),
            make_entry_with_fields(Level::Info, "a", "m", &[("x", Value::Integer(2))]),
            make_entry_with_fields(Level::Info, "a", "m", &[("x", Value::Integer(1))]),
            make_entry_with_fields(Level::Info, "b", "m", &[("x", Value::Integer(2))]),
        ]);

        // Sort by target ascending, then -x descending
        let stage = SortStage::parse("target, -x").unwrap();
        let result = stage
            .apply(StageInput::EntryIds(vec![0, 1, 2, 3]), &store)
            .unwrap();

        match result {
            StageOutput::EntryIds(ids) => {
                // target "a" first: x=2 (id 1) before x=1 (id 2) (descending x)
                // target "b" next: x=2 (id 3) before x=1 (id 0) (descending x)
                assert_eq!(ids, vec![1, 2, 3, 0]);
            }
            _ => panic!("expected EntryIds"),
        }
    }

    // --- Missing field sorts last ---

    #[test]
    fn missing_field_sorts_last_ascending() {
        let store = build_store(vec![
            make_entry_with_fields(Level::Info, "a", "m", &[]),
            make_entry_with_fields(Level::Info, "a", "m", &[("x", Value::Integer(2))]),
            make_entry_with_fields(Level::Info, "a", "m", &[("x", Value::Integer(1))]),
        ]);

        let stage = SortStage::parse("x").unwrap();
        let result = stage
            .apply(StageInput::EntryIds(vec![0, 1, 2]), &store)
            .unwrap();

        match result {
            StageOutput::EntryIds(ids) => {
                // 1 (id 2), 2 (id 1), missing (id 0) -- missing last
                assert_eq!(ids, vec![2, 1, 0]);
            }
            _ => panic!("expected EntryIds"),
        }
    }

    #[test]
    fn missing_field_sorts_last_descending() {
        let store = build_store(vec![
            make_entry_with_fields(Level::Info, "a", "m", &[]),
            make_entry_with_fields(Level::Info, "a", "m", &[("x", Value::Integer(2))]),
            make_entry_with_fields(Level::Info, "a", "m", &[("x", Value::Integer(1))]),
        ]);

        let stage = SortStage::parse("-x").unwrap();
        let result = stage
            .apply(StageInput::EntryIds(vec![0, 1, 2]), &store)
            .unwrap();

        match result {
            StageOutput::EntryIds(ids) => {
                // Descending: 2 (id 1), 1 (id 2), missing (id 0) -- missing still last
                assert_eq!(ids, vec![1, 2, 0]);
            }
            _ => panic!("expected EntryIds"),
        }
    }

    // --- Sort resolves span fields ---

    #[test]
    fn sort_by_span_field() {
        let store = build_store(vec![
            make_entry_with_span(Level::Info, "a", "shave", &[("yak", Value::Integer(3))]),
            make_entry_with_span(Level::Info, "a", "shave", &[("yak", Value::Integer(1))]),
            make_entry_with_span(Level::Info, "a", "shave", &[("yak", Value::Integer(2))]),
        ]);

        let stage = SortStage::parse("yak").unwrap();
        let result = stage
            .apply(StageInput::EntryIds(vec![0, 1, 2]), &store)
            .unwrap();

        match result {
            StageOutput::EntryIds(ids) => {
                // 1, 2, 3 -> ids 1, 2, 0
                assert_eq!(ids, vec![1, 2, 0]);
            }
            _ => panic!("expected EntryIds"),
        }
    }

    // --- Sort aggregate table ---

    #[test]
    fn sort_aggregate_table() {
        let mut table = AggregateTable::new(vec![
            ColumnDef {
                name: "target".to_string(),
                alignment: ColumnAlignment::Left,
            },
            ColumnDef {
                name: "count".to_string(),
                alignment: ColumnAlignment::Right,
            },
        ]);
        table.push_row(vec![Value::String("svc_b".into()), Value::Integer(10)]);
        table.push_row(vec![Value::String("svc_a".into()), Value::Integer(30)]);
        table.push_row(vec![Value::String("svc_c".into()), Value::Integer(20)]);

        let store = VecStore::new();
        let stage = SortStage::parse("-count").unwrap();
        let result = stage.apply(StageInput::Table(table), &store).unwrap();

        match result {
            StageOutput::Table(sorted) => {
                assert_eq!(sorted.rows[0][1], Value::Integer(30)); // svc_a
                assert_eq!(sorted.rows[1][1], Value::Integer(20)); // svc_c
                assert_eq!(sorted.rows[2][1], Value::Integer(10)); // svc_b
            }
            _ => panic!("expected Table"),
        }
    }

    #[test]
    fn sort_table_missing_column_errors() {
        let table = AggregateTable::new(vec![ColumnDef {
            name: "count".to_string(),
            alignment: ColumnAlignment::Right,
        }]);

        let store = VecStore::new();
        let stage = SortStage::parse("nonexistent").unwrap();
        let result = stage.apply(StageInput::Table(table), &store);
        assert!(result.is_err());
        assert!(result.unwrap_err().contains("not found in table"));
    }

    // --- Description ---

    #[test]
    fn description_format() {
        let stage = SortStage::parse("level, -count").unwrap();
        assert_eq!(stage.description(), "sort level, -count");
    }
}
