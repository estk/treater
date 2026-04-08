use std::collections::BTreeMap;
use std::sync::LazyLock;

use regex::Regex;

use crate::model::entry::{LogEntry, SourceLocation, SpanContext, Value};
use crate::parse::LineParser;
use crate::parse::common::{parse_level, parse_timestamp};

/// Matches the first line of a pretty entry:
/// `<timestamp> <LEVEL> <target>: <message_and_fields>`
static HEADER_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"^(?P<timestamp>\d{4}-\d{2}-\d{2}T\S+)\s+(?P<level>\w+)\s+(?P<target>[^:]+(?:::[^:]+)*?):\s+(?P<rest>.+)$",
    )
    .expect("invalid pretty header regex")
});

/// Matches an `at` line: `  at <file>:<line> on <thread>`
static AT_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^\s+at\s+(?P<file>[^:]+):(?P<line>\d+)\s+on\s+(?P<thread>\S+)$")
        .expect("invalid at regex")
});

/// Matches an `in` line: `  in <path>::<span_name> with <fields>`
/// or without fields: `  in <path>::<span_name>`
static IN_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^\s+in\s+(?P<path>\S+?)(?:\s+with\s+(?P<fields>.+))?$").expect("invalid in regex")
});

pub struct PrettyParser {
    current_lines: Vec<String>,
}

impl Default for PrettyParser {
    fn default() -> Self {
        Self::new()
    }
}

impl PrettyParser {
    pub fn new() -> Self {
        Self {
            current_lines: Vec::new(),
        }
    }
}

/// Check if a line starts with a timestamp (begins with a digit).
fn starts_with_timestamp(line: &str) -> bool {
    line.bytes().next().is_some_and(|b| b.is_ascii_digit())
}

/// Parse comma-separated `key: value` fields from the pretty format.
/// For the header line, fields are appended after the message text with `, key: value` pairs.
fn parse_pretty_header_fields(rest: &str) -> (String, BTreeMap<String, Value>) {
    let mut fields = BTreeMap::new();

    // Pretty format uses ", key: value" for fields in the header line.
    // The message and fields are comma-separated. We need to figure out which
    // comma-separated segments are key: value pairs vs. message text.
    //
    // Strategy: split by ", " and check from the right which segments match "key: value".
    let segments: Vec<&str> = rest.split(", ").collect();

    let mut field_start_idx = segments.len();
    for i in (0..segments.len()).rev() {
        let segment = segments[i].trim();
        if let Some((key, val)) = parse_colon_kv(segment) {
            fields.insert(key, val);
            field_start_idx = i;
        } else {
            break;
        }
    }

    let message = segments[..field_start_idx].join(", ");

    // Handle the case where the first line has `key=value` fields (like yak=1 shaved=true)
    // instead of `, key: value` style. This happens for some event fields in pretty format.
    // Check if the message itself contains `key=value` pairs at the end.
    let (clean_message, kv_fields) = extract_trailing_eq_fields(&message);
    fields.extend(kv_fields);

    (clean_message, fields)
}

/// Extract trailing `key=value` pairs from a string (for pretty format lines that
/// use `=` instead of `: ` for event fields).
fn extract_trailing_eq_fields(s: &str) -> (String, BTreeMap<String, Value>) {
    let mut fields = BTreeMap::new();
    let tokens: Vec<&str> = s.split_whitespace().collect();

    let mut kv_start = tokens.len();
    for i in (0..tokens.len()).rev() {
        if tokens[i].contains('=') && !tokens[i].starts_with('=') && !tokens[i].ends_with('=') {
            kv_start = i;
        } else {
            break;
        }
    }

    if kv_start == tokens.len() {
        return (s.to_string(), fields);
    }

    let kv_str = tokens[kv_start..].join(" ");
    fields = crate::parse::common::parse_kv_fields(&kv_str);

    let message = tokens[..kv_start].join(" ");
    (message, fields)
}

/// Parse a single `key: value` pair from a pretty-format field segment.
fn parse_colon_kv(segment: &str) -> Option<(String, Value)> {
    // Match: `key: value` where key is a simple identifier
    let colon_pos = segment.find(": ")?;
    let key = &segment[..colon_pos];
    let val_str = &segment[colon_pos + 2..];

    // Key must be a valid identifier (letters, digits, underscores, dots, dashes)
    if key.is_empty()
        || !key
            .chars()
            .all(|c| c.is_alphanumeric() || c == '_' || c == '-')
    {
        return None;
    }

    // Strip quotes from value if present
    let val = if val_str.starts_with('"') && val_str.ends_with('"') && val_str.len() >= 2 {
        Value::String(val_str[1..val_str.len() - 1].to_string())
    } else {
        Value::from_str_infer(val_str)
    };

    Some((key.to_string(), val))
}

