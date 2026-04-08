use std::collections::HashSet;

use crate::model::entry::Value;
use crate::model::store::{LogStore as _, VecStore};
use crate::query::{PipelineStage, StageInput, StageOutput};

/// Pipeline stage that removes duplicate entries based on specified fields.
///
/// Deduplication key: the combination of resolved field values for each entry.
/// When `keep_latest` is false (default), the first occurrence of each key is kept.
/// When `keep_latest` is true, the last occurrence of each key is kept.
pub struct DedupStage {
    pub fields: Vec<String>,
    pub keep_latest: bool,
}

impl DedupStage {
    /// Parse a dedup command argument string.
    ///
    /// Syntax: `field[, field]... [keeplatest]`
    ///
    /// If the last token (after splitting on commas and whitespace) is "keeplatest"
    /// (case-insensitive), it sets `keep_latest = true` and is not treated as a field name.
    pub fn parse(args: &str) -> Result<Self, String> {
        let args = args.trim();
        if args.is_empty() {
            return Err("dedup: expected at least one field name".to_string());
        }

        let tokens: Vec<String> = args
            .split(',')
            .flat_map(|segment| segment.split_whitespace())
            .map(|s| s.to_string())
            .collect();

        if tokens.is_empty() {
            return Err("dedup: expected at least one field name".to_string());
        }

        let (fields, keep_latest) = if tokens
            .last()
            .is_some_and(|t| t.eq_ignore_ascii_case("keeplatest"))
        {
            let fields: Vec<String> = tokens[..tokens.len() - 1].to_vec();
            (fields, true)
        } else {
            (tokens, false)
        };

        if fields.is_empty() {
            return Err("dedup: expected at least one field name".to_string());
        }

        Ok(DedupStage {
            fields,
            keep_latest,
        })
    }
}

/// Hashable wrapper for a dedup key: a vector of optional values.
type DedupKey = Vec<Option<Value>>;

impl PipelineStage for DedupStage {
    fn apply(&self, input: StageInput, store: &VecStore) -> Result<StageOutput, String> {
        let entry_ids = match input {
            StageInput::EntryIds(ids) => ids,
            StageInput::Table(_) => {
                return Err(
                    "dedup: cannot deduplicate a table (must follow entry list)".to_string()
                );
            }
        };

        let resolve_key = |id: usize| -> Option<DedupKey> {
            let entry = store.get(id)?;
            Some(
                self.fields
                    .iter()
                    .map(|name| entry.resolve_field(name))
                    .collect(),
            )
        };

        let deduped = if self.keep_latest {
            // Iterate backward, keep first occurrence of each key (which is the last in
            // forward order), then reverse to preserve original ordering.
            let mut seen = HashSet::<DedupKey>::new();
            let mut result: Vec<usize> = Vec::new();
            for &id in entry_ids.iter().rev() {
                let key = resolve_key(id).unwrap_or_default();
                if seen.insert(key) {
                    result.push(id);
                }
            }
            result.reverse();
            result
        } else {
            // Iterate forward, keep first occurrence of each key.
            let mut seen = HashSet::<DedupKey>::new();
            entry_ids
                .into_iter()
                .filter(|&id| {
                    let key = resolve_key(id).unwrap_or_default();
                    seen.insert(key)
                })
                .collect()
        };

        Ok(StageOutput::EntryIds(deduped))
    }

