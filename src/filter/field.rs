use crate::filter::predicate::FilterPredicate;
use crate::model::entry::{LogEntry, Value};

#[derive(Debug, Clone, PartialEq)]
pub enum FieldOp {
    /// ==
    Eq,
    /// !=
    NotEq,
    /// >
    Gt,
    /// <
    Lt,
    /// >=
    Gte,
    /// <=
    Lte,
    /// Substring match (string values only)
    Contains,
}

impl FieldOp {
    pub fn as_str(&self) -> &'static str {
        match self {
            FieldOp::Eq => "==",
            FieldOp::NotEq => "!=",
            FieldOp::Gt => ">",
            FieldOp::Lt => "<",
            FieldOp::Gte => ">=",
            FieldOp::Lte => "<=",
            FieldOp::Contains => "contains",
        }
    }

    /// Evaluate this operator against a candidate value and a target value.
    pub fn eval(&self, candidate: &Value, target: &Value) -> bool {
        match self {
            FieldOp::Eq => match (candidate, target) {
                (Value::Bool(a), Value::Bool(b)) => a == b,
                _ => compare_values(candidate, target) == Some(std::cmp::Ordering::Equal),
            },
            FieldOp::NotEq => match (candidate, target) {
                (Value::Bool(a), Value::Bool(b)) => a != b,
                _ => compare_values(candidate, target) != Some(std::cmp::Ordering::Equal),
            },
            FieldOp::Gt => compare_values(candidate, target)
                .is_some_and(|ord| ord == std::cmp::Ordering::Greater),
            FieldOp::Lt => {
                compare_values(candidate, target).is_some_and(|ord| ord == std::cmp::Ordering::Less)
            }
            FieldOp::Gte => {
                compare_values(candidate, target).is_some_and(|ord| ord != std::cmp::Ordering::Less)
            }
            FieldOp::Lte => compare_values(candidate, target)
                .is_some_and(|ord| ord != std::cmp::Ordering::Greater),
            FieldOp::Contains => match (candidate, target) {
                (Value::String(haystack), Value::String(needle)) => {
                    haystack.contains(needle.as_str())
                }
                _ => false,
            },
        }
    }
}

pub struct FieldFilter {
    field_name: String,
    op: FieldOp,
    value: Value,
}

/// Compare two Value instances, returning an Ordering if the types are compatible.
///
/// Compatible pairs: Integer-Integer, Float-Float, Integer-Float (promoted),
/// String-String (lexicographic). All other combinations return None.
fn compare_values(a: &Value, b: &Value) -> Option<std::cmp::Ordering> {
    match (a, b) {
        (Value::Integer(x), Value::Integer(y)) => x.partial_cmp(y),
        (Value::Float(x), Value::Float(y)) => x.partial_cmp(y),
        (Value::Integer(x), Value::Float(y)) => (*x as f64).partial_cmp(y),
        (Value::Float(x), Value::Integer(y)) => x.partial_cmp(&(*y as f64)),
        (Value::String(x), Value::String(y)) => Some(x.cmp(y)),
        _ => None,
    }
}

impl FieldFilter {
    pub fn new(field_name: &str, op: FieldOp, value: Value) -> Self {
        Self {
            field_name: field_name.to_string(),
            op,
            value,
        }
    }

    /// Parse a DSL string into a FieldFilter.
    ///
    /// Supported formats:
    /// - `"field == value"` — equality
    /// - `"field != value"` — inequality
    /// - `"field > value"` — greater than
    /// - `"field < value"` — less than
    /// - `"field >= value"` — greater than or equal
    /// - `"field <= value"` — less than or equal
    /// - `"field contains value"` — substring match
    ///
    /// Values are type-inferred via `Value::from_str_infer`.
    pub fn parse(dsl: &str) -> Result<Self, String> {
        let dsl = dsl.trim();

        // Try two-char operators first, then single-char, then keyword operators.
        let operators: &[(&str, FieldOp)] = &[
            (">=", FieldOp::Gte),
            ("<=", FieldOp::Lte),
            ("==", FieldOp::Eq),
            ("!=", FieldOp::NotEq),
            (">", FieldOp::Gt),
            ("<", FieldOp::Lt),
            ("contains", FieldOp::Contains),
        ];

        for (token, op) in operators {
            if let Some(pos) = dsl.find(token) {
                let field_name = dsl[..pos].trim();
                let value_str = dsl[pos + token.len()..].trim();

                if field_name.is_empty() {
                    return Err(format!("missing field name before '{token}'"));
                }
                if value_str.is_empty() {
                    return Err(format!("missing value after '{token}'"));
                }

                return Ok(Self::new(
                    field_name,
                    op.clone(),
                    Value::from_str_infer(value_str),
                ));
            }
        }

        Err(format!("no recognized operator in '{dsl}'"))
    }

