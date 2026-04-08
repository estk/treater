use winnow::ascii::{Caseless, multispace0};
use winnow::combinator::{alt, delimited, opt, peek, repeat};
use winnow::error::{ContextError, ErrMode};
use winnow::prelude::*;
use winnow::stream::Stream;
use winnow::token::take_while;

use crate::filter::field::FieldOp;
use crate::filter::where_expr::WhereExpr;
use crate::model::entry::{Level, Value};
use crate::query::ast::{FilterSection, FilterTerm, LevelSet, Query, Stage};

/// Parse error with position information for display in the TUI status bar.
#[derive(Debug, Clone, PartialEq)]
pub struct DslError {
    pub message: String,
    pub offset: usize,
}

impl std::fmt::Display for DslError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        if self.offset > 0 {
            write!(f, "{} (at position {})", self.message, self.offset)
        } else {
            write!(f, "{}", self.message)
        }
    }
}

impl Query {
    /// Parse a full DSL query string into a `Query` AST.
    ///
    /// Grammar: `<filter_section> ('|' <stage>)*`
    pub fn parse(input: &str) -> Result<Query, DslError> {
        let input = input.trim();
        if input.is_empty() {
            return Ok(Query::default());
        }

        let mut parser = |i: &mut &str| -> ModalResult<Query> {
            let filter = filter_section.parse_next(i)?;
            let stages = repeat(0.., preceded_stage).parse_next(i)?;
            multispace0.void().parse_next(i)?;
            winnow::combinator::eof.parse_next(i)?;
            Ok(Query { filter, stages })
        };

        let mut query = parser
            .parse(input)
            .map_err(|e| winnow_to_dsl_error(input, &e))?;

        // Fix up stage offsets by finding each stage keyword in the original input.
        // Stages appear after `|` delimiters, so search forward for each.
        let mut search_from = 0;
        for stage in &mut query.stages {
            let kw = stage.keyword();
            if let Some(pipe_pos) = input[search_from..].find('|') {
                let abs_pipe = search_from + pipe_pos;
                if let Some(kw_rel) = input[abs_pipe..].find(kw) {
                    let kw_offset = abs_pipe + kw_rel;
                    *stage = match std::mem::replace(stage, Stage::Where(String::new(), 0)) {
                        Stage::Where(a, _) => Stage::Where(a, kw_offset),
                        Stage::Stats(a, _) => Stage::Stats(a, kw_offset),
                        Stage::Sort(a, _) => Stage::Sort(a, kw_offset),
                        Stage::Dedup(a, _) => Stage::Dedup(a, kw_offset),
                        Stage::Top(a, _) => Stage::Top(a, kw_offset),
                        Stage::Rare(a, _) => Stage::Rare(a, kw_offset),
                        Stage::Timechart(a, _) => Stage::Timechart(a, kw_offset),
                        Stage::Rex(a, _) => Stage::Rex(a, kw_offset),
                    };
                    search_from = kw_offset + kw.len();
                }
            }
        }

        Ok(query)
    }
}

fn winnow_to_dsl_error(
    full_input: &str,
    err: &winnow::error::ParseError<&str, ContextError>,
) -> DslError {
    let offset = err.offset();
    let remaining = &full_input[offset..];

    if remaining.trim().is_empty() && offset > 0 {
        // Check for unterminated string
        for quote_char in ['"', '\''] {
            let count = full_input.chars().filter(|&c| c == quote_char).count();
            if count % 2 != 0 {
                return DslError {
                    message: format!("unterminated string (expected closing {quote_char})"),
                    offset,
                };
            }
        }
        // Check for unterminated regex
        let slash_count = full_input.chars().filter(|&c| c == '/').count();
        if slash_count % 2 != 0 {
            return DslError {
                message: "unterminated regex (expected closing /)".to_string(),
                offset,
            };
        }
        return DslError {
            message: "unexpected end of input".to_string(),
            offset,
        };
    }

    let trimmed_remaining = remaining.trim();
    if trimmed_remaining.starts_with('|') {
        return DslError {
            message: "unexpected '|' — empty pipeline stage".to_string(),
            offset,
        };
    }

    DslError {
        message: format!(
            "parse error at '{}'",
            &trimmed_remaining[..trimmed_remaining.len().min(30)]
        ),
        offset,
    }
}

// --- Filter section parsing ---

/// Parse the filter section (everything before the first `|`).
fn filter_section(input: &mut &str) -> ModalResult<FilterSection> {
    let terms: Vec<FilterTerm> = repeat(0.., filter_term).parse_next(input)?;
    Ok(FilterSection { terms })
}