    fn description(&self) -> String {
        let fields_str = self.fields.join(", ");
        if self.keep_latest {
            format!("dedup {fields_str} keeplatest")
        } else {
            format!("dedup {fields_str}")
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::entry::{Level, LogEntry, SpanContext, Value};
    use rstest::rstest;
    use std::collections::BTreeMap;

    fn make_entry_with_fields(
        message: &str,
        level: Level,
        target: &str,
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
        message: &str,
        level: Level,
        span_fields: &[(&str, Value)],
    ) -> LogEntry {
        let sf: BTreeMap<String, Value> = span_fields
            .iter()
            .map(|(k, v)| (k.to_string(), v.clone()))
            .collect();
        LogEntry {
            timestamp: None,
            level,
            target: "test".to_string(),
            message: message.to_string(),
            fields: BTreeMap::new(),
            spans: vec![SpanContext {
                name: "span".to_string(),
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
    #[case("message", &["message"], false)]
    #[case("target, level", &["target", "level"], false)]
    #[case("message keeplatest", &["message"], true)]
    #[case("message KEEPLATEST", &["message"], true)]
    #[case("target, level keeplatest", &["target", "level"], true)]
    #[case("target, level, message", &["target", "level", "message"], false)]
    fn parse_valid(
        #[case] input: &str,
        #[case] expected_fields: &[&str],
        #[case] expected_keep_latest: bool,
    ) {
        let stage = DedupStage::parse(input).unwrap();
        let field_strs: Vec<&str> = stage.fields.iter().map(|s| s.as_str()).collect();
        assert_eq!(field_strs, expected_fields);
        assert_eq!(stage.keep_latest, expected_keep_latest);
    }

    #[rstest]
    #[case("")]
    #[case("   ")]
    #[case("keeplatest")]
    fn parse_invalid(#[case] input: &str) {
        assert!(DedupStage::parse(input).is_err());
    }

    // --- Dedup behavior tests ---

    #[test]
    fn keeps_first_by_default() {
        let store = build_store(vec![
            make_entry_with_fields("hello", Level::Info, "a", &[]),
            make_entry_with_fields("hello", Level::Warn, "b", &[]),
            make_entry_with_fields("world", Level::Info, "c", &[]),
            make_entry_with_fields("hello", Level::Error, "d", &[]),
        ]);

        let stage = DedupStage::parse("message").unwrap();
        let result = stage
            .apply(StageInput::EntryIds(vec![0, 1, 2, 3]), &store)
            .unwrap();

        match result {
            StageOutput::EntryIds(ids) => {
                // First "hello" is id 0, first "world" is id 2
                assert_eq!(ids, vec![0, 2]);
            }
            _ => panic!("expected EntryIds output"),
        }
    }

    #[test]
    fn keeplatest_keeps_last() {
        let store = build_store(vec![
            make_entry_with_fields("hello", Level::Info, "a", &[]),
            make_entry_with_fields("hello", Level::Warn, "b", &[]),
            make_entry_with_fields("world", Level::Info, "c", &[]),
            make_entry_with_fields("hello", Level::Error, "d", &[]),
        ]);

        let stage = DedupStage::parse("message keeplatest").unwrap();
        let result = stage
            .apply(StageInput::EntryIds(vec![0, 1, 2, 3]), &store)
            .unwrap();

        match result {
            StageOutput::EntryIds(ids) => {
                // Last "world" is id 2, last "hello" is id 3
                // Order preserved: 2 comes before 3
                assert_eq!(ids, vec![2, 3]);
            }
            _ => panic!("expected EntryIds output"),
        }
    }

    #[test]
    fn composite_key_dedup() {
        let store = build_store(vec![
            make_entry_with_fields("msg", Level::Info, "svc_a", &[]),
            make_entry_with_fields("msg", Level::Warn, "svc_a", &[]),
            make_entry_with_fields("msg", Level::Info, "svc_a", &[]),
            make_entry_with_fields("msg", Level::Warn, "svc_b", &[]),
        ]);

        let stage = DedupStage::parse("target, level").unwrap();
        let result = stage
            .apply(StageInput::EntryIds(vec![0, 1, 2, 3]), &store)
            .unwrap();

        match result {
            StageOutput::EntryIds(ids) => {
                // Unique combos: (svc_a, INFO)=0, (svc_a, WARN)=1, (svc_b, WARN)=3
                assert_eq!(ids, vec![0, 1, 3]);
            }
            _ => panic!("expected EntryIds output"),
        }
    }

    #[test]
    fn missing_field_treated_as_distinct() {
        let store = build_store(vec![
            make_entry_with_fields(
                "msg",
                Level::Info,
                "a",
                &[("env", Value::String("prod".into()))],
            ),
            make_entry_with_fields("msg", Level::Info, "b", &[]), // no "env" field
            make_entry_with_fields(
                "msg",
                Level::Info,
                "c",
                &[("env", Value::String("prod".into()))],
            ),
            make_entry_with_fields("msg", Level::Info, "d", &[]), // no "env" field
        ]);

        let stage = DedupStage::parse("env").unwrap();
        let result = stage
            .apply(StageInput::EntryIds(vec![0, 1, 2, 3]), &store)
            .unwrap();

        match result {
            StageOutput::EntryIds(ids) => {
                // Two distinct keys: Some("prod")=0, None=1
                assert_eq!(ids, vec![0, 1]);
            }
            _ => panic!("expected EntryIds output"),
        }
    }

    #[test]
    fn empty_input_produces_empty_output() {
        let store = VecStore::new();
        let stage = DedupStage::parse("message").unwrap();
        let result = stage.apply(StageInput::EntryIds(vec![]), &store).unwrap();

        match result {
            StageOutput::EntryIds(ids) => {
                assert!(ids.is_empty());
            }
            _ => panic!("expected EntryIds output"),
        }
    }

    #[test]
    fn rejects_table_input() {
        let store = VecStore::new();
        let stage = DedupStage::parse("message").unwrap();
        let table = crate::query::AggregateTable::new(vec![]);
        let result = stage.apply(StageInput::Table(table), &store);
        assert!(result.is_err());
    }

    #[test]
    fn resolves_span_fields() {
        let store = build_store(vec![
            make_entry_with_span(
                "msg1",
                Level::Info,
                &[("request_id", Value::String("abc".into()))],
            ),
            make_entry_with_span(
                "msg2",
                Level::Info,
                &[("request_id", Value::String("abc".into()))],
            ),
            make_entry_with_span(
                "msg3",
                Level::Info,
                &[("request_id", Value::String("def".into()))],
            ),
        ]);

        let stage = DedupStage::parse("request_id").unwrap();
        let result = stage
            .apply(StageInput::EntryIds(vec![0, 1, 2]), &store)
            .unwrap();

        match result {
            StageOutput::EntryIds(ids) => {
                assert_eq!(ids, vec![0, 2]);
            }
            _ => panic!("expected EntryIds output"),
        }
    }

    #[test]
    fn description_without_keeplatest() {
        let stage = DedupStage::parse("message").unwrap();
        assert_eq!(stage.description(), "dedup message");
    }

    #[test]
    fn description_with_keeplatest() {
        let stage = DedupStage::parse("target, level keeplatest").unwrap();
        assert_eq!(stage.description(), "dedup target, level keeplatest");
    }
}
