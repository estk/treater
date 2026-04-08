use crate::filter::field::FieldOp;
use crate::model::entry::{Level, LogEntry, Value};
use winnow::ascii::{Caseless, multispace0};
use winnow::combinator::{alt, delimited, opt, peek};
use winnow::error::{ContextError, ErrMode};
use winnow::prelude::*;
use winnow::stream::Stream;
use winnow::token::take_while;

/// A boolean filter expression supporting AND, OR, NOT, and field comparisons.
///
/// Operator precedence: NOT (highest) > AND > OR (lowest).
/// Parenthesized grouping overrides precedence.
#[derive(Debug, Clone, PartialEq)]
pub enum WhereExpr {
    Comparison {
        field: String,
        op: FieldOp,
        value: Value,
    },
    And(Box<WhereExpr>, Box<WhereExpr>),
    Or(Box<WhereExpr>, Box<WhereExpr>),
    Not(Box<WhereExpr>),
}

impl WhereExpr {
    /// Evaluate this expression against a log entry.
    ///
    /// Pseudo-fields "level", "target", and "message" resolve to the corresponding
    /// LogEntry struct fields. All other field names fall through to entry.fields
    /// then span.fields (same resolution order as FieldFilter).
    pub fn matches(&self, entry: &LogEntry) -> bool {
        match self {
            WhereExpr::Comparison { field, op, value } => {
                eval_field_comparison(entry, field, op, value)
            }
            WhereExpr::And(lhs, rhs) => lhs.matches(entry) && rhs.matches(entry),
            WhereExpr::Or(lhs, rhs) => lhs.matches(entry) || rhs.matches(entry),
            WhereExpr::Not(inner) => !inner.matches(entry),
        }
    }

    /// Human-readable description of this expression.
    pub fn description(&self) -> String {
        match self {
            WhereExpr::Comparison { field, op, value } => {
                format!("{field} {} {value}", op.as_str())
            }
            WhereExpr::And(lhs, rhs) => {
                format!("({} AND {})", lhs.description(), rhs.description())
            }
            WhereExpr::Or(lhs, rhs) => {
                format!("({} OR {})", lhs.description(), rhs.description())
            }
            WhereExpr::Not(inner) => {
                format!("NOT {}", inner.description())
            }
        }
    }

    /// Parse a where expression from a string.
    pub fn parse(input: &str) -> Result<WhereExpr, ParseError> {
        let mut parser = |i: &mut &str| -> ModalResult<WhereExpr> {
            let expr = parse_expr_bp(i, 0)?;
            let _: &str = multispace0.parse_next(i)?;
            winnow::combinator::eof.parse_next(i)?;
            Ok(expr)
        };
        parser
            .parse(input)
            .map_err(|e| winnow_to_parse_error(input, &e))
    }
}