/// Parse an `in` line to extract span name and fields.
///
/// Format: `in <module_path>::<span_name> with <field>: <value>[, <field>: <value>]`
fn parse_in_line(line: &str) -> Option<SpanContext> {
    let caps = IN_RE.captures(line)?;
    let path = caps.name("path").unwrap().as_str();

    // The span name is the last segment after the final `::`
    let name = path.rsplit("::").next().unwrap_or(path).to_string();

    let fields = if let Some(fields_match) = caps.name("fields") {
        let fields_str = fields_match.as_str();
        // Fields are comma-separated `key: value` pairs
        let mut map = BTreeMap::new();
        for segment in fields_str.split(", ") {
            if let Some((key, val)) = parse_colon_kv(segment.trim()) {
                map.insert(key, val);
            }
        }
        map
    } else {
        BTreeMap::new()
    };

    Some(SpanContext { name, fields })
}

/// Parse an accumulated block of lines into a LogEntry.
fn parse_pretty_block(lines: &[String]) -> Option<LogEntry> {
    if lines.is_empty() {
        return None;
    }

    let raw = lines.join("\n");

    // First line: header
    let caps = HEADER_RE.captures(&lines[0])?;

    let timestamp_str = caps.name("timestamp").unwrap().as_str();
    let timestamp = parse_timestamp(timestamp_str);

    let level_str = caps.name("level").unwrap().as_str();
    let level = parse_level(level_str)?;

    let target = caps.name("target").unwrap().as_str().trim().to_string();
    let rest = caps.name("rest").unwrap().as_str();

    let (message, fields) = parse_pretty_header_fields(rest);

    let mut source_location = None;
    // Spans in `in` lines are leaf-to-root; we'll reverse to get root-to-leaf.
    let mut spans_leaf_to_root = Vec::new();

    for line in &lines[1..] {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        if let Some(at_caps) = AT_RE.captures(line) {
            let file = at_caps.name("file").unwrap().as_str().to_string();
            let line_num = at_caps.name("line").unwrap().as_str().parse::<u32>().ok();
            source_location = Some(SourceLocation {
                file,
                line: line_num,
            });
        } else if let Some(span) = parse_in_line(line) {
            spans_leaf_to_root.push(span);
        }
    }

    // Reverse spans: `in` lines are leaf-to-root, but LogEntry.spans should be root-to-leaf.
    spans_leaf_to_root.reverse();

    Some(LogEntry {
        timestamp,
        level,
        target,
        message,
        fields,
        spans: spans_leaf_to_root,
        source_location,
        raw,
    })
}

impl LineParser for PrettyParser {
    fn feed_line(&mut self, line: &str) -> Vec<LogEntry> {
        let mut results = Vec::new();

        if line.trim().is_empty() {
            // Blank line: if we have accumulated lines, parse them.
            if !self.current_lines.is_empty() {
                if let Some(entry) = parse_pretty_block(&self.current_lines) {
                    results.push(entry);
                }
                self.current_lines.clear();
            }
            return results;
        }

        if starts_with_timestamp(line) {
            // New entry boundary. Flush any accumulated lines first.
            if !self.current_lines.is_empty() {
                if let Some(entry) = parse_pretty_block(&self.current_lines) {
                    results.push(entry);
                }
                self.current_lines.clear();
            }
            self.current_lines.push(line.to_string());
        } else {
            // Continuation line (at, in, or other)
            self.current_lines.push(line.to_string());
        }

        results
    }

    fn flush(&mut self) -> Option<LogEntry> {
        if self.current_lines.is_empty() {
            return None;
        }
        let entry = parse_pretty_block(&self.current_lines);
        self.current_lines.clear();
        entry
    }
}

#[cfg(test)]
mod tests {
    use rstest::rstest;

    use crate::model::entry::{Level, Value};
    use crate::parse::LineParser as _;

    use super::*;

    fn parse_fixture() -> Vec<LogEntry> {
        let content =
            std::fs::read_to_string("tests/fixtures/pretty.log").expect("fixture not found");
        let mut parser = PrettyParser::new();
        let mut entries = Vec::new();
        for line in content.lines() {
            entries.extend(parser.feed_line(line));
        }
        if let Some(e) = parser.flush() {
            entries.push(e);
        }
        entries
    }

    #[test]
    fn parses_all_fixture_entries() {
        let entries = parse_fixture();
        assert_eq!(entries.len(), 12, "expected 12 entries from pretty fixture");
    }

