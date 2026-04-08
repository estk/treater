use regex::Regex;

use crate::model::entry::Value;
use crate::model::store::{LogStore as _, VecStore};

/// Extracts fields from log entries using regex named capture groups.
///
/// This is a direct mutation command (not a PipelineStage) that modifies
/// entries in the store by adding captured fields to each entry's `fields`
/// BTreeMap.
///
/// Invariant: `regex` must contain at least one named capture group, and
/// `capture_names` must be non-empty and match the named groups in `regex`.
#[derive(Debug)]
pub struct RexStage {
    /// Field to apply the regex against. None means the message field.
    pub source_field: Option<String>,
    pub regex: Regex,
    pub capture_names: Vec<String>,
}

impl RexStage {
    /// Parse a `:rex` command argument string.
    ///
    /// Syntax: `[field=<name>] "<pattern>"` or `[field=<name>] <pattern>`
    ///
    /// The pattern must contain at least one named capture group (`(?P<name>...)`).
    pub fn parse(args: &str) -> Result<Self, String> {
        let args = args.trim();
        if args.is_empty() {
            return Err("rex: expected a regex pattern".to_string());
        }

        let (source_field, pattern_str) = if let Some(rest) = args.strip_prefix("field=") {
            // Split on first whitespace to get field name and pattern
            let rest = rest.trim_start();
            match rest.split_once(|c: char| c.is_whitespace()) {
                Some((field, pattern)) => (Some(field.to_string()), pattern.trim().to_string()),
                None => {
                    return Err("rex: expected a regex pattern after field=<name>".to_string());
                }
            }
        } else {
            (None, args.to_string())
        };

        // Strip surrounding double quotes if present
        let pattern_str = if pattern_str.starts_with('"') && pattern_str.ends_with('"') {
            pattern_str[1..pattern_str.len() - 1].to_string()
        } else {
            pattern_str
        };

        let regex = Regex::new(&pattern_str).map_err(|e| format!("rex: invalid regex: {e}"))?;

        let capture_names: Vec<String> = regex
            .capture_names()
            .flatten()
            .map(|n| n.to_string())
            .collect();

        if capture_names.is_empty() {
            return Err(
                "rex: pattern must contain at least one named capture group (?P<name>...)"
                    .to_string(),
            );
        }

        Ok(Self {
            source_field,
            regex,
            capture_names,
        })
    }

