use std::sync::LazyLock;

use regex::Regex;

#[cfg(test)]
use crate::model::entry::Value;
use crate::model::entry::{FieldMap, LogEntry, SpanContext};
use crate::parse::LineParser;
use crate::parse::common::{parse_kv_fields, parse_level, parse_timestamp};

/// Matches the leading timestamp and level of a full-format log line.
/// Groups: 1=timestamp, 2=level
static LINE_PREFIX: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^(\S+)\s+(TRACE|DEBUG|INFO|WARN|ERROR)\s+").expect("valid regex")
});

/// Matches trailing key=value fields at the end of a line.
/// A trailing field is: whitespace followed by a word-char key, `=`, then either
/// a quoted string or a non-whitespace token.
/// We use this to split the message from trailing structured fields.
static TRAILING_FIELDS: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r#"(?:\s+\w+=(?:"[^"]*"|\S+))+$"#).expect("valid regex"));

/// Matches a complete body that consists entirely of key=value pairs (no free-text message).
static ALL_KV: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"^(?:\w+=(?:"[^"]*"|\S+))(?:\s+\w+=(?:"[^"]*"|\S+))*$"#).expect("valid regex")
});

pub struct FullParser;

impl Default for FullParser {
    fn default() -> Self {
        Self::new()
    }
}

impl FullParser {
    pub fn new() -> Self {
        Self
    }
}

impl LineParser for FullParser {
    fn feed_line(&mut self, line: &str) -> Vec<LogEntry> {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            return vec![];
        }

        let Some(entry) = parse_full_line(line) else {
            return vec![];
        };
        vec![entry]
    }

    fn flush(&mut self) -> Option<LogEntry> {
        None
    }
}

fn parse_full_line(line: &str) -> Option<LogEntry> {
    // Match the timestamp and level prefix
    let prefix_match = LINE_PREFIX.find(line)?;
    let caps = LINE_PREFIX.captures(line)?;
    let timestamp = parse_timestamp(&caps[1]);
    let level = parse_level(&caps[2])?;

    let after_prefix = &line[prefix_match.end()..];

    // In Full format, spans always have braces: `span_name{fields}:`
    // Parse only braced spans, leaving bare `name:` for target parsing.
    let (spans, after_spans) = parse_braced_span_chain(after_prefix);

    // After spans, the remainder is: `target: message [fields]`
    // The target is a module path (e.g. `fmt::yak_shave`) followed by `: `
    let (target, body) = split_target_and_body(after_spans.trim_start())?;

    // Split the body into message text and trailing structured fields
    let (message, fields) = split_message_and_fields(body);

    Some(LogEntry {
        timestamp,
        level,
        target,
        message,
        fields,
        spans,
        source_location: None,
        raw: line.to_string(),
    })
}

/// Parse a span chain where each span must have braced fields: `name{fields}:`.
/// This is specific to the Full format (Compact format uses bare `name:` spans).
/// Returns the parsed spans and the remaining string after the chain.
fn parse_braced_span_chain(s: &str) -> (Vec<SpanContext>, &str) {
    let mut spans = Vec::new();
    let mut remaining = s;

    loop {
        remaining = remaining.trim_start();
        if remaining.is_empty() {
            break;
        }

        // A braced span must match: name{...}:  or name{...} at end
        // Find '{' to know if this token has braces
        let name_end = remaining.find(|c: char| c == '{' || c == ':' || c.is_whitespace());
        let Some(name_end) = name_end else {
            break;
        };

        // Only proceed if the delimiter is '{'
        if !remaining[name_end..].starts_with('{') {
            break;
        }

        let name = remaining[..name_end].to_string();
        if name.is_empty() {
            break;
        }

        let fields_start = name_end + 1;
        let Some(brace_offset) = remaining[fields_start..].find('}') else {
            break;
        };
        let fields_end = fields_start + brace_offset;
        let fields_str = &remaining[fields_start..fields_end];
        let fields = parse_kv_fields(fields_str);

        spans.push(SpanContext { name, fields });

        // Skip past `}` and optional `:`
        remaining = &remaining[fields_end + 1..];
        if remaining.starts_with(':') {
            remaining = &remaining[1..];
        }
    }

    (spans, remaining)
}