/// Convert a winnow ParseError into our ParseError.
///
/// Uses the full input and offset to produce error messages consistent
/// with what the old hand-rolled parser emitted.
fn winnow_to_parse_error(
    _original: &str,
    err: &winnow::error::ParseError<&str, ContextError>,
) -> ParseError {
    let full_input = *err.input();
    let offset = err.offset();
    let remaining = &full_input[offset..];

    if full_input.trim().is_empty() {
        // Empty input
        return ParseError::UnexpectedEnd("expected expression".to_string());
    }

    if remaining.trim().is_empty() && offset > 0 {
        // Ran out of input mid-parse — check if it looks like an unterminated string
        for quote_char in ['"', '\''] {
            let count = full_input.chars().filter(|&c| c == quote_char).count();
            if count % 2 != 0 {
                return ParseError::UnterminatedString(format!("expected closing {quote_char}"));
            }
        }

        // Check for missing closing paren
        let open_count = full_input.chars().filter(|&c| c == '(').count();
        let close_count = full_input.chars().filter(|&c| c == ')').count();
        if open_count > close_count {
            return ParseError::UnexpectedEnd("expected ')' but reached end of input".to_string());
        }

        return ParseError::UnexpectedEnd("unexpected end of input".to_string());
    }

    if remaining.starts_with(')') {
        return ParseError::UnexpectedToken(
            "unexpected token after expression: found ')'".to_string(),
        );
    }

    // Determine what was consumed to give a contextual error
    let consumed = &full_input[..offset];
    let consumed_trimmed = consumed.trim();

    // If we consumed only a field name, the error is "expected operator"
    if !consumed_trimmed.is_empty()
        && !consumed_trimmed.contains(['=', '!', '>', '<'])
        && !consumed_trimmed.to_uppercase().contains("CONTAINS")
    {
        let words: Vec<&str> = consumed_trimmed.split_whitespace().collect();
        if words.len() == 1
            && words[0]
                .chars()
                .all(|c| c.is_alphanumeric() || c == '_' || c == '.' || c == '-' || c == ':')
        {
            return ParseError::UnexpectedToken(format!(
                "expected operator but found {:?}",
                remaining.split_whitespace().next().unwrap_or(remaining)
            ));
        }
    }

    // If nothing useful consumed and remaining starts with an operator symbol,
    // the error is "expected field name"
    if (consumed_trimmed.is_empty()
        || consumed_trimmed == "("
        || consumed_trimmed.to_uppercase().ends_with("AND")
        || consumed_trimmed.to_uppercase().ends_with("OR")
        || consumed_trimmed.to_uppercase().ends_with("NOT"))
        && (remaining.starts_with("==")
            || remaining.starts_with("!=")
            || remaining.starts_with(">=")
            || remaining.starts_with("<=")
            || remaining.starts_with('>')
            || remaining.starts_with('<')
            || remaining.starts_with('='))
    {
        return ParseError::UnexpectedToken("expected field name but found operator".to_string());
    }

    ParseError::UnexpectedToken(format!("unexpected token at '{remaining}'"))
}

/// Evaluate a field comparison directly, avoiding intermediate Value allocations.
///
/// For pseudo-fields (level, target, message), compares against the struct fields
/// by reference. For stored fields, borrows from the FieldMap without cloning.
fn eval_field_comparison(entry: &LogEntry, field: &str, op: &FieldOp, target: &Value) -> bool {
    match field {
        "level" => {
            let level_str = match entry.level {
                Level::Trace => "TRACE",
                Level::Debug => "DEBUG",
                Level::Info => "INFO",
                Level::Warn => "WARN",
                Level::Error => "ERROR",
            };
            eval_str_op(level_str, op, target)
        }
        "target" => eval_str_op(&entry.target, op, target),
        "message" => eval_str_op(&entry.message, op, target),
        _ => {
            if let Some(v) = entry.fields.get(field) {
                return op.eval(v, target);
            }
            for span in &entry.spans {
                if let Some(v) = span.fields.get(field) {
                    return op.eval(v, target);
                }
            }
            false
        }
    }
}

/// Evaluate an operator comparing a borrowed string against a target Value.
fn eval_str_op(field_str: &str, op: &FieldOp, target: &Value) -> bool {
    match target {
        Value::String(target_str) => match op {
            FieldOp::Eq => field_str == target_str.as_str(),
            FieldOp::NotEq => field_str != target_str.as_str(),
            FieldOp::Gt => field_str > target_str.as_str(),
            FieldOp::Lt => field_str < target_str.as_str(),
            FieldOp::Gte => field_str >= target_str.as_str(),
            FieldOp::Lte => field_str <= target_str.as_str(),
            FieldOp::Contains => field_str.contains(target_str.as_str()),
        },
        _ => false,
    }
}

// --- winnow-based parser ---

#[derive(Debug, Clone, PartialEq)]
pub enum ParseError {
    UnexpectedEnd(String),
    UnexpectedToken(String),
    InvalidOperator(String),
    UnterminatedString(String),
}