/// Parse a single filter term, consuming leading whitespace.
fn filter_term(input: &mut &str) -> ModalResult<FilterTerm> {
    multispace0.void().parse_next(input)?;

    // Don't consume past a pipe delimiter
    if input.starts_with('|') || input.is_empty() {
        return Err(ErrMode::Backtrack(ContextError::new()));
    }

    alt((
        text_search,
        regex_search,
        level_filter,
        target_glob,
        expr_term,
    ))
    .parse_next(input)
}

/// Parse a quoted text search: `"text"`.
fn text_search(input: &mut &str) -> ModalResult<FilterTerm> {
    let s = delimited('"', take_while(0.., |c: char| c != '"'), '"').parse_next(input)?;
    Ok(FilterTerm::TextSearch(s.to_string()))
}

/// Parse a regex search: `/pattern/`.
fn regex_search(input: &mut &str) -> ModalResult<FilterTerm> {
    let s = delimited('/', take_while(1.., |c: char| c != '/'), '/').parse_next(input)?;
    Ok(FilterTerm::RegexSearch(s.to_string()))
}

/// Parse a level filter: `level=ERROR` or `level IN (WARN, ERROR)`.
fn level_filter(input: &mut &str) -> ModalResult<FilterTerm> {
    let checkpoint = input.checkpoint();

    // Must start with "level" (case-insensitive) followed by = or whitespace+IN
    let _: &str = Caseless("level")
        .parse_next(input)
        .inspect_err(|_| input.reset(&checkpoint))?;

    multispace0.void().parse_next(input)?;

    // Try `level=LEVEL` or `level IN (...)`
    if opt('=').parse_next(input)?.is_some() {
        // level=ERROR (or level==ERROR)
        opt('=').void().parse_next(input)?; // consume optional second =
        multispace0.void().parse_next(input)?;
        let level = parse_level_name(input).map_err(|_: ErrMode<ContextError>| {
            input.reset(&checkpoint);
            ErrMode::Backtrack(ContextError::new())
        })?;
        Ok(FilterTerm::Level(LevelSet::from_levels(&[level])))
    } else if peek(opt(Caseless("in"))).parse_next(input)?.is_some()
        && at_keyword_boundary(input, 2)
    {
        // level IN (WARN, ERROR)
        let _: &str = take_while(2..=2, |_: char| true).parse_next(input)?;
        multispace0.void().parse_next(input)?;

        '('.parse_next(input)
            .inspect_err(|_| input.reset(&checkpoint))?;

        let levels = level_list(input).inspect_err(|_| input.reset(&checkpoint))?;

        multispace0.void().parse_next(input)?;
        ')'.parse_next(input)
            .inspect_err(|_| input.reset(&checkpoint))?;

        Ok(FilterTerm::Level(LevelSet::from_levels(&levels)))
    } else {
        // Not a level filter — backtrack so it can be parsed as an expression
        // (e.g., `level == ERROR` in a WhereExpr)
        input.reset(&checkpoint);
        Err(ErrMode::Backtrack(ContextError::new()))
    }
}

/// Parse a comma-separated list of level names.
fn level_list(input: &mut &str) -> ModalResult<Vec<Level>> {
    let mut levels = Vec::new();
    multispace0.void().parse_next(input)?;
    levels.push(parse_level_name(input)?);
    loop {
        multispace0.void().parse_next(input)?;
        if opt(',').parse_next(input)?.is_none() {
            break;
        }
        multispace0.void().parse_next(input)?;
        levels.push(parse_level_name(input)?);
    }
    Ok(levels)
}

/// Parse a level name (case-insensitive).
fn parse_level_name(input: &mut &str) -> ModalResult<Level> {
    alt((
        Caseless("trace").map(|_: &str| Level::Trace),
        Caseless("debug").map(|_: &str| Level::Debug),
        Caseless("info").map(|_: &str| Level::Info),
        Caseless("warn").map(|_: &str| Level::Warn),
        Caseless("error").map(|_: &str| Level::Error),
    ))
    .parse_next(input)
}

