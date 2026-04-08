use std::sync::LazyLock;

use regex::Regex;

use crate::model::entry::LogEntry;
use crate::parse::LineParser;
use crate::parse::common::{parse_kv_fields, parse_level, parse_timestamp};

/// Regex for the compact log format.
///
/// Captures: timestamp, level, target, and the rest (message + trailing kv fields).
///
/// The target is everything up to the first `: ` that isn't preceded by another `:`.
/// We match the target greedily up to `: ` where the colon is not part of `::`.
static COMPACT_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"^(?P<timestamp>\d{4}-\d{2}-\d{2}T\S+)\s+(?P<level>\w+)\s+(?P<target>[^:]+(?:::[^:]+)*?):\s+(?P<rest>.+)$",
    )
    .expect("invalid compact regex")
});

/// Regex to match a key=value pair token.
/// Matches: word_chars = (quoted_string | unquoted_non_whitespace)
static KV_PAIR_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"^(?P<key>[a-zA-Z_][a-zA-Z0-9_./-]*)=(?:"[^"]*"|\S+)$"#)
        .expect("invalid kv pair regex")
});

pub struct CompactParser;

impl Default for CompactParser {
    fn default() -> Self {
        Self::new()
    }
}

impl CompactParser {
    pub fn new() -> Self {
        Self
    }
}

/// Split the "rest" portion (after `target: `) into message and trailing key=value fields.
///
/// Strategy: split by whitespace from the right, collecting tokens that look like `key=value`.
/// Everything to the left of the first non-kv token (from the right) is the message.
fn split_message_and_fields(rest: &str) -> (&str, &str) {
    // Split into whitespace-separated tokens, but we need to be careful with quoted values.
    // Tokenize respecting quotes.
    let tokens = tokenize_respecting_quotes(rest);

    // Scan from the right to find where kv pairs start.
    let mut kv_start_idx = tokens.len();
    for i in (0..tokens.len()).rev() {
        let token = &rest[tokens[i].0..tokens[i].1];
        if KV_PAIR_RE.is_match(token) {
            kv_start_idx = i;
        } else {
            break;
        }
    }

    if kv_start_idx == tokens.len() {
        // No kv pairs found — everything is the message.
        (rest, "")
    } else {
        let fields_start = tokens[kv_start_idx].0;
        let message = rest[..fields_start].trim_end();
        let fields = &rest[fields_start..];
        (message, fields)
    }
}

/// Return (start, end) byte offsets for each whitespace-separated token,
/// treating quoted strings (key="value with spaces") as a single token.
fn tokenize_respecting_quotes(s: &str) -> Vec<(usize, usize)> {
    let mut tokens = Vec::new();
    let bytes = s.as_bytes();
    let mut i = 0;

    while i < bytes.len() {
        // Skip whitespace
        if bytes[i].is_ascii_whitespace() {
            i += 1;
            continue;
        }

        let start = i;

        // Check if this token contains a quoted value: scan for = then "
        while i < bytes.len() && !bytes[i].is_ascii_whitespace() {
            if bytes[i] == b'"' {
                // Inside quotes — scan to closing quote
                i += 1;
                while i < bytes.len() && bytes[i] != b'"' {
                    if bytes[i] == b'\\' {
                        i += 1; // skip escaped char
                    }
                    i += 1;
                }
                if i < bytes.len() {
                    i += 1; // skip closing quote
                }
            } else {
                i += 1;
            }
        }

        tokens.push((start, i));
    }

    tokens
}

fn parse_compact_line(line: &str) -> Option<LogEntry> {
    let caps = COMPACT_RE.captures(line)?;

    let timestamp_str = caps.name("timestamp").unwrap().as_str();
    let timestamp = parse_timestamp(timestamp_str);

    let level_str = caps.name("level").unwrap().as_str();
    let level = parse_level(level_str)?;

    let target = caps.name("target").unwrap().as_str().trim().to_string();
    let rest = caps.name("rest").unwrap().as_str();

    let (message, fields_str) = split_message_and_fields(rest);
    let fields = if fields_str.is_empty() {
        std::collections::BTreeMap::new()
    } else {
        parse_kv_fields(fields_str)
    };

    Some(LogEntry {
        timestamp,
        level,
        target,
        message: message.to_string(),
        fields,
        spans: Vec::new(),
        source_location: None,
        raw: line.to_string(),
    })
}

impl LineParser for CompactParser {
    fn feed_line(&mut self, line: &str) -> Vec<LogEntry> {
        if line.trim().is_empty() {
            return Vec::new();
        }
        match parse_compact_line(line) {
            Some(entry) => vec![entry],
            None => Vec::new(),
        }
    }