/// Split `target: body` where target is a module path like `fmt` or `fmt::yak_shave`.
/// Returns (target, body_after_colon_space).
fn split_target_and_body(s: &str) -> Option<(String, &str)> {
    // The target is everything up to the first `: ` that isn't part of a `::` module separator.
    // We scan for `: ` where the char before `:` is not `:` and the char after `:` is ` `.
    let bytes = s.as_bytes();
    for i in 0..s.len().saturating_sub(1) {
        if bytes[i] == b':' && bytes.get(i + 1) == Some(&b' ') {
            // Make sure this isn't a `::` — check the char before
            if i > 0 && bytes[i - 1] == b':' {
                continue;
            }
            let target = s[..i].trim().to_string();
            let body = &s[i + 2..];
            return Some((target, body));
        }
    }
    // No `: ` found — treat the entire thing as body with empty target
    Some((String::new(), s))
}

/// Split the body into the message and trailing key=value fields.
///
/// Trailing fields are `key=value` pairs at the end of the line. The message is
/// everything before them. If the entire body consists of kv-like pairs with no
/// preceding free-text, we treat it all as the message (no structured fields),
/// since tracing_subscriber can produce messages that look like `key=val key=val`.
fn split_message_and_fields(body: &str) -> (String, FieldMap) {
    let body = body.trim();
    if body.is_empty() {
        return (String::new(), FieldMap::new());
    }

    // If the entire body is nothing but kv pairs, treat it as the message.
    // This handles cases like `yak=1 shaved=true` which is a formatted message,
    // not structured fields.
    if ALL_KV.is_match(body) {
        return (body.to_string(), FieldMap::new());
    }

    // Try to find trailing key=value pairs
    if let Some(m) = TRAILING_FIELDS.find(body) {
        let before = body[..m.start()].trim_end();
        if !before.is_empty() {
            // There's message text before the fields
            let fields = parse_kv_fields(m.as_str());
            return (before.to_string(), fields);
        }
    }

    // No trailing fields found — entire body is the message
    (body.to_string(), FieldMap::new())
}

#[cfg(test)]
mod tests {
    use chrono::Datelike as _;
    use rstest::rstest;

    use super::*;
    use crate::model::entry::Level;

