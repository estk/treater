use crate::filter::field::FieldOp;
use crate::model::entry::{LogEntry, Value};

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
            WhereExpr::Comparison { field, op, value } => resolve_field(entry, field)
                .map(|candidate| op.eval(&candidate, value))
                .unwrap_or(false),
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
        let tokens = tokenize(input)?;
        let mut parser = Parser::new(&tokens);
        let expr = parser.parse_expr(0)?;
        if parser.pos < parser.tokens.len() {
            return Err(ParseError::UnexpectedToken(format!(
                "unexpected token after expression: {:?}",
                parser.tokens[parser.pos]
            )));
        }
        Ok(expr)
    }
}

/// Resolve a field name to its Value from a LogEntry.
///
/// Pseudo-fields: "level", "target", "message" map to struct fields.
/// Otherwise: entry.fields, then span.fields (root to leaf).
fn resolve_field(entry: &LogEntry, field: &str) -> Option<Value> {
    match field {
        "level" => Some(Value::String(entry.level.to_string())),
        "target" => Some(Value::String(entry.target.clone())),
        "message" => Some(Value::String(entry.message.clone())),
        _ => {
            if let Some(v) = entry.fields.get(field) {
                return Some(v.clone());
            }
            for span in &entry.spans {
                if let Some(v) = span.fields.get(field) {
                    return Some(v.clone());
                }
            }
            None
        }
    }
}

// --- Tokenizer ---

#[derive(Debug, Clone, PartialEq)]
pub enum Token {
    Ident(String),
    Op(FieldOp),
    LParen,
    RParen,
    And,
    Or,
    Not,
    /// A quoted string value (the quotes are stripped).
    QuotedString(String),
}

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

fn tokenize(input: &str) -> Result<Vec<Token>, ParseError> {
    let mut tokens = Vec::new();
    let chars: Vec<char> = input.chars().collect();
    let mut i = 0;

    while i < chars.len() {
        // Skip whitespace
        if chars[i].is_whitespace() {
            i += 1;
            continue;
        }

        // Parentheses
        if chars[i] == '(' {
            tokens.push(Token::LParen);
            i += 1;
            continue;
        }
        if chars[i] == ')' {
            tokens.push(Token::RParen);
            i += 1;
            continue;
        }

        // Two-character operators
        if i + 1 < chars.len() {
            let two = format!("{}{}", chars[i], chars[i + 1]);
            match two.as_str() {
                "==" => {
                    tokens.push(Token::Op(FieldOp::Eq));
                    i += 2;
                    continue;
                }
                "!=" => {
                    tokens.push(Token::Op(FieldOp::NotEq));
                    i += 2;
                    continue;
                }
                ">=" => {
                    tokens.push(Token::Op(FieldOp::Gte));
                    i += 2;
                    continue;
                }
                "<=" => {
                    tokens.push(Token::Op(FieldOp::Lte));
                    i += 2;
                    continue;
                }
                _ => {}
            }
        }

        // Single-character operators
        if chars[i] == '>' {
            tokens.push(Token::Op(FieldOp::Gt));
            i += 1;
            continue;
        }
        if chars[i] == '<' {
            tokens.push(Token::Op(FieldOp::Lt));
            i += 1;
            continue;
        }

        // Quoted strings
        if chars[i] == '"' || chars[i] == '\'' {
            let quote = chars[i];
            i += 1;
            let start = i;
            while i < chars.len() && chars[i] != quote {
                i += 1;
            }
            if i >= chars.len() {
                return Err(ParseError::UnterminatedString(format!(
                    "expected closing {quote}"
                )));
            }
            let s: String = chars[start..i].iter().collect();
            tokens.push(Token::QuotedString(s));
            i += 1; // skip closing quote
            continue;
        }

        // Identifiers and keywords (including values that look like idents)
        if chars[i].is_alphanumeric() || chars[i] == '_' || chars[i] == '.' || chars[i] == '-' {
            let start = i;
            while i < chars.len()
                && (chars[i].is_alphanumeric()
                    || chars[i] == '_'
                    || chars[i] == '.'
                    || chars[i] == '-'
                    || chars[i] == ':')
            {
                i += 1;
            }
            let word: String = chars[start..i].iter().collect();
            let upper = word.to_uppercase();
            match upper.as_str() {
                "AND" => tokens.push(Token::And),
                "OR" => tokens.push(Token::Or),
                "NOT" => tokens.push(Token::Not),
                "CONTAINS" => tokens.push(Token::Op(FieldOp::Contains)),
                _ => tokens.push(Token::Ident(word)),
            }
            continue;
        }

        return Err(ParseError::InvalidOperator(format!(
            "unexpected character: '{}'",
            chars[i]
        )));
    }

    Ok(tokens)
}