    #[rstest]
    #[case(0, Level::Info, "fmt_pretty", "preparing to shave yaks")]
    #[case(1, Level::Info, "fmt_pretty::yak_shave", "shaving yaks")]
    #[case(
        2,
        Level::Trace,
        "fmt_pretty::yak_shave",
        "hello! I'm gonna shave a yak"
    )]
    #[case(9, Level::Warn, "fmt_pretty::yak_shave", "could not locate yak")]
    #[case(11, Level::Error, "fmt_pretty", "failed to shave yaks")]
    fn parse_level_target_message(
        #[case] idx: usize,
        #[case] expected_level: Level,
        #[case] expected_target: &str,
        #[case] expected_message: &str,
    ) {
        let entries = parse_fixture();
        let entry = &entries[idx];
        assert_eq!(entry.level, expected_level);
        assert_eq!(entry.target, expected_target);
        assert_eq!(entry.message, expected_message);
    }

    #[test]
    fn first_entry_has_fields() {
        let entries = parse_fixture();
        let entry = &entries[0];
        assert_eq!(entry.fields.get("number_of_yaks"), Some(&Value::Integer(3)));
    }

    #[test]
    fn last_entry_has_error_field() {
        let entries = parse_fixture();
        let entry = &entries[11];
        assert_eq!(
            entry.fields.get("error"),
            Some(&Value::String("too many yaks".into()))
        );
    }

    #[test]
    fn trace_entry_has_excitement_field() {
        let entries = parse_fixture();
        let entry = &entries[2];
        assert_eq!(
            entry.fields.get("excitement"),
            Some(&Value::String("yay!".into()))
        );
    }

    #[test]
    fn source_location_is_populated() {
        let entries = parse_fixture();

        let entry = &entries[0];
        let loc = entry
            .source_location
            .as_ref()
            .expect("should have source location");
        assert_eq!(loc.file, "examples/examples/fmt-pretty.rs");
        assert_eq!(loc.line, Some(16));

        let entry = &entries[2];
        let loc = entry
            .source_location
            .as_ref()
            .expect("should have source location");
        assert_eq!(loc.file, "examples/examples/fmt/yak_shave.rs");
        assert_eq!(loc.line, Some(16));
    }

    #[test]
    fn spans_are_root_to_leaf() {
        let entries = parse_fixture();

        // Entry 2: has two spans: shaving_yaks (root) and shave (leaf)
        // In the fixture, `in` lines are listed leaf-to-root:
        //   in fmt_pretty::yak_shave::shave with yak: 1
        //   in fmt_pretty::yak_shave::shaving_yaks with yaks: 3
        // So after reversal, spans[0] should be shaving_yaks, spans[1] should be shave.
        let entry = &entries[2];
        assert_eq!(entry.spans.len(), 2);
        assert_eq!(entry.spans[0].name, "shaving_yaks");
        assert_eq!(entry.spans[0].fields.get("yaks"), Some(&Value::Integer(3)));
        assert_eq!(entry.spans[1].name, "shave");
        assert_eq!(entry.spans[1].fields.get("yak"), Some(&Value::Integer(1)));
    }

    #[test]
    fn single_span_entry() {
        let entries = parse_fixture();
        // Entry 1: shaving yaks — has one span: shaving_yaks
        let entry = &entries[1];
        assert_eq!(entry.spans.len(), 1);
        assert_eq!(entry.spans[0].name, "shaving_yaks");
        assert_eq!(entry.spans[0].fields.get("yaks"), Some(&Value::Integer(3)));
    }

    #[test]
    fn no_spans_entry() {
        let entries = parse_fixture();
        // Entry 0: preparing to shave yaks — has no `in` lines
        let entry = &entries[0];
        assert!(entry.spans.is_empty());
    }

    #[test]
    fn timestamp_is_parsed() {
        let entries = parse_fixture();
        let ts = entries[0].timestamp.expect("timestamp should be present");
        assert_eq!(ts.year(), 2022);
        assert_eq!(ts.month(), 2);
        assert_eq!(ts.day(), 15);
    }

    #[test]
    fn empty_line_produces_no_entries() {
        let mut parser = PrettyParser::new();
        assert!(parser.feed_line("").is_empty());
        assert!(parser.feed_line("   ").is_empty());
        assert!(parser.flush().is_none());
    }

    #[test]
    fn debug_entry_with_eq_fields() {
        // Entry 4 (0-indexed): DEBUG fmt_pretty::yak_shave: yak=1 shaved=true
        let entries = parse_fixture();
        let entry = &entries[4];
        assert_eq!(entry.level, Level::Debug);
        assert_eq!(entry.fields.get("yak"), Some(&Value::Integer(1)));
        assert_eq!(entry.fields.get("shaved"), Some(&Value::Bool(true)));
    }

    #[test]
    fn raw_is_preserved() {
        let entries = parse_fixture();
        // Raw should contain the multi-line block
        let entry = &entries[0];
        assert!(entry.raw.contains("preparing to shave yaks"));
        assert!(entry.raw.contains("at examples/examples/fmt-pretty.rs:16"));
    }

    #[test]
    fn flush_emits_remaining_entry() {
        let mut parser = PrettyParser::new();
        parser.feed_line("2022-02-15T18:44:24.535324Z  INFO fmt_pretty: test message, key: val");
        parser.feed_line("  at test.rs:1 on main");
        // No blank line — entry is still buffered
        let flushed = parser.flush();
        assert!(flushed.is_some());
        let entry = flushed.unwrap();
        assert_eq!(entry.message, "test message");
        assert_eq!(entry.fields.get("key"), Some(&Value::String("val".into())));
    }

    use chrono::Datelike as _;
}
