use crate::filter::predicate::FilterPredicate;
use crate::model::entry::{LogEntry, SpanContext, Value};

#[derive(Debug, Clone)]
pub enum SpanFilterKind {
    /// Entry must have a span with this exact name.
    HasSpan(String),
    /// Entry must have a span with name matching a glob pattern (supports `*` wildcard).
    SpanNameMatch(String),
    /// Entry must have a span containing a field with given name and optional value.
    /// If `span_name` is Some, only that span is checked.
    SpanField {
        span_name: Option<String>,
        field_name: String,
        value: Option<Value>,
    },
}

pub struct SpanFilter {
    kind: SpanFilterKind,
}

/// Match a name against a glob pattern that supports `*` as a wildcard for any sequence
/// of characters.
fn glob_matches(pattern: &str, name: &str) -> bool {
    let parts: Vec<&str> = pattern.split('*').collect();

    // No wildcard: exact match.
    if parts.len() == 1 {
        return pattern == name;
    }

    let mut pos = 0;

    for (i, part) in parts.iter().enumerate() {
        if part.is_empty() {
            continue;
        }

        if i == 0 {
            // First segment must be a prefix.
            if !name.starts_with(part) {
                return false;
            }
            pos = part.len();
        } else if i == parts.len() - 1 {
            // Last segment must be a suffix.
            if !name[pos..].ends_with(part) {
                return false;
            }
            pos = name.len();
        } else {
            // Middle segments must appear in order.
            match name[pos..].find(part) {
                Some(offset) => pos += offset + part.len(),
                None => return false,
            }
        }
    }

    true
}

fn span_has_field(span: &SpanContext, field_name: &str, value: &Option<Value>) -> bool {
    match span.fields.get(field_name) {
        Some(v) => match value {
            Some(expected) => v == expected,
            None => true,
        },
        None => false,
    }
}

impl SpanFilter {
    /// Filter for entries that have a span with the given exact name.
    pub fn has_span(name: &str) -> Self {
        Self {
            kind: SpanFilterKind::HasSpan(name.to_string()),
        }
    }

    /// Filter for entries that have a span whose name matches a glob pattern
    /// (supports `*` wildcard).
    pub fn span_name_match(pattern: &str) -> Self {
        Self {
            kind: SpanFilterKind::SpanNameMatch(pattern.to_string()),
        }
    }

    /// Filter for entries that have a span containing a field.
    ///
    /// - `span_name`: if Some, only check spans with this name
    /// - `field_name`: the field that must exist
    /// - `value`: if Some, the field must also equal this value
    pub fn span_field(span_name: Option<&str>, field_name: &str, value: Option<Value>) -> Self {
        Self {
            kind: SpanFilterKind::SpanField {
                span_name: span_name.map(|s| s.to_string()),
                field_name: field_name.to_string(),
                value,
            },
        }
    }
}

impl FilterPredicate for SpanFilter {
    fn matches(&self, entry: &LogEntry) -> bool {
        match &self.kind {
            SpanFilterKind::HasSpan(name) => entry.spans.iter().any(|s| s.name == *name),
            SpanFilterKind::SpanNameMatch(pattern) => {
                entry.spans.iter().any(|s| glob_matches(pattern, &s.name))
            }
            SpanFilterKind::SpanField {
                span_name,
                field_name,
                value,
            } => {
                let spans_to_check: Box<dyn Iterator<Item = &SpanContext>> = match span_name {
                    Some(name) => Box::new(entry.spans.iter().filter(|s| s.name == *name)),
                    None => Box::new(entry.spans.iter()),
                };
                spans_to_check
                    .into_iter()
                    .any(|s| span_has_field(s, field_name, value))
            }
        }
    }

