use std::collections::BTreeMap;

use serde_json::Value as JsonValue;

use crate::model::entry::{Level, LogEntry, SpanContext, Value};
use crate::parse::LineParser;
use crate::parse::common::{parse_level, parse_timestamp};

pub struct JsonParser;

impl Default for JsonParser {
    fn default() -> Self {
        Self::new()
    }
}

impl JsonParser {
    pub fn new() -> Self {
        Self
    }
}

impl LineParser for JsonParser {
    fn feed_line(&mut self, line: &str) -> Vec<LogEntry> {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            return vec![];
        }

        let Ok(root) = serde_json::from_str::<JsonValue>(trimmed) else {
            return vec![];
        };
        let Some(obj) = root.as_object() else {
            return vec![];
        };

        let timestamp = obj
            .get("timestamp")
            .and_then(|v| v.as_str())
            .and_then(parse_timestamp);

        let level = obj
            .get("level")
            .and_then(|v| v.as_str())
            .and_then(parse_level)
            .unwrap_or(Level::Info);

        let target = obj
            .get("target")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string();

        // Extract message and remaining fields from the "fields" object
        let (message, fields) = extract_fields(obj.get("fields"));

        // Parse spans array
        let spans = extract_spans(obj.get("spans"));

        vec![LogEntry {
            timestamp,
            level,
            target,
            message,
            fields,
            spans,
            source_location: None,
            raw: line.to_string(),
        }]
    }

    fn flush(&mut self) -> Option<LogEntry> {
        None
    }
}

/// Extract the message and remaining key-value fields from the JSON "fields" object.
/// The "message" key is pulled out as the log message; everything else becomes fields.
fn extract_fields(fields_val: Option<&JsonValue>) -> (String, BTreeMap<String, Value>) {
    let Some(obj) = fields_val.and_then(|v| v.as_object()) else {
        return (String::new(), BTreeMap::new());
    };

    let message = obj
        .get("message")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .to_string();

    let mut fields = BTreeMap::new();
    for (key, val) in obj {
        if key == "message" {
            continue;
        }
        fields.insert(key.clone(), json_value_to_value(val));
    }

    (message, fields)
}

/// Parse the JSON "spans" array into SpanContext values.
/// Each span object has a "name" field plus arbitrary key-value fields.
fn extract_spans(spans_val: Option<&JsonValue>) -> Vec<SpanContext> {
    let Some(arr) = spans_val.and_then(|v| v.as_array()) else {
        return vec![];
    };

    arr.iter()
        .filter_map(|span_val| {
            let obj = span_val.as_object()?;
            let name = obj.get("name")?.as_str()?.to_string();
            let mut fields = BTreeMap::new();
            for (key, val) in obj {
                if key == "name" {
                    continue;
                }
                fields.insert(key.clone(), json_value_to_value(val));
            }
            Some(SpanContext { name, fields })
        })
        .collect()
}

/// Convert a serde_json::Value into our domain Value type.
fn json_value_to_value(v: &JsonValue) -> Value {
    match v {
        JsonValue::Bool(b) => Value::Bool(*b),
        JsonValue::Number(n) => {
            if let Some(i) = n.as_i64() {
                Value::Integer(i)
            } else if let Some(f) = n.as_f64() {
                Value::Float(f)
            } else {
                Value::String(n.to_string())
            }
        }
        JsonValue::String(s) => Value::String(s.clone()),
        other => Value::String(other.to_string()),
    }
}

#[cfg(test)]
mod tests {
    use chrono::Datelike as _;
    use rstest::rstest;

    use super::*;