impl std::fmt::Display for ParseError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            ParseError::UnexpectedEnd(msg) => write!(f, "unexpected end of input: {msg}"),
            ParseError::UnexpectedToken(msg) => write!(f, "{msg}"),
            ParseError::InvalidOperator(msg) => write!(f, "invalid operator: {msg}"),
            ParseError::UnterminatedString(msg) => write!(f, "unterminated string: {msg}"),
        }
    }
}

/// Returns true if `c` is valid as an identifier character.
fn is_ident_char(c: char) -> bool {
    c.is_alphanumeric() || c == '_' || c == '.' || c == '-' || c == ':'
}

/// Returns true if `c` is valid as the first character of an identifier.
fn is_ident_start(c: char) -> bool {
    c.is_alphanumeric() || c == '_' || c == '.' || c == '-'
}

/// Parse an identifier (field name or unquoted value).
/// Characters: alphanumeric, underscore, dot, hyphen, colon.
/// Must start with alphanumeric, underscore, dot, or hyphen.
fn ident<'i>(input: &mut &'i str) -> ModalResult<&'i str> {
    if input.is_empty() || !is_ident_start(input.as_bytes()[0] as char) {
        return Err(ErrMode::Backtrack(ContextError::new()));
    }
    take_while(1.., is_ident_char).parse_next(input)
}

/// Parse a comparison operator (symbolic).
fn operator(input: &mut &str) -> ModalResult<FieldOp> {
    alt((
        "==".map(|_| FieldOp::Eq),
        "!=".map(|_| FieldOp::NotEq),
        ">=".map(|_| FieldOp::Gte),
        "<=".map(|_| FieldOp::Lte),
        ">".map(|_| FieldOp::Gt),
        "<".map(|_| FieldOp::Lt),
        // Single `=` as equality (not preceded by `!`, `>`, `<` since those are handled above)
        "=".map(|_| FieldOp::Eq),
    ))
    .parse_next(input)
}

/// Parse a double-quoted string (content between quotes, no escapes).
fn double_quoted_string<'i>(input: &mut &'i str) -> ModalResult<&'i str> {
    delimited('"', take_while(0.., |c: char| c != '"'), '"').parse_next(input)
}

/// Parse a single-quoted string (content between quotes, no escapes).
fn single_quoted_string<'i>(input: &mut &'i str) -> ModalResult<&'i str> {
    delimited('\'', take_while(0.., |c: char| c != '\''), '\'').parse_next(input)
}

/// Parse a quoted string value (double or single quoted).
fn quoted_string<'i>(input: &mut &'i str) -> ModalResult<&'i str> {
    alt((double_quoted_string, single_quoted_string)).parse_next(input)
}

/// Check whether `word` is a reserved keyword (case-insensitive).
fn is_keyword(word: &str) -> bool {
    let upper = word.to_uppercase();
    matches!(upper.as_str(), "AND" | "OR" | "NOT" | "CONTAINS")
}

/// Check whether the next word in the input is a specific keyword,
/// followed by a word boundary (whitespace, '(', or end of input).
fn at_keyword_boundary(input: &str, kw_len: usize) -> bool {
    if input.len() < kw_len {
        return false;
    }
    let after = &input[kw_len..];
    after.is_empty() || after.starts_with(|c: char| c.is_whitespace()) || after.starts_with('(')
}

/// Parse a value: either a quoted string or an unquoted identifier.
/// Unquoted values are type-inferred via Value::from_str_infer.
fn value(input: &mut &str) -> ModalResult<Value> {
    alt((
        quoted_string.map(|s: &str| Value::String(s.to_string())),
        ident.map(|s: &str| Value::from_str_infer(s)),
    ))
    .parse_next(input)
}