/// Parse a target glob: `target~"pattern"` or `target!~"pattern"`.
fn target_glob(input: &mut &str) -> ModalResult<FilterTerm> {
    let cp = input.checkpoint();

    let _: &str = Caseless("target")
        .parse_next(input)
        .inspect_err(|_| input.reset(&cp))?;

    // Check for !~ (exclude) or ~ (include)
    let exclude = opt('!').parse_next(input)?.is_some();

    if opt('~').parse_next(input)?.is_none() {
        // Not a target glob — backtrack
        input.reset(&cp);
        return Err(ErrMode::Backtrack(ContextError::new()));
    }

    multispace0.void().parse_next(input)?;

    // Parse the pattern (quoted string)
    let pattern = delimited('"', take_while(0.., |c: char| c != '"'), '"')
        .parse_next(input)
        .inspect_err(|_| input.reset(&cp))?;

    if exclude {
        Ok(FilterTerm::TargetExclude(pattern.to_string()))
    } else {
        Ok(FilterTerm::TargetGlob(pattern.to_string()))
    }
}

/// Parse a boolean expression as a filter term.
/// This delegates to the WhereExpr Pratt parser, but stops at `|` boundaries.
fn expr_term(input: &mut &str) -> ModalResult<FilterTerm> {
    // Try to parse a WhereExpr using the winnow-based Pratt parser
    let expr = parse_where_expr_bp(input, 0)?;
    Ok(FilterTerm::Expr(expr))
}

// --- WhereExpr Pratt parser (reused from where_expr.rs but operating on &str input) ---

fn is_ident_char(c: char) -> bool {
    c.is_alphanumeric() || c == '_' || c == '.' || c == '-' || c == ':'
}

fn is_ident_start(c: char) -> bool {
    c.is_alphanumeric() || c == '_' || c == '.' || c == '-'
}

fn we_ident<'i>(input: &mut &'i str) -> ModalResult<&'i str> {
    if input.is_empty() || !is_ident_start(input.as_bytes()[0] as char) {
        return Err(ErrMode::Backtrack(ContextError::new()));
    }
    take_while(1.., is_ident_char).parse_next(input)
}

fn we_operator(input: &mut &str) -> ModalResult<FieldOp> {
    alt((
        "==".map(|_| FieldOp::Eq),
        "!=".map(|_| FieldOp::NotEq),
        ">=".map(|_| FieldOp::Gte),
        "<=".map(|_| FieldOp::Lte),
        ">".map(|_| FieldOp::Gt),
        "<".map(|_| FieldOp::Lt),
        "=".map(|_| FieldOp::Eq),
    ))
    .parse_next(input)
}

fn we_quoted_string<'i>(input: &mut &'i str) -> ModalResult<&'i str> {
    alt((
        delimited('"', take_while(0.., |c: char| c != '"'), '"'),
        delimited('\'', take_while(0.., |c: char| c != '\''), '\''),
    ))
    .parse_next(input)
}

fn we_value(input: &mut &str) -> ModalResult<Value> {
    alt((
        we_quoted_string.map(|s: &str| Value::String(s.to_string())),
        we_ident.map(|s: &str| Value::from_str_infer(s)),
    ))
    .parse_next(input)
}

fn is_keyword(word: &str) -> bool {
    let upper = word.to_uppercase();
    matches!(upper.as_str(), "AND" | "OR" | "NOT" | "CONTAINS")
}

fn at_keyword_boundary(input: &str, kw_len: usize) -> bool {
    if input.len() < kw_len {
        return false;
    }
    let after = &input[kw_len..];
    after.is_empty()
        || after.starts_with(|c: char| c.is_whitespace())
        || after.starts_with('(')
        || after.starts_with(')')
}