    fn fixture_lines() -> Vec<String> {
        let content = std::fs::read_to_string(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/tests/fixtures/full.log"
        ))
        .expect("fixture file should exist");
        content.lines().map(String::from).collect()
    }

    #[test]
    fn parses_all_fixture_lines() {
        let mut parser = FullParser::new();
        let lines = fixture_lines();
        let entries: Vec<LogEntry> = lines.iter().flat_map(|l| parser.feed_line(l)).collect();
        assert_eq!(entries.len(), 12);
    }

    #[test]
    fn first_entry_no_spans() {
        let mut parser = FullParser::new();
        let lines = fixture_lines();
        let entries: Vec<LogEntry> = lines.iter().flat_map(|l| parser.feed_line(l)).collect();
        let entry = &entries[0];

        assert_eq!(entry.level, Level::Info);
        assert_eq!(entry.target, "fmt");
        assert_eq!(entry.message, "preparing to shave yaks");
        assert_eq!(entry.fields.get("number_of_yaks"), Some(&Value::Integer(3)));
        assert!(entry.spans.is_empty());
        let ts = entry.timestamp.expect("should have timestamp");
        assert_eq!(ts.year(), 2022);
    }

    #[test]
    fn entry_with_single_span() {
        let mut parser = FullParser::new();
        let lines = fixture_lines();
        let entries: Vec<LogEntry> = lines.iter().flat_map(|l| parser.feed_line(l)).collect();
        // Line 2 (index 1): INFO with one span
        let entry = &entries[1];

        assert_eq!(entry.level, Level::Info);
        assert_eq!(entry.target, "fmt::yak_shave");
        assert_eq!(entry.message, "shaving yaks");
        assert!(entry.fields.is_empty());
        assert_eq!(entry.spans.len(), 1);
        assert_eq!(entry.spans[0].name, "shaving_yaks");
        assert_eq!(entry.spans[0].fields.get("yaks"), Some(&Value::Integer(3)));
    }

    #[test]
    fn entry_with_two_spans_and_trailing_field() {
        let mut parser = FullParser::new();
        let lines = fixture_lines();
        let entries: Vec<LogEntry> = lines.iter().flat_map(|l| parser.feed_line(l)).collect();
        // Line 3 (index 2): TRACE with two spans and excitement field
        let entry = &entries[2];

        assert_eq!(entry.level, Level::Trace);
        assert_eq!(entry.target, "fmt::yak_shave");
        assert_eq!(entry.message, "hello! I'm gonna shave a yak");
        assert_eq!(
            entry.fields.get("excitement"),
            Some(&Value::String("yay!".to_string()))
        );
        assert_eq!(entry.spans.len(), 2);
        assert_eq!(entry.spans[0].name, "shaving_yaks");
        assert_eq!(entry.spans[1].name, "shave");
        assert_eq!(entry.spans[1].fields.get("yak"), Some(&Value::Integer(1)));
    }

    #[test]
    fn message_that_looks_like_kv_is_preserved_as_message() {
        let mut parser = FullParser::new();
        let lines = fixture_lines();
        let entries: Vec<LogEntry> = lines.iter().flat_map(|l| parser.feed_line(l)).collect();
        // Line 5 (index 4): message is "yak=1 shaved=true" — no separate fields
        let entry = &entries[4];

        assert_eq!(entry.level, Level::Debug);
        assert_eq!(entry.target, "fmt::yak_shave");
        assert_eq!(entry.message, "yak=1 shaved=true");
        assert!(entry.fields.is_empty());
    }

    #[test]
    fn last_entry_error_with_field() {
        let mut parser = FullParser::new();
        let lines = fixture_lines();
        let entries: Vec<LogEntry> = lines.iter().flat_map(|l| parser.feed_line(l)).collect();
        let entry = entries.last().expect("should have entries");

        assert_eq!(entry.level, Level::Error);
        assert_eq!(entry.target, "fmt");
        assert_eq!(entry.message, "failed to shave yaks");
        assert_eq!(
            entry.fields.get("error"),
            Some(&Value::String("too many yaks".to_string()))
        );
        assert!(entry.spans.is_empty());
    }

    #[test]
    fn warn_entry() {
        let mut parser = FullParser::new();
        let lines = fixture_lines();
        let entries: Vec<LogEntry> = lines.iter().flat_map(|l| parser.feed_line(l)).collect();
        // Line 10 (index 9): WARN
        let entry = &entries[9];

        assert_eq!(entry.level, Level::Warn);
        assert_eq!(entry.target, "fmt::yak_shave");
        assert_eq!(entry.message, "could not locate yak");
        assert!(entry.fields.is_empty());
        assert_eq!(entry.spans.len(), 2);
    }

    #[rstest]
    #[case("", 0)]
    #[case("   ", 0)]
    #[case("not a log line at all", 0)]
    #[case("{json}", 0)]
    fn edge_cases(#[case] input: &str, #[case] expected_count: usize) {
        let mut parser = FullParser::new();
        let entries = parser.feed_line(input);
        assert_eq!(entries.len(), expected_count);
    }

    #[test]
    fn raw_line_preserved() {
        let line = "2022-02-15T18:40:14.289898Z  INFO fmt: hello world";
        let mut parser = FullParser::new();
        let entries = parser.feed_line(line);
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].raw, line);
    }

    #[rstest]
    #[case(3, Level::Trace, "fmt::yak_shave", "yak shaved successfully")]
    #[case(7, Level::Debug, "fmt::yak_shave", "yak=2 shaved=true")]
    #[case(10, Level::Debug, "fmt::yak_shave", "yak=3 shaved=false")]
    fn spot_check_entries(
        #[case] index: usize,
        #[case] expected_level: Level,
        #[case] expected_target: &str,
        #[case] expected_message: &str,
    ) {
        let mut parser = FullParser::new();
        let lines = fixture_lines();
        let entries: Vec<LogEntry> = lines.iter().flat_map(|l| parser.feed_line(l)).collect();
        let entry = &entries[index];

        assert_eq!(entry.level, expected_level);
        assert_eq!(entry.target, expected_target);
        assert_eq!(entry.message, expected_message);
    }
}