/// Parse a comparison atom: `field op value`.
/// The field must be an identifier that is not a keyword.
fn comparison(input: &mut &str) -> ModalResult<WhereExpr> {
    // Peek at the next identifier to make sure it's not a keyword
    let checkpoint = input.checkpoint();
    let field_str = match ident.parse_next(input) {
        Ok(f) => f,
        Err(e) => {
            input.reset(&checkpoint);
            return Err(e);
        }
    };

    if is_keyword(field_str) {
        input.reset(&checkpoint);
        return Err(ErrMode::Backtrack(ContextError::new()));
    }

    let field = field_str.to_string();

    multispace0.void().parse_next(input)?;

    // Operator: symbolic operator or "contains" keyword
    let op = alt((
        operator,
        Caseless("contains").map(|_: &str| FieldOp::Contains),
    ))
    .parse_next(input)?;

    multispace0.void().parse_next(input)?;

    // Value
    let val = value.parse_next(input)?;

    Ok(WhereExpr::Comparison {
        field,
        op,
        value: val,
    })
}

/// Parse a prefix expression: NOT, parenthesized group, or a comparison atom.
fn parse_prefix(input: &mut &str) -> ModalResult<WhereExpr> {
    multispace0.void().parse_next(input)?;

    // NOT prefix (case-insensitive), must be at a keyword boundary
    if let Some(peeked) = opt(peek(Caseless("not"))).parse_next(input)? {
        let _ = peeked;
        if at_keyword_boundary(input, 3) {
            // Consume the "not" keyword
            let _: &str = take_while(3..=3, |_: char| true).parse_next(input)?;
            multispace0.void().parse_next(input)?;
            let rhs = parse_expr_bp(input, 5)?; // NOT binding power = 5
            return Ok(WhereExpr::Not(Box::new(rhs)));
        }
    }

    // Parenthesized group
    if opt('(').parse_next(input)?.is_some() {
        multispace0.void().parse_next(input)?;
        let expr = parse_expr_bp(input, 0)?;
        multispace0.void().parse_next(input)?;
        ')'.parse_next(input)?;
        return Ok(expr);
    }

    // Comparison atom
    comparison(input)
}

