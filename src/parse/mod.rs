pub mod common;
pub mod compact;
pub mod full;
pub mod json;
pub mod pretty;

use crate::model::entry::LogEntry;

/// The detected format of a log source.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Format {
    Json,
    Full,
    Compact,
    Pretty,
}

/// Trait for stateful line-by-line parsers.
///
/// Single-line formats (JSON, Full, Compact) return one entry per line.
/// Multi-line formats (Pretty) accumulate lines and emit entries when
/// a new log event boundary is detected.
pub trait LineParser: Send {
    /// Feed a single line. Returns zero or more parsed entries.
    fn feed_line(&mut self, line: &str) -> Vec<LogEntry>;

    /// Flush any buffered partial entry (e.g., at end of input for Pretty format).
    fn flush(&mut self) -> Option<LogEntry>;
}

/// Auto-detect the log format from the first few lines of input.
///
/// Strategy:
/// 1. JSON: first non-empty line starts with `{`
/// 2. Pretty: second line starts with whitespace followed by "at " or "in "
/// 3. Full: span context contains `name{fields}:` pattern
/// 4. Compact: fallback (same structure as Full but without braced span fields)
pub fn detect_format(lines: &[&str]) -> Option<Format> {
    let first = lines.iter().find(|l| !l.trim().is_empty())?;
    let trimmed = first.trim();

    // JSON: starts with '{'
    if trimmed.starts_with('{') {
        return Some(Format::Json);
    }

    // Pretty: look for indented "at " or "in " on subsequent lines
    if lines.len() >= 2 {
        for line in &lines[1..] {
            let stripped = line.trim_start();
            if stripped.starts_with("at ") || stripped.starts_with("in ") {
                return Some(Format::Pretty);
            }
            // If the next line looks like a new timestamp, stop looking
            if !line.starts_with(' ') && !line.is_empty() {
                break;
            }
        }
    }

    // Full vs Compact: check ALL provided lines for braced span fields like `name{fields}:`
    // A single braced span anywhere means Full format.
    for line in lines {
        if common::has_braced_span_context(line) {
            return Some(Format::Full);
        }
    }

    // No braced spans found. Full and Compact produce identical output for spanless entries,
    // so we default to Full (its parser handles both cases).
    Some(Format::Full)
}

#[cfg(test)]
mod tests {
    use rstest::rstest;

    use super::*;

    #[test]
    fn detect_json() {
        let lines = vec![
            r#"{"timestamp":"2022-02-15T18:47:10.821315Z","level":"INFO","fields":{"message":"test"},"target":"t"}"#,
        ];
        assert_eq!(detect_format(&lines), Some(Format::Json));
    }

    #[test]
    fn detect_pretty() {
        let lines = vec![
            "2022-02-15T18:44:24.535324Z  INFO fmt_pretty: preparing to shave yaks, number_of_yaks: 3",
            "  at examples/examples/fmt-pretty.rs:16 on main",
        ];
        assert_eq!(detect_format(&lines), Some(Format::Pretty));
    }

    #[test]
    fn detect_pretty_with_in_line() {
        let lines = vec![
            "2022-02-15T18:44:24.535442Z TRACE fmt_pretty::yak_shave: hello!",
            "  at examples/examples/fmt/yak_shave.rs:16 on main",
            "  in fmt_pretty::yak_shave::shave with yak: 1",
        ];
        assert_eq!(detect_format(&lines), Some(Format::Pretty));
    }

    #[test]
    fn detect_full_with_spans() {
        let lines = vec![
            "2022-02-15T18:40:14.289974Z  INFO shaving_yaks{yaks=3}: fmt::yak_shave: shaving yaks",
        ];
        assert_eq!(detect_format(&lines), Some(Format::Full));
    }

    #[test]
    fn detect_full_without_spans() {
        // No span context — defaults to Full (indistinguishable from Compact)
        let lines =
            vec!["2022-02-15T18:40:14.289898Z  INFO fmt: preparing to shave yaks number_of_yaks=3"];
        assert_eq!(detect_format(&lines), Some(Format::Full));
    }

    #[test]
    fn detect_empty_returns_none() {
        let lines: Vec<&str> = vec![];
        assert_eq!(detect_format(&lines), None);

        let lines = vec!["", "   "];
        assert_eq!(detect_format(&lines), None);
    }

    #[rstest]
    #[case("tests/fixtures/json.log", Format::Json)]
    #[case("tests/fixtures/full.log", Format::Full)]
    #[case("tests/fixtures/pretty.log", Format::Pretty)]
    fn detect_from_fixture_files(#[case] path: &str, #[case] expected: Format) {
        let content = std::fs::read_to_string(path).expect("fixture file should exist");
        let lines: Vec<&str> = content.lines().take(5).collect();
        assert_eq!(detect_format(&lines), Some(expected));
    }

    #[test]
    fn create_parser_roundtrip_json() {
        let content = std::fs::read_to_string("tests/fixtures/json.log").unwrap();
        let lines: Vec<&str> = content.lines().collect();
        let format = detect_format(&lines[..5.min(lines.len())]).unwrap();
        let mut parser = create_parser(format);
        let entries: Vec<_> = lines.iter().flat_map(|l| parser.feed_line(l)).collect();
        assert_eq!(entries.len(), 12);
    }

    #[test]
    fn create_parser_roundtrip_full() {
        let content = std::fs::read_to_string("tests/fixtures/full.log").unwrap();
        let lines: Vec<&str> = content.lines().collect();
        let format = detect_format(&lines[..5.min(lines.len())]).unwrap();
        let mut parser = create_parser(format);
        let entries: Vec<_> = lines.iter().flat_map(|l| parser.feed_line(l)).collect();
        assert_eq!(entries.len(), 12);
    }

    #[test]
    fn create_parser_roundtrip_pretty() {
        let content = std::fs::read_to_string("tests/fixtures/pretty.log").unwrap();
        let lines: Vec<&str> = content.lines().collect();
        let format = detect_format(&lines[..5.min(lines.len())]).unwrap();
        let mut parser = create_parser(format);
        let mut entries: Vec<_> = lines.iter().flat_map(|l| parser.feed_line(l)).collect();
        if let Some(e) = parser.flush() {
            entries.push(e);
        }
        assert_eq!(entries.len(), 12);
    }
}

/// Create a parser for the given format.
pub fn create_parser(format: Format) -> Box<dyn LineParser> {
    match format {
        Format::Json => Box::new(json::JsonParser::new()),
        Format::Full => Box::new(full::FullParser::new()),
        Format::Compact => Box::new(compact::CompactParser::new()),
        Format::Pretty => Box::new(pretty::PrettyParser::new()),
    }
}