// --- Pratt Parser ---

/// Binding power for boolean operators.
/// Higher binding power = tighter binding.
fn prefix_bp(token: &Token) -> Option<u8> {
    match token {
        Token::Not => Some(5), // NOT binds tightest
        _ => None,
    }
}

fn infix_bp(token: &Token) -> Option<(u8, u8)> {
    match token {
        Token::Or => Some((1, 2)),  // OR: lowest precedence
        Token::And => Some((3, 4)), // AND: higher than OR
        _ => None,
    }
}

struct Parser<'a> {
    tokens: &'a [Token],
    pos: usize,
}

impl<'a> Parser<'a> {
    fn new(tokens: &'a [Token]) -> Self {
        Self { tokens, pos: 0 }
    }

    fn peek(&self) -> Option<&Token> {
        self.tokens.get(self.pos)
    }

    fn advance(&mut self) -> Option<&Token> {
        let token = self.tokens.get(self.pos);
        if token.is_some() {
            self.pos += 1;
        }
        token
    }

    /// Parse an expression with the given minimum binding power.
    fn parse_expr(&mut self, min_bp: u8) -> Result<WhereExpr, ParseError> {
        // Parse prefix (NOT or atom)
        let mut lhs = self.parse_prefix()?;

        // Parse infix operators (AND, OR)
        while let Some(token) = self.peek() {
            let Some((l_bp, r_bp)) = infix_bp(token) else {
                break;
            };

            if l_bp < min_bp {
                break;
            }

            let op_token = self.advance().unwrap().clone();
            let rhs = self.parse_expr(r_bp)?;

            lhs = match op_token {
                Token::And => WhereExpr::And(Box::new(lhs), Box::new(rhs)),
                Token::Or => WhereExpr::Or(Box::new(lhs), Box::new(rhs)),
                _ => unreachable!(),
            };
        }

        Ok(lhs)
    }

    /// Parse a prefix expression: NOT, parenthesized group, or a comparison atom.
    fn parse_prefix(&mut self) -> Result<WhereExpr, ParseError> {
        let token = self
            .peek()
            .ok_or_else(|| ParseError::UnexpectedEnd("expected expression".to_string()))?
            .clone();

        // NOT prefix
        if let Some(r_bp) = prefix_bp(&token) {
            self.advance(); // consume NOT
            let rhs = self.parse_expr(r_bp)?;
            return Ok(WhereExpr::Not(Box::new(rhs)));
        }

        // Parenthesized group
        if token == Token::LParen {
            self.advance(); // consume '('
            let expr = self.parse_expr(0)?;
            match self.advance() {
                Some(Token::RParen) => return Ok(expr),
                Some(other) => {
                    return Err(ParseError::UnexpectedToken(format!(
                        "expected ')' but found {other:?}"
                    )));
                }
                None => {
                    return Err(ParseError::UnexpectedEnd(
                        "expected ')' but reached end of input".to_string(),
                    ));
                }
            }
        }

        // Comparison atom: field op value
        self.parse_comparison()
    }

    /// Parse a comparison: `field op value`
    fn parse_comparison(&mut self) -> Result<WhereExpr, ParseError> {
        // Field name
        let field = match self.advance() {
            Some(Token::Ident(name)) => name.clone(),
            Some(other) => {
                return Err(ParseError::UnexpectedToken(format!(
                    "expected field name but found {other:?}"
                )));
            }
            None => {
                return Err(ParseError::UnexpectedEnd("expected field name".to_string()));
            }
        };

        // Operator
        let op = match self.advance() {
            Some(Token::Op(op)) => op.clone(),
            Some(other) => {
                return Err(ParseError::UnexpectedToken(format!(
                    "expected operator but found {other:?}"
                )));
            }
            None => {
                return Err(ParseError::UnexpectedEnd(
                    "expected operator after field name".to_string(),
                ));
            }
        };

        // Value
        let value = match self.advance() {
            Some(Token::Ident(s)) => Value::from_str_infer(s),
            Some(Token::QuotedString(s)) => Value::String(s.clone()),
            Some(other) => {
                return Err(ParseError::UnexpectedToken(format!(
                    "expected value but found {other:?}"
                )));
            }
            None => {
                return Err(ParseError::UnexpectedEnd(
                    "expected value after operator".to_string(),
                ));
            }
        };

        Ok(WhereExpr::Comparison { field, op, value })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::entry::{Level, SpanContext};
    use rstest::rstest;
    use std::collections::BTreeMap;

    fn make_entry(level: Level, target: &str, message: &str) -> LogEntry {
        LogEntry {
            timestamp: None,
            level,
            target: target.to_string(),
            message: message.to_string(),
            fields: BTreeMap::new(),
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