/// Pratt-style expression parser with minimum binding power.
///
/// Precedence: NOT (bp 5) > AND (bp 3,4) > OR (bp 1,2).
fn parse_expr_bp(input: &mut &str, min_bp: u8) -> ModalResult<WhereExpr> {
    let mut lhs = parse_prefix(input)?;

    loop {
        multispace0.void().parse_next(input)?;

        // Try to match the next infix operator (AND or OR, case-insensitive)
        let checkpoint = input.checkpoint();

        // Try AND (bp: left=3, right=4)
        if peek(opt(Caseless("and"))).parse_next(input)?.is_some() && at_keyword_boundary(input, 3)
        {
            let (l_bp, r_bp) = (3, 4);
            if l_bp < min_bp {
                input.reset(&checkpoint);
                break;
            }
            let _: &str = take_while(3..=3, |_: char| true).parse_next(input)?;
            multispace0.void().parse_next(input)?;
            let rhs = parse_expr_bp(input, r_bp)?;
            lhs = WhereExpr::And(Box::new(lhs), Box::new(rhs));
            continue;
        }

        // Try OR (bp: left=1, right=2)
        if peek(opt(Caseless("or"))).parse_next(input)?.is_some() && at_keyword_boundary(input, 2) {
            let (l_bp, r_bp) = (1, 2);
            if l_bp < min_bp {
                input.reset(&checkpoint);
                break;
            }
            let _: &str = take_while(2..=2, |_: char| true).parse_next(input)?;
            multispace0.void().parse_next(input)?;
            let rhs = parse_expr_bp(input, r_bp)?;
            lhs = WhereExpr::Or(Box::new(lhs), Box::new(rhs));
            continue;
        }

        // No infix operator found
        break;
    }

    Ok(lhs)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::entry::FieldMap;
    use crate::model::entry::{Level, SpanContext};
    use rstest::rstest;

    fn make_entry(level: Level, target: &str, message: &str) -> LogEntry {
        LogEntry {
            timestamp: None,
            level,
            target: target.to_string(),
            message: message.to_string(),
            fields: FieldMap::new(),
            spans: Vec::new(),
            source_location: None,
            raw: String::new(),
        }
    }

    fn make_entry_with_fields(
        level: Level,
        target: &str,
        message: &str,
        fields: &[(&str, Value)],
    ) -> LogEntry {
        let mut entry = make_entry(level, target, message);
        entry.fields = fields
            .iter()
            .map(|(k, v)| (k.to_string(), v.clone()))
            .collect();
        entry
    }

    fn make_entry_with_spans(
        level: Level,
        target: &str,
        message: &str,
        spans: &[(&str, &[(&str, Value)])],
    ) -> LogEntry {
        let mut entry = make_entry(level, target, message);
        entry.spans = spans
            .iter()
            .map(|(name, fields)| SpanContext {
                name: name.to_string(),
                fields: fields
                    .iter()
                    .map(|(k, v)| (k.to_string(), v.clone()))
                    .collect(),
            })
            .collect();
        entry
    }

    // --- Parser tests: valid expressions ---

    #[rstest]
    #[case("level == ERROR", WhereExpr::Comparison {
        field: "level".to_string(),
        op: FieldOp::Eq,
        value: Value::String("ERROR".to_string()),
    })]
    #[case("count > 5", WhereExpr::Comparison {
        field: "count".to_string(),
        op: FieldOp::Gt,
        value: Value::Integer(5),
    })]
    #[case("name contains foo", WhereExpr::Comparison {
        field: "name".to_string(),
        op: FieldOp::Contains,
        value: Value::String("foo".to_string()),
    })]
    fn test_parse_simple_comparison(#[case] input: &str, #[case] expected: WhereExpr) {
        let result = WhereExpr::parse(input).unwrap();
        assert_eq!(result, expected);
    }

    #[test]
    fn test_parse_and() {
        let result = WhereExpr::parse("level == ERROR AND target == myapp").unwrap();
        assert_eq!(
            result,
            WhereExpr::And(
                Box::new(WhereExpr::Comparison {
                    field: "level".to_string(),
                    op: FieldOp::Eq,
                    value: Value::String("ERROR".to_string()),
                }),
                Box::new(WhereExpr::Comparison {
                    field: "target".to_string(),
                    op: FieldOp::Eq,
                    value: Value::String("myapp".to_string()),
                }),
            )
        );
    }

    #[test]
    fn test_parse_or() {
        let result = WhereExpr::parse("level == ERROR OR level == WARN").unwrap();
        assert_eq!(
            result,
            WhereExpr::Or(
                Box::new(WhereExpr::Comparison {
                    field: "level".to_string(),
                    op: FieldOp::Eq,
                    value: Value::String("ERROR".to_string()),
                }),
                Box::new(WhereExpr::Comparison {
                    field: "level".to_string(),
                    op: FieldOp::Eq,
                    value: Value::String("WARN".to_string()),
                }),
            )
        );
    }

    #[test]
    fn test_parse_not() {
        let result = WhereExpr::parse("NOT level == DEBUG").unwrap();
        assert_eq!(
            result,
            WhereExpr::Not(Box::new(WhereExpr::Comparison {
                field: "level".to_string(),
                op: FieldOp::Eq,
                value: Value::String("DEBUG".to_string()),
            }))
        );
    }

    #[test]
    fn test_parse_precedence_and_over_or() {
        // "a == 1 OR b == 2 AND c == 3" should parse as "a == 1 OR (b == 2 AND c == 3)"
        let result = WhereExpr::parse("a == 1 OR b == 2 AND c == 3").unwrap();
        assert_eq!(
            result,
            WhereExpr::Or(
                Box::new(WhereExpr::Comparison {
                    field: "a".to_string(),
                    op: FieldOp::Eq,
                    value: Value::Integer(1),
                }),
                Box::new(WhereExpr::And(
                    Box::new(WhereExpr::Comparison {
                        field: "b".to_string(),
                        op: FieldOp::Eq,
                        value: Value::Integer(2),
                    }),
                    Box::new(WhereExpr::Comparison {
                        field: "c".to_string(),
                        op: FieldOp::Eq,
                        value: Value::Integer(3),
                    }),
                )),
            )
        );
    }

    #[test]
    fn test_parse_parens_override_precedence() {
        // "(a == 1 OR b == 2) AND c == 3"
        let result = WhereExpr::parse("(a == 1 OR b == 2) AND c == 3").unwrap();
        assert_eq!(
            result,
            WhereExpr::And(
                Box::new(WhereExpr::Or(
                    Box::new(WhereExpr::Comparison {
                        field: "a".to_string(),
                        op: FieldOp::Eq,
                        value: Value::Integer(1),
                    }),
                    Box::new(WhereExpr::Comparison {
                        field: "b".to_string(),
                        op: FieldOp::Eq,
                        value: Value::Integer(2),
                    }),
                )),
                Box::new(WhereExpr::Comparison {
                    field: "c".to_string(),
                    op: FieldOp::Eq,
                    value: Value::Integer(3),
                }),
            )
        );
    }

    #[test]
    fn test_parse_nested_not() {
        let result = WhereExpr::parse("NOT NOT level == ERROR").unwrap();
        assert_eq!(
            result,
            WhereExpr::Not(Box::new(WhereExpr::Not(Box::new(WhereExpr::Comparison {
                field: "level".to_string(),
                op: FieldOp::Eq,
                value: Value::String("ERROR".to_string()),
            }))))
        );
    }

    #[test]
    fn test_parse_not_binds_tighter_than_and() {
        // "NOT a == 1 AND b == 2" should parse as "(NOT a == 1) AND b == 2"
        let result = WhereExpr::parse("NOT a == 1 AND b == 2").unwrap();
        assert_eq!(
            result,
            WhereExpr::And(
                Box::new(WhereExpr::Not(Box::new(WhereExpr::Comparison {
                    field: "a".to_string(),
                    op: FieldOp::Eq,
                    value: Value::Integer(1),
                }))),
                Box::new(WhereExpr::Comparison {
                    field: "b".to_string(),
                    op: FieldOp::Eq,
                    value: Value::Integer(2),
                }),
            )
        );
    }

    #[test]
    fn test_parse_quoted_string_value() {
        let result = WhereExpr::parse("message contains \"hello world\"").unwrap();
        assert_eq!(
            result,
            WhereExpr::Comparison {
                field: "message".to_string(),
                op: FieldOp::Contains,
                value: Value::String("hello world".to_string()),
            }
        );
    }

    #[test]
    fn test_parse_case_insensitive_keywords() {
        let result = WhereExpr::parse("level == ERROR or level == WARN").unwrap();
        assert!(matches!(result, WhereExpr::Or(_, _)));

        let result = WhereExpr::parse("level == ERROR and level == WARN").unwrap();
        assert!(matches!(result, WhereExpr::And(_, _)));

        let result = WhereExpr::parse("not level == DEBUG").unwrap();
        assert!(matches!(result, WhereExpr::Not(_)));
    }

    // --- Parser tests: invalid expressions ---

    #[rstest]
    #[case("", "unexpected end")]
    #[case("level ==", "unexpected end")]
    #[case("== ERROR", "expected field name")]
    #[case("level ERROR", "expected operator")]
    #[case("(level == ERROR", "expected ')'")]
    #[case("level == ERROR)", "unexpected token")]
    fn test_parse_invalid(#[case] input: &str, #[case] expected_msg: &str) {
        let err = WhereExpr::parse(input).unwrap_err();
        let err_str = err.to_string().to_lowercase();
        assert!(
            err_str.contains(&expected_msg.to_lowercase()),
            "error '{err_str}' should contain '{expected_msg}'"
        );
    }

    // --- Evaluation tests ---

    #[test]
    fn test_eval_pseudo_field_level() {
        let entry = make_entry(Level::Error, "myapp", "boom");
        let expr = WhereExpr::parse("level == ERROR").unwrap();
        assert!(expr.matches(&entry));

        let expr = WhereExpr::parse("level == INFO").unwrap();
        assert!(!expr.matches(&entry));
    }

    #[test]
    fn test_eval_pseudo_field_target() {
        let entry = make_entry(Level::Info, "myapp::handler", "request");
        let expr = WhereExpr::parse("target contains myapp").unwrap();
        assert!(expr.matches(&entry));

        let expr = WhereExpr::parse("target == other").unwrap();
        assert!(!expr.matches(&entry));
    }

    #[test]
    fn test_eval_pseudo_field_message() {
        let entry = make_entry(Level::Info, "app", "connection established");
        let expr = WhereExpr::parse("message contains connection").unwrap();
        assert!(expr.matches(&entry));
    }

    #[test]
    fn test_eval_entry_fields() {
        let entry =
            make_entry_with_fields(Level::Info, "app", "msg", &[("count", Value::Integer(42))]);
        let expr = WhereExpr::parse("count == 42").unwrap();
        assert!(expr.matches(&entry));

        let expr = WhereExpr::parse("count > 40").unwrap();
        assert!(expr.matches(&entry));

        let expr = WhereExpr::parse("count < 40").unwrap();
        assert!(!expr.matches(&entry));
    }

    #[test]
    fn test_eval_span_fields() {
        let entry = make_entry_with_spans(
            Level::Info,
            "app",
            "msg",
            &[("my_span", &[("yak", Value::Integer(3))])],
        );
        let expr = WhereExpr::parse("yak == 3").unwrap();
        assert!(expr.matches(&entry));
    }

    #[test]
    fn test_eval_and() {
        let entry = make_entry(Level::Error, "myapp", "kaboom");
        let expr = WhereExpr::parse("level == ERROR AND target == myapp").unwrap();
        assert!(expr.matches(&entry));

        let expr = WhereExpr::parse("level == ERROR AND target == other").unwrap();
        assert!(!expr.matches(&entry));
    }

    #[test]
    fn test_eval_or() {
        let entry = make_entry(Level::Warn, "app", "warning");
        let expr = WhereExpr::parse("level == ERROR OR level == WARN").unwrap();
        assert!(expr.matches(&entry));

        let entry2 = make_entry(Level::Info, "app", "info");
        assert!(!expr.matches(&entry2));
    }

    #[test]
    fn test_eval_not() {
        let entry = make_entry(Level::Info, "app", "msg");
        let expr = WhereExpr::parse("NOT level == ERROR").unwrap();
        assert!(expr.matches(&entry));

        let error_entry = make_entry(Level::Error, "app", "msg");
        assert!(!expr.matches(&error_entry));
    }

    #[test]
    fn test_eval_complex_nested() {
        // (level == ERROR OR level == WARN) AND target contains myapp
        let expr = WhereExpr::parse("(level == ERROR OR level == WARN) AND target contains myapp")
            .unwrap();

        let entry1 = make_entry(Level::Error, "myapp::handler", "boom");
        assert!(expr.matches(&entry1));

        let entry2 = make_entry(Level::Warn, "myapp::db", "slow query");
        assert!(expr.matches(&entry2));

        let entry3 = make_entry(Level::Info, "myapp::handler", "ok");
        assert!(!expr.matches(&entry3));

        let entry4 = make_entry(Level::Error, "other::handler", "boom");
        assert!(!expr.matches(&entry4));
    }

    #[test]
    fn test_eval_missing_field_is_false() {
        let entry = make_entry(Level::Info, "app", "msg");
        let expr = WhereExpr::parse("nonexistent == 42").unwrap();
        assert!(!expr.matches(&entry));
    }

    #[test]
    fn test_description() {
        let expr = WhereExpr::parse("level == ERROR OR level == WARN").unwrap();
        let desc = expr.description();
        assert_eq!(desc, "(level == ERROR OR level == WARN)");
    }

    #[test]
    fn test_description_complex() {
        let expr = WhereExpr::parse("NOT level == DEBUG AND target contains myapp").unwrap();
        let desc = expr.description();
        assert_eq!(desc, "(NOT level == DEBUG AND target contains myapp)");
    }
}