    /// Check whether a single Value matches under this filter's operator and target value.
    fn value_matches(&self, candidate: &Value) -> bool {
        self.op.eval(candidate, &self.value)
    }
}

impl FilterPredicate for FieldFilter {
    fn matches(&self, entry: &LogEntry) -> bool {
        // Check entry-level fields.
        if let Some(v) = entry.fields.get(&self.field_name)
            && self.value_matches(v)
        {
            return true;
        }

        // Check span fields.
        for span in &entry.spans {
            if let Some(v) = span.fields.get(&self.field_name)
                && self.value_matches(v)
            {
                return true;
            }
        }

        false
    }

    fn description(&self) -> String {
        let op_str = self.op.as_str();
        let field_name = &self.field_name;
        let value = &self.value;
        format!("{field_name} {op_str} {value}")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::entry::{Level, SpanContext};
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

    // --- Parsing tests ---

    #[rstest]
    #[case("yak == 3", "yak", FieldOp::Eq, Value::Integer(3))]
    #[case("service != auth", "service", FieldOp::NotEq, Value::String("auth".to_string()))]
    #[case("count > 10", "count", FieldOp::Gt, Value::Integer(10))]
    #[case("count < 5", "count", FieldOp::Lt, Value::Integer(5))]
    #[case("count >= 10", "count", FieldOp::Gte, Value::Integer(10))]
    #[case("count <= 10", "count", FieldOp::Lte, Value::Integer(10))]
    #[case("name contains foo", "name", FieldOp::Contains, Value::String("foo".to_string()))]
    #[case("temp == 2.72", "temp", FieldOp::Eq, Value::Float(2.72))]
    #[case("flag == true", "flag", FieldOp::Eq, Value::Bool(true))]
    fn test_parse_valid(
        #[case] dsl: &str,
        #[case] expected_field: &str,
        #[case] expected_op: FieldOp,
        #[case] expected_value: Value,
    ) {
        let filter = FieldFilter::parse(dsl).unwrap();
        assert_eq!(filter.field_name, expected_field);
        assert_eq!(filter.op, expected_op);
        assert_eq!(filter.value, expected_value);
    }

    #[rstest]
    #[case("no operator here")]
    #[case("== 3")]
    #[case("field ==")]
    fn test_parse_invalid(#[case] dsl: &str) {
        assert!(FieldFilter::parse(dsl).is_err());
    }

    // --- Matching tests for each FieldOp ---

    #[rstest]
    #[case(FieldOp::Eq, Value::Integer(42), Value::Integer(42), true)]
    #[case(FieldOp::Eq, Value::Integer(42), Value::Integer(99), false)]
    #[case(FieldOp::NotEq, Value::Integer(42), Value::Integer(99), true)]
    #[case(FieldOp::NotEq, Value::Integer(42), Value::Integer(42), false)]
    #[case(FieldOp::Gt, Value::Integer(10), Value::Integer(5), true)]
    #[case(FieldOp::Gt, Value::Integer(5), Value::Integer(10), false)]
    #[case(FieldOp::Gt, Value::Integer(5), Value::Integer(5), false)]
    #[case(FieldOp::Lt, Value::Integer(3), Value::Integer(10), true)]
    #[case(FieldOp::Lt, Value::Integer(10), Value::Integer(3), false)]
    #[case(FieldOp::Lt, Value::Integer(3), Value::Integer(3), false)]
    #[case(FieldOp::Gte, Value::Integer(10), Value::Integer(5), true)]
    #[case(FieldOp::Gte, Value::Integer(5), Value::Integer(5), true)]
    #[case(FieldOp::Gte, Value::Integer(3), Value::Integer(5), false)]
    #[case(FieldOp::Lte, Value::Integer(3), Value::Integer(5), true)]
    #[case(FieldOp::Lte, Value::Integer(5), Value::Integer(5), true)]
    #[case(FieldOp::Lte, Value::Integer(10), Value::Integer(5), false)]
    fn test_op_integer(
        #[case] op: FieldOp,
        #[case] entry_val: Value,
        #[case] filter_val: Value,
        #[case] expected: bool,
    ) {
        let entry = make_entry_with_spans(&[("x", entry_val)], &[]);
        let filter = FieldFilter::new("x", op, filter_val);
        assert_eq!(filter.matches(&entry), expected);
    }

    #[rstest]
    #[case(FieldOp::Eq, Value::String("hello".into()), Value::String("hello".into()), true)]
    #[case(FieldOp::Eq, Value::String("hello".into()), Value::String("world".into()), false)]
    #[case(FieldOp::Contains, Value::String("hello world".into()), Value::String("world".into()), true)]
    #[case(FieldOp::Contains, Value::String("hello".into()), Value::String("xyz".into()), false)]
    fn test_op_string(
        #[case] op: FieldOp,
        #[case] entry_val: Value,
        #[case] filter_val: Value,
        #[case] expected: bool,
    ) {
        let entry = make_entry_with_spans(&[("s", entry_val)], &[]);
        let filter = FieldFilter::new("s", op, filter_val);
        assert_eq!(filter.matches(&entry), expected);
    }

    #[rstest]
    #[case(Value::Integer(3), Value::Float(3.0), true)]
    #[case(Value::Float(3.0), Value::Integer(3), true)]
    #[case(Value::Integer(2), Value::Float(3.0), false)]
    #[case(Value::Float(2.5), Value::Integer(3), false)]
    fn test_cross_type_eq(
        #[case] entry_val: Value,
        #[case] filter_val: Value,
        #[case] expected: bool,
    ) {
        let entry = make_entry_with_spans(&[("n", entry_val)], &[]);
        let filter = FieldFilter::new("n", FieldOp::Eq, filter_val);
        assert_eq!(filter.matches(&entry), expected);
    }

    #[test]
    fn test_cross_type_gt_int_vs_float() {
        let entry = make_entry_with_spans(&[("n", Value::Integer(5))], &[]);
        let filter = FieldFilter::new("n", FieldOp::Gt, Value::Float(3.5));
        assert!(filter.matches(&entry));
    }

    #[test]
    fn test_mismatched_types_always_false() {
        let entry = make_entry_with_spans(&[("x", Value::String("hello".into()))], &[]);
        let filter = FieldFilter::new("x", FieldOp::Gt, Value::Integer(5));
        assert!(!filter.matches(&entry));
    }

    #[test]
    fn test_contains_non_string_is_false() {
        let entry = make_entry_with_spans(&[("x", Value::Integer(42))], &[]);
        let filter = FieldFilter::new("x", FieldOp::Contains, Value::String("4".into()));
        assert!(!filter.matches(&entry));
    }

    #[test]
    fn test_bool_eq() {
        let entry = make_entry_with_spans(&[("enabled", Value::Bool(true))], &[]);
        let filter = FieldFilter::new("enabled", FieldOp::Eq, Value::Bool(true));
        assert!(filter.matches(&entry));

        let filter = FieldFilter::new("enabled", FieldOp::Eq, Value::Bool(false));
        assert!(!filter.matches(&entry));
    }

    #[test]
    fn test_bool_noteq() {
        let entry = make_entry_with_spans(&[("enabled", Value::Bool(true))], &[]);
        let filter = FieldFilter::new("enabled", FieldOp::NotEq, Value::Bool(false));
        assert!(filter.matches(&entry));

        let filter = FieldFilter::new("enabled", FieldOp::NotEq, Value::Bool(true));
        assert!(!filter.matches(&entry));
    }

    // --- Span field lookup ---

    #[test]
    fn test_matches_span_fields() {
        let entry = make_entry_with_spans(&[], &[("my_span", &[("count", Value::Integer(42))])]);
        let filter = FieldFilter::new("count", FieldOp::Eq, Value::Integer(42));
        assert!(filter.matches(&entry));
    }

    #[test]
    fn test_matches_entry_fields_over_span() {
        let entry = make_entry_with_spans(
            &[("count", Value::Integer(10))],
            &[("my_span", &[("count", Value::Integer(42))])],
        );
        // Entry-level field matches first.
        let filter = FieldFilter::new("count", FieldOp::Eq, Value::Integer(10));
        assert!(filter.matches(&entry));
    }

    #[test]
    fn test_field_not_found_is_false() {
        let entry = make_entry_with_spans(&[("a", Value::Integer(1))], &[]);
        let filter = FieldFilter::new("nonexistent", FieldOp::Eq, Value::Integer(1));
        assert!(!filter.matches(&entry));
    }

    // --- Description ---

    #[test]
    fn test_description() {
        let filter = FieldFilter::new("count", FieldOp::Gte, Value::Integer(5));
        assert_eq!(filter.description(), "count >= 5");
    }
}