    fn flush(&mut self) -> Option<LogEntry> {
        None
    }
}

#[cfg(test)]
mod tests {
    use rstest::rstest;

    use crate::model::entry::{Level, Value};
    use crate::parse::LineParser as _;

    use super::*;

    fn fixture_lines() -> Vec<String> {
        let content =
            std::fs::read_to_string("tests/fixtures/compact.log").expect("fixture not found");
        content.lines().map(String::from).collect()
    }

    #[test]
    fn parses_all_fixture_lines() {
        let lines = fixture_lines();
        let mut parser = CompactParser::new();
        let mut entries = Vec::new();
        for line in &lines {
            entries.extend(parser.feed_line(line));
        }
        if let Some(e) = parser.flush() {
            entries.push(e);
        }
        assert_eq!(
            entries.len(),
            12,
            "expected 12 entries from compact fixture"
        );
    }

    #[rstest]
    #[case(0, Level::Info, "fmt_compact", "preparing to shave yaks", &[("number_of_yaks", Value::Integer(3))])]
    #[case(1, Level::Info, "fmt_compact::yak_shave", "shaving yaks", &[("yaks", Value::Integer(3))])]
    #[case(2, Level::Trace, "fmt_compact::yak_shave", "hello! I'm gonna shave a yak", &[("excitement", Value::String("yay!".into())), ("yak", Value::Integer(1)), ("yaks", Value::Integer(3))])]
    #[case(9, Level::Warn, "fmt_compact::yak_shave", "could not locate yak", &[("yak", Value::Integer(3)), ("yaks", Value::Integer(3))])]
    #[case(11, Level::Error, "fmt_compact", "failed to shave yaks", &[("error", Value::String("too many yaks".into()))])]
    fn parse_specific_entries(
        #[case] line_idx: usize,
        #[case] expected_level: Level,
        #[case] expected_target: &str,
        #[case] expected_message: &str,
        #[case] expected_fields: &[(&str, Value)],
    ) {
        let lines = fixture_lines();
        let mut parser = CompactParser::new();
        let entries: Vec<LogEntry> = lines.iter().flat_map(|l| parser.feed_line(l)).collect();

        let entry = &entries[line_idx];
        assert_eq!(entry.level, expected_level);
        assert_eq!(entry.target, expected_target);
        assert_eq!(entry.message, expected_message);
        for (key, val) in expected_fields {
            assert_eq!(entry.fields.get(*key), Some(val), "field '{key}' mismatch");
        }
    }

    #[test]
    fn timestamp_is_parsed() {
        let lines = fixture_lines();
        let mut parser = CompactParser::new();
        let entries: Vec<LogEntry> = lines.iter().flat_map(|l| parser.feed_line(l)).collect();

        let ts = entries[0].timestamp.expect("timestamp should be present");
        assert_eq!(ts.year(), 2022);
        assert_eq!(ts.month(), 2);
        assert_eq!(ts.day(), 17);
    }

    #[test]
    fn empty_line_produces_no_entries() {
        let mut parser = CompactParser::new();
        assert!(parser.feed_line("").is_empty());
        assert!(parser.feed_line("   ").is_empty());
    }

    #[test]
    fn malformed_line_produces_no_entries() {
        let mut parser = CompactParser::new();
        assert!(parser.feed_line("this is not a log line").is_empty());
        assert!(parser.feed_line("2022-01-01T00:00:00Z BOGUS").is_empty());
    }

    #[test]
    fn message_only_entry_no_fields() {
        // Line 5 (0-indexed=4): `DEBUG fmt_compact::yak_shave: yak=1 shaved=true yaks=3`
        // This has NO message text — it's all fields.
        let lines = fixture_lines();
        let mut parser = CompactParser::new();
        let entries: Vec<LogEntry> = lines.iter().flat_map(|l| parser.feed_line(l)).collect();

        let entry = &entries[4];
        assert_eq!(entry.level, Level::Debug);
        // All tokens are kv pairs, so message should be empty
        assert_eq!(entry.message, "");
        assert_eq!(entry.fields.get("yak"), Some(&Value::Integer(1)));
        assert_eq!(entry.fields.get("shaved"), Some(&Value::Bool(true)));
        assert_eq!(entry.fields.get("yaks"), Some(&Value::Integer(3)));
    }

    #[test]
    fn raw_is_preserved() {
        let lines = fixture_lines();
        let mut parser = CompactParser::new();
        let entries: Vec<LogEntry> = lines.iter().flat_map(|l| parser.feed_line(l)).collect();

        assert_eq!(entries[0].raw, lines[0]);
    }

    use chrono::Datelike as _;
}
