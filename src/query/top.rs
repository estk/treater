use std::collections::HashMap;

use crate::model::entry::Value;
use crate::model::store::{LogStore as _, VecStore};
use crate::query::{
    AggregateTable, ColumnAlignment, ColumnDef, PipelineStage, StageInput, StageOutput,
};

/// Pipeline stage that counts occurrences of field values and produces
/// a table sorted by frequency (descending for top, ascending for rare).
pub struct TopStage {
    pub n: usize,
    pub fields: Vec<String>,
    /// false = top (most common first), true = rare (least common first)
    pub ascending: bool,
}

impl TopStage {
    /// Parse a top/rare command argument string.
    ///
    /// Syntax: `[N] field[, field]...`
    ///
    /// The first token may be a number (N); defaults to 10.
    /// Remaining tokens are comma-separated field names.
    pub fn parse(args: &str, ascending: bool) -> Result<Self, String> {
        let args = args.trim();
        if args.is_empty() {
            let cmd = if ascending { "rare" } else { "top" };
            return Err(format!("{cmd}: expected at least one field name"));
        }

        let mut tokens = args.splitn(2, [' ', ',']);
        let first = tokens.next().unwrap().trim();

        let (n, field_str) = if let Ok(num) = first.parse::<usize>() {
            // First token is a number; remaining string is the field list
            let rest = tokens.next().unwrap_or("").trim();
            if rest.is_empty() {
                let cmd = if ascending { "rare" } else { "top" };
                return Err(format!(
                    "{cmd}: expected at least one field name after count"
                ));
            }
            (num, rest)
        } else {
            // First token is not a number; the whole string is the field list
            (10, args)
        };

        if n == 0 {
            let cmd = if ascending { "rare" } else { "top" };
            return Err(format!("{cmd}: count must be at least 1"));
        }

        let fields: Vec<String> = field_str
            .split(',')
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
            .collect();

        if fields.is_empty() {
            let cmd = if ascending { "rare" } else { "top" };
            return Err(format!("{cmd}: expected at least one field name"));
        }

        Ok(TopStage {
            n,
            fields,
            ascending,
        })
    }
}

impl PipelineStage for TopStage {
    fn apply(&self, input: StageInput, store: &VecStore) -> Result<StageOutput, String> {
        let entry_ids = match input {
            StageInput::EntryIds(ids) => ids,
            StageInput::Table(_) => {
                let cmd = if self.ascending { "rare" } else { "top" };
                return Err(format!(
                    "{cmd}: cannot operate on a table (must follow entry list)"
                ));
            }
        };

        let total = entry_ids.len();

        // Count occurrences of each unique field-value combination
        let mut counts: HashMap<Vec<Value>, usize> = HashMap::new();

        for &id in &entry_ids {
            let Some(entry) = store.get(id) else {
                continue;
            };

            let key: Vec<Value> = self
                .fields
                .iter()
                .map(|field| {
                    entry
                        .resolve_field(field)
                        .unwrap_or(Value::String("(null)".to_string()))
                })
                .collect();

            *counts.entry(key).or_insert(0) += 1;
        }

        // Sort by count
        let mut sorted: Vec<(Vec<Value>, usize)> = counts.into_iter().collect();
        if self.ascending {
            sorted.sort_by(|a, b| a.1.cmp(&b.1));
        } else {
            sorted.sort_by(|a, b| b.1.cmp(&a.1));
        }

        // Take first N
        sorted.truncate(self.n);

        // Build output columns: [field1, field2, ..., count, percent]
        let mut columns: Vec<ColumnDef> = self
            .fields
            .iter()
            .map(|name| ColumnDef {
                name: name.clone(),
                alignment: ColumnAlignment::Left,
            })
            .collect();
        columns.push(ColumnDef {
            name: "count".to_string(),
            alignment: ColumnAlignment::Right,
        });
        columns.push(ColumnDef {
            name: "percent".to_string(),
            alignment: ColumnAlignment::Right,
        });

        let mut table = AggregateTable::new(columns);

        for (key, count) in &sorted {
            let percent = if total > 0 {
                *count as f64 / total as f64 * 100.0
            } else {
                0.0
            };
            // Round to 1 decimal place for display
            let percent_rounded = (percent * 10.0).round() / 10.0;

            let mut row: Vec<Value> = key.clone();
            row.push(Value::Integer(*count as i64));
            row.push(Value::Float(percent_rounded));
            table.push_row(row);
        }

        Ok(StageOutput::Table(table))
    }