fn we_comparison(input: &mut &str) -> ModalResult<WhereExpr> {
    let checkpoint = input.checkpoint();
    let field_str = match we_ident.parse_next(input) {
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

    let op = alt((
        we_operator,
        Caseless("contains").map(|_: &str| FieldOp::Contains),
    ))
    .parse_next(input)?;

    multispace0.void().parse_next(input)?;

    let val = we_value.parse_next(input)?;

    Ok(WhereExpr::Comparison {
        field,
        op,
        value: val,
    })
}

fn parse_where_prefix(input: &mut &str) -> ModalResult<WhereExpr> {
    multispace0.void().parse_next(input)?;

    // NOT prefix
    if opt(peek(Caseless("not"))).parse_next(input)?.is_some() && at_keyword_boundary(input, 3) {
        let _: &str = take_while(3..=3, |_: char| true).parse_next(input)?;
        multispace0.void().parse_next(input)?;
        let rhs = parse_where_expr_bp(input, 5)?;
        return Ok(WhereExpr::Not(Box::new(rhs)));
    }

    // Parenthesized group
    if opt('(').parse_next(input)?.is_some() {
        multispace0.void().parse_next(input)?;
        let expr = parse_where_expr_bp(input, 0)?;
        multispace0.void().parse_next(input)?;
        ')'.parse_next(input)?;
        return Ok(expr);
    }

    we_comparison(input)
}

fn parse_where_expr_bp(input: &mut &str, min_bp: u8) -> ModalResult<WhereExpr> {
    let mut lhs = parse_where_prefix(input)?;

    loop {
        multispace0.void().parse_next(input)?;

        let checkpoint = input.checkpoint();

        // Try AND
        if peek(opt(Caseless("and"))).parse_next(input)?.is_some() && at_keyword_boundary(input, 3)
        {
            let (l_bp, r_bp) = (3, 4);
            if l_bp < min_bp {
                input.reset(&checkpoint);
                break;
            }
            let _: &str = take_while(3..=3, |_: char| true).parse_next(input)?;
            multispace0.void().parse_next(input)?;
            let rhs = parse_where_expr_bp(input, r_bp)?;
            lhs = WhereExpr::And(Box::new(lhs), Box::new(rhs));
            continue;
        }

        // Try OR
        if peek(opt(Caseless("or"))).parse_next(input)?.is_some() && at_keyword_boundary(input, 2) {
            let (l_bp, r_bp) = (1, 2);
            if l_bp < min_bp {
                input.reset(&checkpoint);
                break;
            }
            let _: &str = take_while(2..=2, |_: char| true).parse_next(input)?;
            multispace0.void().parse_next(input)?;
            let rhs = parse_where_expr_bp(input, r_bp)?;
            lhs = WhereExpr::Or(Box::new(lhs), Box::new(rhs));
            continue;
        }

        break;
    }

    Ok(lhs)
}

// --- Pipeline stage parsing ---

/// Parse `| stage` (pipe + whitespace + stage).
fn preceded_stage(input: &mut &str) -> ModalResult<Stage> {
    multispace0.void().parse_next(input)?;
    '|'.parse_next(input)?;
    multispace0.void().parse_next(input)?;
    stage.parse_next(input)
}

/// Parse a single stage: keyword followed by raw args until next `|` or end.
fn stage(input: &mut &str) -> ModalResult<Stage> {
    let keyword = stage_keyword(input)?;
    multispace0.void().parse_next(input)?;

    // Collect the raw argument text until next unquoted `|` or end of input
    let args = raw_stage_args(input)?;

    // Offset is set to 0 here and fixed up by Query::parse after all stages are collected.
    match keyword {
        "where" => Ok(Stage::Where(args.to_string(), 0)),
        "stats" => Ok(Stage::Stats(args.to_string(), 0)),
        "sort" => Ok(Stage::Sort(args.to_string(), 0)),
        "dedup" => Ok(Stage::Dedup(args.to_string(), 0)),
        "top" => Ok(Stage::Top(args.to_string(), 0)),
        "rare" => Ok(Stage::Rare(args.to_string(), 0)),
        "timechart" => Ok(Stage::Timechart(args.to_string(), 0)),
        "rex" => Ok(Stage::Rex(args.to_string(), 0)),
        _ => Err(ErrMode::Backtrack(ContextError::new())),
    }
}

/// Parse a stage keyword (case-insensitive).
fn stage_keyword<'i>(input: &mut &'i str) -> ModalResult<&'i str> {
    let checkpoint = input.checkpoint();
    let word = take_while(1.., |c: char| c.is_alphanumeric() || c == '_').parse_next(input)?;

    let lower = word.to_lowercase();
    match lower.as_str() {
        "where" | "stats" | "sort" | "dedup" | "top" | "rare" | "timechart" | "rex" => Ok(word),
        _ => {
            input.reset(&checkpoint);
            Err(ErrMode::Backtrack(ContextError::new()))
        }
    }
}