    fn description(&self) -> String {
        match &self.kind {
            SpanFilterKind::HasSpan(name) => format!("in span {name}"),
            SpanFilterKind::SpanNameMatch(pattern) => format!("in span matching {pattern}"),
            SpanFilterKind::SpanField {
                span_name,
                field_name,
                value,
            } => {
                let scope = match span_name {
                    Some(name) => format!("span {name}"),
                    None => "any span".to_string(),
                };
                match value {
                    Some(v) => format!("{scope} has {field_name} = {v}"),
                    None => format!("{scope} has field {field_name}"),
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::entry::Level;
    use rstest::rstest;
    use std::collections::BTreeMap;

    fn make_entry_with_spans(
        fields: &[(&str, Value)],
        spans: &[(&str, &[(&str, Value)])],
    ) -> LogEntry {
        let entry_fields: BTreeMap<String, Value> = fields
            .iter()
            .map(|(k, v)| (k.to_string(), v.clone()))
            .collect();

        let span_contexts: Vec<SpanContext> = spans
            .iter()
            .map(|(name, sf)| SpanContext {
                name: name.to_string(),
                fields: sf.iter().map(|(k, v)| (k.to_string(), v.clone())).collect(),
            })
            .collect();

        LogEntry {
            timestamp: None,
            level: Level::Info,
            target: "test".to_string(),
            message: "test message".to_string(),
            fields: entry_fields,
            spans: span_contexts,
            source_location: None,
            raw: String::new(),
        }
    }

    // --- HasSpan tests ---

    #[rstest]
    #[case("request", true)]
    #[case("handler", true)]
    #[case("nonexistent", false)]
    fn test_has_span(#[case] span_name: &str, #[case] expected: bool) {
        let entry = make_entry_with_spans(
            &[],
            &[
                ("request", &[]),
                ("handler", &[("method", Value::String("GET".into()))]),
            ],
        );
        let filter = SpanFilter::has_span(span_name);
        assert_eq!(filter.matches(&entry), expected);
    }

    #[test]
    fn test_has_span_no_spans() {
        let entry = make_entry_with_spans(&[], &[]);
        let filter = SpanFilter::has_span("anything");
        assert!(!filter.matches(&entry));
    }

    // --- SpanNameMatch tests ---

    #[rstest]
    #[case("req*", true)]
    #[case("*quest", true)]
    #[case("*que*", true)]
    #[case("request", true)]
    #[case("*handler", true)]
    #[case("handle*", true)]
    #[case("*dle*", true)]
    #[case("nope*", false)]
    #[case("*nope", false)]
    fn test_span_name_match(#[case] pattern: &str, #[case] expected: bool) {
        let entry = make_entry_with_spans(&[], &[("request", &[]), ("handler", &[])]);
        let filter = SpanFilter::span_name_match(pattern);
        assert_eq!(filter.matches(&entry), expected);
    }

    #[test]
    fn test_span_name_match_wildcard_all() {
        let entry = make_entry_with_spans(&[], &[("anything", &[])]);
        let filter = SpanFilter::span_name_match("*");
        assert!(filter.matches(&entry));
    }

    #[test]
    fn test_span_name_match_no_spans() {
        let entry = make_entry_with_spans(&[], &[]);
        let filter = SpanFilter::span_name_match("*");
        assert!(!filter.matches(&entry));
    }

    // --- SpanField tests ---

    #[test]
    fn test_span_field_exists_any_span() {
        let entry = make_entry_with_spans(
            &[],
            &[("request", &[("method", Value::String("GET".into()))])],
        );
        let filter = SpanFilter::span_field(None, "method", None);
        assert!(filter.matches(&entry));
    }

    #[test]
    fn test_span_field_exists_specific_span() {
        let entry = make_entry_with_spans(
            &[],
            &[
                ("request", &[("method", Value::String("GET".into()))]),
                ("handler", &[("status", Value::Integer(200))]),
            ],
        );
        // Field exists in the right span.
        let filter = SpanFilter::span_field(Some("request"), "method", None);
        assert!(filter.matches(&entry));

        // Field doesn't exist in the specified span.
        let filter = SpanFilter::span_field(Some("handler"), "method", None);
        assert!(!filter.matches(&entry));
    }

    #[test]
    fn test_span_field_with_value_match() {
        let entry = make_entry_with_spans(
            &[],
            &[("request", &[("method", Value::String("GET".into()))])],
        );
        let filter =
            SpanFilter::span_field(Some("request"), "method", Some(Value::String("GET".into())));
        assert!(filter.matches(&entry));
    }

    #[test]
    fn test_span_field_with_value_mismatch() {
        let entry = make_entry_with_spans(
            &[],
            &[("request", &[("method", Value::String("GET".into()))])],
        );
        let filter = SpanFilter::span_field(
            Some("request"),
            "method",
            Some(Value::String("POST".into())),
        );
        assert!(!filter.matches(&entry));
    }

    #[test]
    fn test_span_field_missing_field() {
        let entry = make_entry_with_spans(
            &[],
            &[("request", &[("method", Value::String("GET".into()))])],
        );
        let filter = SpanFilter::span_field(None, "nonexistent", None);
        assert!(!filter.matches(&entry));
    }

    #[test]
    fn test_span_field_no_spans() {
        let entry = make_entry_with_spans(&[], &[]);
        let filter = SpanFilter::span_field(None, "method", None);
        assert!(!filter.matches(&entry));
    }

    // --- Description tests ---

    #[test]
    fn test_description_has_span() {
        let filter = SpanFilter::has_span("request");
        assert_eq!(filter.description(), "in span request");
    }

    #[test]
    fn test_description_span_name_match() {
        let filter = SpanFilter::span_name_match("req*");
        assert_eq!(filter.description(), "in span matching req*");
    }

    #[test]
    fn test_description_span_field_any() {
        let filter = SpanFilter::span_field(None, "method", None);
        assert_eq!(filter.description(), "any span has field method");
    }

    #[test]
    fn test_description_span_field_specific_with_value() {
        let filter =
            SpanFilter::span_field(Some("request"), "method", Some(Value::String("GET".into())));
        assert_eq!(filter.description(), "span request has method = GET");
    }

    // --- glob_matches unit tests ---

    #[rstest]
    #[case("*", "anything", true)]
    #[case("*", "", true)]
    #[case("exact", "exact", true)]
    #[case("exact", "other", false)]
    #[case("pre*", "prefix", true)]
    #[case("pre*", "other", false)]
    #[case("*fix", "suffix", true)]
    #[case("*fix", "other", false)]
    #[case("*mid*", "a_middle_b", true)]
    #[case("*mid*", "nomatch", false)]
    #[case("a*b*c", "aXbYc", true)]
    #[case("a*b*c", "abc", true)]
    #[case("a*b*c", "aXc", false)]
    fn test_glob_matches(#[case] pattern: &str, #[case] name: &str, #[case] expected: bool) {
        assert_eq!(glob_matches(pattern, name), expected);
    }
}