    fn fixture_lines() -> Vec<String> {
        let content = std::fs::read_to_string(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/tests/fixtures/json.log"
        ))
        .expect("fixture file should exist");
        content.lines().map(String::from).collect()
    }

    #[test]
    fn parses_all_fixture_lines() {
        let lines = fixture_lines();
        let mut parser = JsonParser::new();
        let entries: Vec<LogEntry> = lines.iter().flat_map(|l| parser.feed_line(l)).collect();
        assert_eq!(entries.len(), 12);
    }

    #[test]
    fn first_entry_fields() {
        let lines = fixture_lines();
        let mut parser = JsonParser::new();
        let entries: Vec<LogEntry> = lines.iter().flat_map(|l| parser.feed_line(l)).collect();
        let entry = &entries[0];

        assert_eq!(entry.level, Level::Info);
        assert_eq!(entry.target, "fmt_json");
        assert_eq!(entry.message, "preparing to shave yaks");
        assert_eq!(entry.fields.get("number_of_yaks"), Some(&Value::Integer(3)));
        assert!(entry.spans.is_empty());
        let ts = entry.timestamp.expect("should have timestamp");
        assert_eq!(ts.year(), 2022);
    }

    #[test]
    fn entry_with_spans() {
        let lines = fixture_lines();
        let mut parser = JsonParser::new();
        let entries: Vec<LogEntry> = lines.iter().flat_map(|l| parser.feed_line(l)).collect();
        // Line 3 (index 2): TRACE with two spans
        let entry = &entries[2];

        assert_eq!(entry.level, Level::Trace);
        assert_eq!(entry.target, "fmt_json::yak_shave");
        assert_eq!(entry.message, "hello! I'm gonna shave a yak");
        assert_eq!(
            entry.fields.get("excitement"),
            Some(&Value::String("yay!".to_string()))
        );
        assert_eq!(entry.spans.len(), 2);
        assert_eq!(entry.spans[0].name, "shaving_yaks");
        assert_eq!(entry.spans[0].fields.get("yaks"), Some(&Value::Integer(3)));
        assert_eq!(entry.spans[1].name, "shave");
        assert_eq!(entry.spans[1].fields.get("yak"), Some(&Value::Integer(1)));
    }

    #[test]
    fn last_entry_is_error() {
        let lines = fixture_lines();
        let mut parser = JsonParser::new();
        let entries: Vec<LogEntry> = lines.iter().flat_map(|l| parser.feed_line(l)).collect();
        let entry = entries.last().expect("should have entries");

        assert_eq!(entry.level, Level::Error);
        assert_eq!(entry.target, "fmt_json");
        assert_eq!(entry.message, "failed to shave yaks");
        assert_eq!(
            entry.fields.get("error"),
            Some(&Value::String("too many yaks".to_string()))
        );
        assert!(entry.spans.is_empty());
    }

    #[rstest]
    #[case("", 0)]
    #[case("   ", 0)]
    #[case("not json at all", 0)]
    #[case("{invalid json", 0)]
    #[case("[]", 0)]
    fn edge_cases(#[case] input: &str, #[case] expected_count: usize) {
        let mut parser = JsonParser::new();
        let entries = parser.feed_line(input);
        assert_eq!(entries.len(), expected_count);
    }

    #[test]
    fn raw_line_preserved() {
        let line = r#"{"timestamp":"2022-02-15T18:47:10.821315Z","level":"INFO","fields":{"message":"test"},"target":"t"}"#;
        let mut parser = JsonParser::new();
        let entries = parser.feed_line(line);
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].raw, line);
    }

    #[rstest]
    #[case(4, Level::Debug, "fmt_json::yak_shave", "yak=1 shaved=true")]
    #[case(9, Level::Warn, "fmt_json::yak_shave", "could not locate yak")]
    fn spot_check_entries(
        #[case] index: usize,
        #[case] expected_level: Level,
        #[case] expected_target: &str,
        #[case] expected_message: &str,
    ) {
        let lines = fixture_lines();
        let mut parser = JsonParser::new();
        let entries: Vec<LogEntry> = lines.iter().flat_map(|l| parser.feed_line(l)).collect();
        let entry = &entries[index];

        assert_eq!(entry.level, expected_level);
        assert_eq!(entry.target, expected_target);
        assert_eq!(entry.message, expected_message);
    }
}