/// Collect raw text until the next unquoted, unescaped `|` or end of input.
/// Respects quoted strings and regex literals.
fn raw_stage_args<'i>(input: &mut &'i str) -> ModalResult<&'i str> {
    let start = input.checkpoint();
    let start_len = input.len();

    loop {
        if input.is_empty() || input.starts_with('|') {
            break;
        }

        let ch = input.as_bytes()[0] as char;

        if ch == '"' {
            // Skip quoted string
            let _: &str =
                delimited('"', take_while(0.., |c: char| c != '"'), '"').parse_next(input)?;
        } else if ch == '\'' {
            // Skip single-quoted string
            let _: &str =
                delimited('\'', take_while(0.., |c: char| c != '\''), '\'').parse_next(input)?;
        } else if ch == '/' {
            // Could be a regex literal — try to match /pattern/
            let cp = input.checkpoint();
            let regex_result: ModalResult<&str> =
                delimited('/', take_while(1.., |c: char| c != '/'), '/').parse_next(input);
            if regex_result.is_err() {
                input.reset(&cp);
                // Not a regex, just consume the character
                let _ = winnow::token::any.parse_next(input)?;
            }
        } else {
            let _ = winnow::token::any.parse_next(input)?;
        }
    }

    let consumed_len = start_len - input.len();
    input.reset(&start);
    let result = &input[..consumed_len];
    *input = &input[consumed_len..];

    Ok(result.trim())
}

#[cfg(test)]
mod tests {
    use super::*;
    use rstest::rstest;

    // --- Basic filter term parsing ---

    #[test]
    fn parse_empty() {
        let q = Query::parse("").unwrap();
        assert_eq!(q, Query::default());
    }

    #[test]
    fn parse_text_search() {
        let q = Query::parse("\"timeout\"").unwrap();
        assert_eq!(q.filter.terms.len(), 1);
        assert_eq!(
            q.filter.terms[0],
            FilterTerm::TextSearch("timeout".to_string())
        );
    }

    #[test]
    fn parse_regex_search() {
        let q = Query::parse(r"/error\d+/").unwrap();
        assert_eq!(q.filter.terms.len(), 1);
        assert_eq!(
            q.filter.terms[0],
            FilterTerm::RegexSearch(r"error\d+".to_string())
        );
    }

    #[test]
    fn parse_level_single() {
        let q = Query::parse("level=ERROR").unwrap();
        assert_eq!(q.filter.terms.len(), 1);
        assert_eq!(
            q.filter.terms[0],
            FilterTerm::Level(LevelSet::from_levels(&[Level::Error]))
        );
    }

    #[test]
    fn parse_level_double_eq() {
        let q = Query::parse("level==WARN").unwrap();
        assert_eq!(q.filter.terms.len(), 1);
        assert_eq!(
            q.filter.terms[0],
            FilterTerm::Level(LevelSet::from_levels(&[Level::Warn]))
        );
    }

    #[test]
    fn parse_level_in() {
        let q = Query::parse("level IN (WARN, ERROR)").unwrap();
        assert_eq!(q.filter.terms.len(), 1);
        assert_eq!(
            q.filter.terms[0],
            FilterTerm::Level(LevelSet::from_levels(&[Level::Warn, Level::Error]))
        );
    }

    #[test]
    fn parse_level_in_case_insensitive() {
        let q = Query::parse("LEVEL in (warn, error)").unwrap();
        assert_eq!(q.filter.terms.len(), 1);
        assert_eq!(
            q.filter.terms[0],
            FilterTerm::Level(LevelSet::from_levels(&[Level::Warn, Level::Error]))
        );
    }

    #[test]
    fn parse_target_glob() {
        let q = Query::parse("target~\"myapp::*\"").unwrap();
        assert_eq!(q.filter.terms.len(), 1);
        assert_eq!(
            q.filter.terms[0],
            FilterTerm::TargetGlob("myapp::*".to_string())
        );
    }

    #[test]
    fn parse_target_exclude() {
        let q = Query::parse("target!~\"noise::*\"").unwrap();
        assert_eq!(q.filter.terms.len(), 1);
        assert_eq!(
            q.filter.terms[0],
            FilterTerm::TargetExclude("noise::*".to_string())
        );
    }

    #[test]
    fn parse_field_comparison() {
        let q = Query::parse("count > 5").unwrap();
        assert_eq!(q.filter.terms.len(), 1);
        assert_eq!(
            q.filter.terms[0],
            FilterTerm::Expr(WhereExpr::Comparison {
                field: "count".to_string(),
                op: FieldOp::Gt,
                value: Value::Integer(5),
            })
        );
    }

    #[test]
    fn parse_boolean_expression() {
        let q =
            Query::parse("(level == ERROR OR level == WARN) AND target contains myapp").unwrap();
        assert_eq!(q.filter.terms.len(), 1);
        match &q.filter.terms[0] {
            FilterTerm::Expr(WhereExpr::And(_, _)) => {} // good
            other => panic!("expected Expr(And), got {other:?}"),
        }
    }