    /// Apply the regex to every entry in the store, inserting captured fields.
    pub fn apply_to_store(&self, store: &mut VecStore) {
        let len = store.len();
        for id in 0..len {
            let source_text = {
                let Some(entry) = store.get(id) else {
                    continue;
                };
                match &self.source_field {
                    None => entry.message.clone(),
                    Some(field_name) => match entry.resolve_field(field_name) {
                        Some(val) => val.to_string(),
                        None => continue,
                    },
                }
            };

            if let Some(captures) = self.regex.captures(&source_text) {
                let entry = store.get_mut(id).unwrap();
                for name in &self.capture_names {
                    if let Some(m) = captures.name(name) {
                        entry
                            .fields
                            .insert(name.clone(), Value::from_str_infer(m.as_str()));
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use rstest::rstest;

    use super::*;
    use crate::model::entry::{Level, LogEntry};

    fn make_entry(message: &str) -> LogEntry {
        LogEntry {
            timestamp: None,
            level: Level::Info,
            target: "test".to_string(),
            message: message.to_string(),
            fields: BTreeMap::new(),
            spans: Vec::new(),
            source_location: None,
            raw: message.to_string(),
        }
    }

    fn make_entry_with_fields(message: &str, fields: &[(&str, Value)]) -> LogEntry {
        let f: BTreeMap<String, Value> = fields
            .iter()
            .map(|(k, v)| (k.to_string(), v.clone()))
            .collect();
        LogEntry {
            timestamp: None,
            level: Level::Info,
            target: "test".to_string(),
            message: message.to_string(),
            fields: f,
            spans: Vec::new(),
            source_location: None,
            raw: message.to_string(),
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

    #[test]
    fn parse_basic_pattern() {
        let stage = RexStage::parse(r"(?P<count>\d+) items").unwrap();
        assert!(stage.source_field.is_none());
        assert_eq!(stage.capture_names, vec!["count"]);
    }

    #[test]
    fn parse_field_prefix() {
        let stage = RexStage::parse(r#"field=raw "(?P<ip>\d+\.\d+\.\d+\.\d+)""#).unwrap();
        assert_eq!(stage.source_field.as_deref(), Some("raw"));
        assert_eq!(stage.capture_names, vec!["ip"]);
    }

    #[test]
    fn parse_quoted_pattern() {
        let stage =
            RexStage::parse(r#""processed (?P<count>\d+) items in (?P<ms>\d+)ms""#).unwrap();
        assert!(stage.source_field.is_none());
        assert_eq!(stage.capture_names, vec!["count", "ms"]);
    }

    #[test]
    fn parse_unquoted_pattern() {
        let stage = RexStage::parse(r"(?P<user>\w+) logged in").unwrap();
        assert!(stage.source_field.is_none());
        assert_eq!(stage.capture_names, vec!["user"]);
    }

    #[rstest]
    #[case("", "expected a regex pattern")]
    #[case(r"\d+", "must contain at least one named capture group")]
    #[case(r"(no_named_groups)", "must contain at least one named capture group")]
    #[case("field=raw", "expected a regex pattern after")]
    #[case(r"(?P<bad[regex)", "invalid regex")]
    fn parse_errors(#[case] input: &str, #[case] expected_substr: &str) {
        let err = RexStage::parse(input).unwrap_err();
        assert!(
            err.contains(expected_substr),
            "expected error containing {expected_substr:?}, got: {err:?}"
        );
    }

    // --- Extraction tests ---

    #[test]
    fn extract_fields_from_message() {
        let mut store = build_store(vec![
            make_entry("processed 42 items in 150ms"),
            make_entry("processed 7 items in 23ms"),
        ]);

        let stage =
            RexStage::parse(r"processed (?P<count>\d+) items in (?P<duration_ms>\d+)ms").unwrap();
        stage.apply_to_store(&mut store);

        let e0 = store.get(0).unwrap();
        assert_eq!(e0.fields.get("count"), Some(&Value::Integer(42)));
        assert_eq!(e0.fields.get("duration_ms"), Some(&Value::Integer(150)));

        let e1 = store.get(1).unwrap();
        assert_eq!(e1.fields.get("count"), Some(&Value::Integer(7)));
        assert_eq!(e1.fields.get("duration_ms"), Some(&Value::Integer(23)));
    }

    #[test]
    fn type_inference_on_extracted_values() {
        let mut store = build_store(vec![make_entry("user alice count 99 ratio 3.14 ok true")]);

        let stage = RexStage::parse(
            r"user (?P<name>\w+) count (?P<n>\d+) ratio (?P<r>[\d.]+) ok (?P<flag>\w+)",
        )
        .unwrap();
        stage.apply_to_store(&mut store);

        let entry = store.get(0).unwrap();
        assert_eq!(
            entry.fields.get("name"),
            Some(&Value::String("alice".to_string()))
        );
        assert_eq!(entry.fields.get("n"), Some(&Value::Integer(99)));
        assert_eq!(entry.fields.get("r"), Some(&Value::Float(3.14)));
        assert_eq!(entry.fields.get("flag"), Some(&Value::Bool(true)));
    }

    #[test]
    fn no_match_leaves_entry_unchanged() {
        let mut store = build_store(vec![make_entry("no match here")]);

        let stage = RexStage::parse(r"(?P<count>\d+) items").unwrap();
        stage.apply_to_store(&mut store);

        let entry = store.get(0).unwrap();
        assert!(entry.fields.is_empty());
    }

    #[test]
    fn multiple_capture_groups() {
        let mut store = build_store(vec![make_entry("GET /api/users 200 15ms")]);

        let stage =
            RexStage::parse(r"(?P<method>\w+) (?P<path>/\S+) (?P<status>\d+) (?P<latency>\d+)ms")
                .unwrap();
        stage.apply_to_store(&mut store);

        let entry = store.get(0).unwrap();
        assert_eq!(
            entry.fields.get("method"),
            Some(&Value::String("GET".to_string()))
        );
        assert_eq!(
            entry.fields.get("path"),
            Some(&Value::String("/api/users".to_string()))
        );
        assert_eq!(entry.fields.get("status"), Some(&Value::Integer(200)));
        assert_eq!(entry.fields.get("latency"), Some(&Value::Integer(15)));
    }

    #[test]
    fn extract_from_specified_field() {
        let mut store = build_store(vec![make_entry_with_fields(
            "some message",
            &[("raw", Value::String("192.168.1.1 connected".to_string()))],
        )]);

        let stage = RexStage::parse(r#"field=raw "(?P<ip>\d+\.\d+\.\d+\.\d+)""#).unwrap();
        stage.apply_to_store(&mut store);

        let entry = store.get(0).unwrap();
        assert_eq!(
            entry.fields.get("ip"),
            Some(&Value::String("192.168.1.1".to_string()))
        );
    }

    #[test]
    fn partial_match_extracts_matched_groups_only() {
        let mut store = build_store(vec![make_entry("count=42")]);

        // Pattern has two groups but only one will match in a given capture
        let stage = RexStage::parse(r"(?P<key>\w+)=(?P<val>\w+)").unwrap();
        stage.apply_to_store(&mut store);

        let entry = store.get(0).unwrap();
        assert_eq!(
            entry.fields.get("key"),
            Some(&Value::String("count".to_string()))
        );
        assert_eq!(entry.fields.get("val"), Some(&Value::Integer(42)));
    }

    #[test]
    fn preserves_existing_fields() {
        let mut store = build_store(vec![make_entry_with_fields(
            "processed 10 items",
            &[("existing", Value::String("keep_me".to_string()))],
        )]);

        let stage = RexStage::parse(r"(?P<count>\d+) items").unwrap();
        stage.apply_to_store(&mut store);

        let entry = store.get(0).unwrap();
        assert_eq!(
            entry.fields.get("existing"),
            Some(&Value::String("keep_me".to_string()))
        );
        assert_eq!(entry.fields.get("count"), Some(&Value::Integer(10)));
    }

    #[test]
    fn missing_source_field_skips_entry() {
        let mut store = build_store(vec![make_entry("hello")]);

        let stage = RexStage::parse(r#"field=nonexistent "(?P<x>\w+)""#).unwrap();
        stage.apply_to_store(&mut store);

        let entry = store.get(0).unwrap();
        assert!(entry.fields.is_empty());
    }
}
