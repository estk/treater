use std::collections::BTreeMap;

use chrono::{DateTime, Utc};
use regex::Regex;

use crate::model::entry::{Level, SpanContext, Value};

/// Parse a tracing log level string.
pub fn parse_level(s: &str) -> Option<Level> {
    match s.trim().to_uppercase().as_str() {
        "TRACE" => Some(Level::Trace),
        "DEBUG" => Some(Level::Debug),
        "INFO" => Some(Level::Info),
        "WARN" | "WARNING" => Some(Level::Warn),
        "ERROR" => Some(Level::Error),
        _ => None,
    }
}

/// Parse an ISO 8601 timestamp as produced by tracing_subscriber.
pub fn parse_timestamp(s: &str) -> Option<DateTime<Utc>> {
    // tracing_subscriber produces timestamps like: 2022-02-15T18:40:14.289898Z
    s.parse::<DateTime<Utc>>().ok()
}

/// Parse key=value fields from a string like `field1=val1 field2="quoted val"`.
pub fn parse_kv_fields(s: &str) -> BTreeMap<String, Value> {
    let mut fields = BTreeMap::new();
    let mut remaining = s.trim();

    while !remaining.is_empty() {
        // Find the key (everything up to '=')
        let Some(eq_pos) = remaining.find('=') else {
            break;
        };
        let key = remaining[..eq_pos].trim().to_string();
        remaining = &remaining[eq_pos + 1..];

        // Parse the value
        let (value, rest) = parse_value(remaining);
        if !key.is_empty() {
            fields.insert(key, value);
        }
        remaining = rest.trim_start();
    }

    fields
}

/// Parse a single value from the start of a string, returning the value and remaining input.
fn parse_value(s: &str) -> (Value, &str) {
    let s = s.trim_start();
    if s.is_empty() {
        return (Value::String(String::new()), s);
    }

    // Quoted string
    if let Some(rest) = s.strip_prefix('"') {
        let mut end = 0;
        let mut escaped = false;
        for (i, ch) in rest.char_indices() {
            if escaped {
                escaped = false;
                continue;
            }
            if ch == '\\' {
                escaped = true;
                continue;
            }
            if ch == '"' {
                end = i;
                break;
            }
        }
        let val = &rest[..end];
        let remaining = if end + 1 < rest.len() {
            &rest[end + 1..]
        } else {
            ""
        };
        return (Value::String(val.to_string()), remaining);
    }

    // Unquoted: read until whitespace or end
    let end = s.find(|c: char| c.is_whitespace()).unwrap_or(s.len());
    let val_str = &s[..end];
    let remaining = &s[end..];

    (Value::from_str_infer(val_str), remaining)
}

/// Parse a span chain like `span1{field=val}:span2{field=val}:` from the Full format.
/// Returns the parsed span contexts and the remaining string after the span chain.
pub fn parse_span_chain_full(s: &str) -> (Vec<SpanContext>, &str) {
    let mut spans = Vec::new();
    let mut remaining = s;

    loop {
        remaining = remaining.trim_start();
        if remaining.is_empty() {
            break;
        }

        // Try to match: name{fields}: or name:
        // Look for either '{' or ':' as the delimiter after the span name
        let name_end = remaining.find(['{', ':']).unwrap_or(remaining.len());

        if name_end == 0 || name_end == remaining.len() {
            break;
        }

        let name = remaining[..name_end].to_string();

        // Check if this looks like a span name (not a module path with ::)
        // Module paths use :: while span chains use single :
        if remaining[name_end..].starts_with("::") {
            // This is a module path, not a span — we've reached the target
            break;
        }

        if remaining[name_end..].starts_with('{') {
            // Has fields: parse until matching '}'
            let fields_start = name_end + 1;
            let fields_end = remaining[fields_start..]
                .find('}')
                .map(|i| fields_start + i)
                .unwrap_or(remaining.len());
            let fields_str = &remaining[fields_start..fields_end];
            let fields = parse_kv_fields(fields_str);

            spans.push(SpanContext { name, fields });

            // Skip past '}:'
            remaining = &remaining[fields_end + 1..];
            if remaining.starts_with(':') {
                remaining = &remaining[1..];
            }
        } else if remaining[name_end..].starts_with(':') {
            // No fields, just `name:`
            spans.push(SpanContext {
                name,
                fields: BTreeMap::new(),
            });
            remaining = &remaining[name_end + 1..];
        } else {
            break;
        }
    }

    (spans, remaining)
}

/// Check if a log line contains braced span context like `name{field=val}:`.
pub fn has_braced_span_context(line: &str) -> bool {
    // Pattern: word characters followed by {, some content, then }:
    // This distinguishes Full format from Compact
    lazy_static_regex(r"\w+\{[^}]*\}:").is_match(line)
}

fn lazy_static_regex(pattern: &str) -> Regex {
    // In production we'd use LazyLock, but for now this is fine
    // since these are only called during format detection (once per source)
    Regex::new(pattern).expect("invalid regex pattern")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_levels() {
        assert_eq!(parse_level("INFO"), Some(Level::Info));
        assert_eq!(parse_level("TRACE"), Some(Level::Trace));
        assert_eq!(parse_level("DEBUG"), Some(Level::Debug));
        assert_eq!(parse_level("WARN"), Some(Level::Warn));
        assert_eq!(parse_level("ERROR"), Some(Level::Error));
        assert_eq!(parse_level(" info "), Some(Level::Info));
        assert_eq!(parse_level("bogus"), None);
    }

    #[test]
    fn parse_timestamps() {
        let ts = parse_timestamp("2022-02-15T18:40:14.289898Z");
        assert!(ts.is_some());
        assert_eq!(ts.unwrap().year(), 2022);
    }

    #[test]
    fn parse_kv_simple() {
        let fields = parse_kv_fields("number_of_yaks=3 name=\"fred\"");
        assert_eq!(fields.get("number_of_yaks"), Some(&Value::Integer(3)));
        assert_eq!(fields.get("name"), Some(&Value::String("fred".to_string())));
    }

    #[test]
    fn parse_kv_empty() {
        let fields = parse_kv_fields("");
        assert!(fields.is_empty());
    }

    #[test]
    fn parse_span_chain_with_fields() {
        let (spans, rest) =
            parse_span_chain_full("shaving_yaks{yaks=3}:shave{yak=1}: fmt::yak_shave: hello");
        assert_eq!(spans.len(), 2);
        assert_eq!(spans[0].name, "shaving_yaks");
        assert_eq!(spans[0].fields.get("yaks"), Some(&Value::Integer(3)));
        assert_eq!(spans[1].name, "shave");
        assert_eq!(spans[1].fields.get("yak"), Some(&Value::Integer(1)));
        assert!(rest.contains("fmt::yak_shave"));
    }

    use chrono::Datelike as _;
}