    fn description(&self) -> String {
        let cmd = if self.ascending { "rare" } else { "top" };
        format!("{cmd} {} {}", self.n, self.fields.join(", "))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::entry::{Level, LogEntry};
    use rstest::rstest;
    use std::collections::BTreeMap;

    fn make_entry(level: Level, target: &str, message: &str) -> LogEntry {
        LogEntry {
            timestamp: None,
            level,
            target: target.to_string(),
            message: message.to_string(),
            fields: BTreeMap::new(),
            spans: Vec::new(),
            source_location: None,
            raw: String::new(),
        }
    }

    fn make_entry_with_fields(level: Level, target: &str, fields: &[(&str, Value)]) -> LogEntry {
        let f: BTreeMap<String, Value> = fields
            .iter()
            .map(|(k, v)| (k.to_string(), v.clone()))
            .collect();
        LogEntry {
            timestamp: None,
            level,
            target: target.to_string(),
            message: "test".to_string(),
            fields: f,
            spans: Vec::new(),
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
    #[case("target", false, 10, vec!["target"], false)]
    #[case("20 level", false, 20, vec!["level"], false)]
    #[case("target, level", false, 10, vec!["target", "level"], false)]
    #[case("5 target, level", false, 5, vec!["target", "level"], false)]
    #[case("message", true, 10, vec!["message"], true)]
    #[case("5 target", true, 5, vec!["target"], true)]
    fn parse_valid(
        #[case] input: &str,
        #[case] ascending: bool,
        #[case] expected_n: usize,
        #[case] expected_fields: Vec<&str>,
        #[case] expected_ascending: bool,
    ) {
        let stage = TopStage::parse(input, ascending).unwrap();
        assert_eq!(stage.n, expected_n);
        assert_eq!(stage.fields, expected_fields);
        assert_eq!(stage.ascending, expected_ascending);
    }

    #[rstest]
    #[case("", false)]
    #[case("", true)]
    #[case("10", false)]
    #[case("0 target", false)]
    fn parse_invalid(#[case] input: &str, #[case] ascending: bool) {
        assert!(TopStage::parse(input, ascending).is_err());
    }

    // --- Execution tests ---

    #[test]
    fn top_returns_descending_counts() {
        let store = build_store(vec![
            make_entry(Level::Info, "svc_a", "msg"),
            make_entry(Level::Info, "svc_a", "msg"),
            make_entry(Level::Info, "svc_a", "msg"),
            make_entry(Level::Warn, "svc_b", "msg"),
            make_entry(Level::Error, "svc_c", "msg"),
            make_entry(Level::Error, "svc_c", "msg"),
        ]);

        let stage = TopStage::parse("target", false).unwrap();
        let ids: Vec<usize> = (0..6).collect();
        let result = stage.apply(StageInput::EntryIds(ids), &store).unwrap();

        match result {
            StageOutput::Table(table) => {
                assert_eq!(table.num_cols(), 3); // target, count, percent
                assert_eq!(table.num_rows(), 3);

                // Most common first
                assert_eq!(table.rows[0][0], Value::String("svc_a".to_string()));
                assert_eq!(table.rows[0][1], Value::Integer(3));

                assert_eq!(table.rows[1][0], Value::String("svc_c".to_string()));
                assert_eq!(table.rows[1][1], Value::Integer(2));

                assert_eq!(table.rows[2][0], Value::String("svc_b".to_string()));
                assert_eq!(table.rows[2][1], Value::Integer(1));
            }
            _ => panic!("expected table output"),
        }
    }

    #[test]
    fn rare_returns_ascending_counts() {
        let store = build_store(vec![
            make_entry(Level::Info, "svc_a", "msg"),
            make_entry(Level::Info, "svc_a", "msg"),
            make_entry(Level::Info, "svc_a", "msg"),
            make_entry(Level::Warn, "svc_b", "msg"),
            make_entry(Level::Error, "svc_c", "msg"),
            make_entry(Level::Error, "svc_c", "msg"),
        ]);

        let stage = TopStage::parse("target", true).unwrap();
        let ids: Vec<usize> = (0..6).collect();
        let result = stage.apply(StageInput::EntryIds(ids), &store).unwrap();

        match result {
            StageOutput::Table(table) => {
                // Least common first
                assert_eq!(table.rows[0][0], Value::String("svc_b".to_string()));
                assert_eq!(table.rows[0][1], Value::Integer(1));

                assert_eq!(table.rows[1][0], Value::String("svc_c".to_string()));
                assert_eq!(table.rows[1][1], Value::Integer(2));

                assert_eq!(table.rows[2][0], Value::String("svc_a".to_string()));
                assert_eq!(table.rows[2][1], Value::Integer(3));
            }
            _ => panic!("expected table output"),
        }
    }

    #[test]
    fn percent_calculation() {
        let store = build_store(vec![
            make_entry(Level::Info, "a", "msg"),
            make_entry(Level::Info, "a", "msg"),
            make_entry(Level::Info, "a", "msg"),
            make_entry(Level::Info, "b", "msg"),
        ]);

        let stage = TopStage::parse("target", false).unwrap();
        let ids: Vec<usize> = (0..4).collect();
        let result = stage.apply(StageInput::EntryIds(ids), &store).unwrap();

        match result {
            StageOutput::Table(table) => {
                // "a" = 3/4 = 75.0%
                assert_eq!(table.rows[0][2], Value::Float(75.0));
                // "b" = 1/4 = 25.0%
                assert_eq!(table.rows[1][2], Value::Float(25.0));
            }
            _ => panic!("expected table output"),
        }
    }

    #[test]
    fn multiple_group_by_fields() {
        let store = build_store(vec![
            make_entry(Level::Info, "svc_a", "msg"),
            make_entry(Level::Info, "svc_a", "msg"),
            make_entry(Level::Warn, "svc_a", "msg"),
            make_entry(Level::Info, "svc_b", "msg"),
        ]);

        let stage = TopStage::parse("target, level", false).unwrap();
        let ids: Vec<usize> = (0..4).collect();
        let result = stage.apply(StageInput::EntryIds(ids), &store).unwrap();

        match result {
            StageOutput::Table(table) => {
                assert_eq!(table.num_cols(), 4); // target, level, count, percent

                // (svc_a, INFO) = 2 is the most common
                assert_eq!(table.rows[0][0], Value::String("svc_a".to_string()));
                assert_eq!(table.rows[0][1], Value::String("INFO".to_string()));
                assert_eq!(table.rows[0][2], Value::Integer(2));
                assert_eq!(table.rows[0][3], Value::Float(50.0));

                // 3 unique combinations total
                assert_eq!(table.num_rows(), 3);
            }
            _ => panic!("expected table output"),
        }
    }

    #[test]
    fn top_n_limits_output() {
        let store = build_store(vec![
            make_entry(Level::Info, "a", "msg"),
            make_entry(Level::Info, "b", "msg"),
            make_entry(Level::Info, "c", "msg"),
            make_entry(Level::Info, "d", "msg"),
            make_entry(Level::Info, "e", "msg"),
        ]);

        let stage = TopStage::parse("2 target", false).unwrap();
        let ids: Vec<usize> = (0..5).collect();
        let result = stage.apply(StageInput::EntryIds(ids), &store).unwrap();

        match result {
            StageOutput::Table(table) => {
                assert_eq!(table.num_rows(), 2);
            }
            _ => panic!("expected table output"),
        }
    }

    #[test]
    fn rejects_table_input() {
        let store = VecStore::new();
        let stage = TopStage::parse("target", false).unwrap();
        let table = AggregateTable::new(vec![]);
        let result = stage.apply(StageInput::Table(table), &store);
        assert!(result.is_err());
    }

    #[test]
    fn top_with_entry_fields() {
        let store = build_store(vec![
            make_entry_with_fields(Level::Info, "a", &[("status", Value::Integer(200))]),
            make_entry_with_fields(Level::Info, "a", &[("status", Value::Integer(200))]),
            make_entry_with_fields(Level::Info, "a", &[("status", Value::Integer(500))]),
            make_entry_with_fields(Level::Info, "a", &[("status", Value::Integer(404))]),
            make_entry_with_fields(Level::Info, "a", &[("status", Value::Integer(404))]),
        ]);

        let stage = TopStage::parse("status", false).unwrap();
        let ids: Vec<usize> = (0..5).collect();
        let result = stage.apply(StageInput::EntryIds(ids), &store).unwrap();

        match result {
            StageOutput::Table(table) => {
                assert_eq!(table.num_rows(), 3);
                // 200 and 404 both have count=2, 500 has count=1
                assert_eq!(table.rows[0][1], Value::Integer(2));
                assert_eq!(table.rows[2][1], Value::Integer(1));
                assert_eq!(table.rows[2][0], Value::Integer(500));
            }
            _ => panic!("expected table output"),
        }
    }

    #[test]
    fn description_format() {
        let stage = TopStage::parse("target", false).unwrap();
        assert_eq!(stage.description(), "top 10 target");

        let stage = TopStage::parse("5 target, level", true).unwrap();
        assert_eq!(stage.description(), "rare 5 target, level");
    }
}