    // --- Multiple filter terms ---

    #[test]
    fn parse_multiple_terms() {
        let q = Query::parse("level=ERROR \"timeout\" count > 5").unwrap();
        assert_eq!(q.filter.terms.len(), 3);
        assert!(matches!(q.filter.terms[0], FilterTerm::Level(_)));
        assert!(matches!(q.filter.terms[1], FilterTerm::TextSearch(_)));
        assert!(matches!(q.filter.terms[2], FilterTerm::Expr(_)));
    }

    // --- Pipeline stages ---

    #[test]
    fn parse_single_stage() {
        let q = Query::parse("| stats count by level").unwrap();
        assert_eq!(q.stages.len(), 1);
        assert_eq!(q.stages[0], Stage::Stats("count by level".to_string(), 2));
    }

    #[test]
    fn parse_multiple_stages() {
        let q =
            Query::parse("| where duration > 100 | stats count by target | sort -count").unwrap();
        assert_eq!(q.stages.len(), 3);
        assert_eq!(q.stages[0], Stage::Where("duration > 100".to_string(), 2));
        assert_eq!(q.stages[1], Stage::Stats("count by target".to_string(), 25));
        assert_eq!(q.stages[2], Stage::Sort("-count".to_string(), 49));
    }

    #[rstest]
    #[case("| where x > 1", Stage::Where("x > 1".to_string(), 2))]
    #[case("| stats count", Stage::Stats("count".to_string(), 2))]
    #[case("| sort -name", Stage::Sort("-name".to_string(), 2))]
    #[case("| dedup message", Stage::Dedup("message".to_string(), 2))]
    #[case("| top 10 target", Stage::Top("10 target".to_string(), 2))]
    #[case("| rare 5 level", Stage::Rare("5 level".to_string(), 2))]
    #[case("| timechart span=5m count", Stage::Timechart("span=5m count".to_string(), 2))]
    fn parse_stage_variants(#[case] input: &str, #[case] expected: Stage) {
        let q = Query::parse(input).unwrap();
        assert_eq!(q.stages.len(), 1);
        assert_eq!(q.stages[0], expected);
    }

    // --- Full queries ---

    #[test]
    fn parse_full_query() {
        let q = Query::parse(
            "level IN (WARN, ERROR) \"timeout\" | where duration > 100 | stats count by target",
        )
        .unwrap();
        assert_eq!(q.filter.terms.len(), 2);
        assert!(matches!(q.filter.terms[0], FilterTerm::Level(_)));
        assert!(matches!(q.filter.terms[1], FilterTerm::TextSearch(_)));
        assert_eq!(q.stages.len(), 2);
    }

    // --- Round-trip tests ---

    #[test]
    fn round_trip_text_search() {
        let q = Query::parse("\"timeout\"").unwrap();
        let s = q.to_string();
        assert_eq!(s, "\"timeout\"");
        let q2 = Query::parse(&s).unwrap();
        assert_eq!(q, q2);
    }

    #[test]
    fn round_trip_level_single() {
        let q = Query::parse("level=ERROR").unwrap();
        let s = q.to_string();
        assert_eq!(s, "level=ERROR");
        let q2 = Query::parse(&s).unwrap();
        assert_eq!(q, q2);
    }

    #[test]
    fn round_trip_level_multi() {
        let q = Query::parse("level IN (WARN, ERROR)").unwrap();
        let s = q.to_string();
        assert_eq!(s, "level IN (WARN, ERROR)");
        let q2 = Query::parse(&s).unwrap();
        assert_eq!(q, q2);
    }

    #[test]
    fn round_trip_with_stages() {
        let q = Query::parse("level=ERROR | stats count by target | sort -count").unwrap();
        let s = q.to_string();
        let q2 = Query::parse(&s).unwrap();
        assert_eq!(q, q2);
    }

    // --- Context-aware pipe splitting ---

    #[test]
    fn pipe_inside_quoted_string() {
        let q = Query::parse("| where message contains \"foo|bar\"").unwrap();
        assert_eq!(q.stages.len(), 1);
        assert_eq!(
            q.stages[0],
            Stage::Where("message contains \"foo|bar\"".to_string(), 2)
        );
    }

    // --- Error cases ---

    #[test]
    fn error_unclosed_quote() {
        let err = Query::parse("\"unterminated").unwrap_err();
        assert!(
            err.message.contains("unterminated") || err.message.contains("parse error"),
            "error was: {err}"
        );
    }
}
