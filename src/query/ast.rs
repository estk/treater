use std::fmt;

use crate::filter::where_expr::WhereExpr;
use crate::model::entry::Level;

/// The complete parsed representation of a user query.
///
/// Structure: `<filter_section> | <stage> | <stage> | ...`
///
/// The filter section (before the first `|`) consists of implicitly ANDed terms.
/// Pipeline stages follow after `|` delimiters.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Query {
    pub filter: FilterSection,
    pub stages: Vec<Stage>,
}

/// The filter section (before the first `|`).
///
/// All terms are implicitly ANDed. Kept as an ordered list so they round-trip
/// through serialization in the same order the user typed them.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct FilterSection {
    pub terms: Vec<FilterTerm>,
}

/// A single search term in the implicit filter section.
#[derive(Debug, Clone, PartialEq)]
pub enum FilterTerm {
    /// `level=ERROR` or `level IN (WARN, ERROR)`.
    Level(LevelSet),

    /// `"timeout"` — bare quoted substring search on message.
    TextSearch(String),

    /// `/error\d+/` — regex search on message.
    RegexSearch(String),

    /// `target~"myapp::*"` — glob include on target field.
    TargetGlob(String),

    /// `target!~"myapp::*"` — glob exclude on target field.
    TargetExclude(String),

    /// A boolean expression: `field op value`, `NOT expr`,
    /// `(a == 1 OR b == 2) AND c == 3`, etc.
    Expr(WhereExpr),
}

/// Set of enabled log levels, using the same bit layout as `LevelFilter`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LevelSet {
    pub bits: u8,
}

impl LevelSet {
    pub fn from_levels(levels: &[Level]) -> Self {
        let mut bits = 0u8;
        for level in levels {
            bits |= level.as_bit();
        }
        Self { bits }
    }

    pub fn all() -> Self {
        Self {
            bits: Level::Trace.as_bit()
                | Level::Debug.as_bit()
                | Level::Info.as_bit()
                | Level::Warn.as_bit()
                | Level::Error.as_bit(),
        }
    }

    pub fn is_all(&self) -> bool {
        *self == Self::all()
    }

    pub fn contains(&self, level: Level) -> bool {
        self.bits & level.as_bit() != 0
    }

    pub fn toggle(&mut self, level: Level) {
        self.bits ^= level.as_bit();
    }

    fn enabled_levels(&self) -> Vec<Level> {
        [
            Level::Trace,
            Level::Debug,
            Level::Info,
            Level::Warn,
            Level::Error,
        ]
        .into_iter()
        .filter(|l| self.contains(*l))
        .collect()
    }
}

/// A pipeline stage after a `|`. The raw argument string is stored
/// and delegated to the existing stage parsers during execution.
/// The `offset` on each variant is the byte position of the stage keyword
/// within the original query string (set during parsing, used for error display).
#[derive(Debug, Clone, PartialEq)]
pub enum Stage {
    Where(String, usize),
    Stats(String, usize),
    Sort(String, usize),
    Dedup(String, usize),
    Top(String, usize),
    Rare(String, usize),
    Timechart(String, usize),
    Rex(String, usize),
}

impl Stage {
    pub fn keyword(&self) -> &'static str {
        match self {
            Stage::Where(..) => "where",
            Stage::Stats(..) => "stats",
            Stage::Sort(..) => "sort",
            Stage::Dedup(..) => "dedup",
            Stage::Top(..) => "top",
            Stage::Rare(..) => "rare",
            Stage::Timechart(..) => "timechart",
            Stage::Rex(..) => "rex",
        }
    }

    fn args(&self) -> &str {
        match self {
            Stage::Where(a, _)
            | Stage::Stats(a, _)
            | Stage::Sort(a, _)
            | Stage::Dedup(a, _)
            | Stage::Top(a, _)
            | Stage::Rare(a, _)
            | Stage::Timechart(a, _)
            | Stage::Rex(a, _) => a,
        }
    }

    /// Byte offset of the stage keyword in the original query string.
    pub fn offset(&self) -> usize {
        match self {
            Stage::Where(_, o)
            | Stage::Stats(_, o)
            | Stage::Sort(_, o)
            | Stage::Dedup(_, o)
            | Stage::Top(_, o)
            | Stage::Rare(_, o)
            | Stage::Timechart(_, o)
            | Stage::Rex(_, o) => *o,
        }
    }
}

// --- Compile: AST → existing filter predicates + pipeline stages ---

use crate::filter::level::LevelFilter;
use crate::filter::predicate::FilterPredicate;
use crate::filter::search::SearchFilter;
use crate::filter::target::TargetFilter;
use crate::model::store::LogStore as _;
use crate::query::{PipelineStage, QueryPipeline};

/// Wrapper that implements `FilterPredicate` for a `WhereExpr`.
struct WhereExprPredicate(WhereExpr);

impl FilterPredicate for WhereExprPredicate {
    fn matches(&self, entry: &crate::model::entry::LogEntry) -> bool {
        self.0.matches(entry)
    }

    fn description(&self) -> String {
        self.0.description()
    }
}

impl FilterSection {
    /// Compile this filter section into a list of `FilterPredicate` trait objects
    /// that can be applied to log entries.
    pub fn compile(&self) -> Result<Vec<Box<dyn FilterPredicate>>, String> {
        let mut predicates: Vec<Box<dyn FilterPredicate>> = Vec::new();

        for term in &self.terms {
            match term {
                FilterTerm::Level(set) => {
                    if !set.is_all() {
                        let mut lf = LevelFilter::none();
                        for level in set.enabled_levels() {
                            lf.toggle(level);
                        }
                        predicates.push(Box::new(lf));
                    }
                }
                FilterTerm::TextSearch(s) => {
                    predicates.push(Box::new(SearchFilter::text(s, false)));
                }
                FilterTerm::RegexSearch(s) => {
                    let sf = SearchFilter::regex(s).map_err(|e| format!("regex error: {e}"))?;
                    predicates.push(Box::new(sf));
                }
                FilterTerm::TargetGlob(pat) => {
                    predicates.push(Box::new(TargetFilter::include(pat)));
                }
                FilterTerm::TargetExclude(pat) => {
                    predicates.push(Box::new(TargetFilter::exclude(pat)));
                }
                FilterTerm::Expr(expr) => {
                    predicates.push(Box::new(WhereExprPredicate(expr.clone())));
                }
            }
        }

        Ok(predicates)
    }
}

impl Query {
    /// Compile the pipeline stages into a `QueryPipeline`.
    ///
    /// Each stage's raw argument string is delegated to the existing
    /// stage parsers (`StatsStage::parse`, `SortStage::parse`, etc.).
    pub fn compile_stages(&self) -> Result<QueryPipeline, crate::query::dsl::DslError> {
        use crate::query::dsl::DslError;

        let mut pipeline = QueryPipeline::new();

        for stage in &self.stages {
            let offset = stage.offset();
            let boxed: Box<dyn PipelineStage> = match stage {
                Stage::Where(args, _) => {
                    let expr = WhereExpr::parse(args).map_err(|e| DslError {
                        message: format!("where: {e}"),
                        offset,
                    })?;
                    Box::new(WhereFilterStage(expr))
                }
                Stage::Stats(args, _) => Box::new(
                    crate::query::aggregate::StatsStage::parse(args)
                        .map_err(|e| DslError { message: e, offset })?,
                ),
                Stage::Sort(args, _) => Box::new(
                    crate::query::sort::SortStage::parse(args)
                        .map_err(|e| DslError { message: e, offset })?,
                ),
                Stage::Dedup(args, _) => Box::new(
                    crate::query::dedup::DedupStage::parse(args)
                        .map_err(|e| DslError { message: e, offset })?,
                ),
                Stage::Top(args, _) => Box::new(
                    crate::query::top::TopStage::parse(args, false)
                        .map_err(|e| DslError { message: e, offset })?,
                ),
                Stage::Rare(args, _) => Box::new(
                    crate::query::top::TopStage::parse(args, true)
                        .map_err(|e| DslError { message: e, offset })?,
                ),
                Stage::Timechart(args, _) => Box::new(
                    crate::query::timechart::TimechartStage::parse(args)
                        .map_err(|e| DslError { message: e, offset })?,
                ),
                Stage::Rex(..) => {
                    continue;
                }
            };
            pipeline.push(boxed);
        }

        Ok(pipeline)
    }
}

/// Pipeline stage that applies a WhereExpr filter to entry IDs.
struct WhereFilterStage(WhereExpr);

impl PipelineStage for WhereFilterStage {
    fn apply(
        &self,
        input: crate::query::StageInput,
        store: &crate::model::store::VecStore,
    ) -> Result<crate::query::StageOutput, String> {
        match input {
            crate::query::StageInput::EntryIds(ids) => {
                let filtered: Vec<usize> = ids
                    .into_iter()
                    .filter(|id| {
                        store
                            .get(*id)
                            .map(|entry| self.0.matches(entry))
                            .unwrap_or(false)
                    })
                    .collect();
                Ok(crate::query::StageOutput::EntryIds(filtered))
            }
            crate::query::StageInput::Table(_) => {
                Err("where: cannot filter aggregate table".to_string())
            }
        }
    }

    fn description(&self) -> String {
        format!("where {}", self.0.description())
    }
}

// --- Display impls for round-tripping ---

impl fmt::Display for Query {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let filter_str = self.filter.to_string();
        write!(f, "{filter_str}")?;
        for stage in &self.stages {
            if filter_str.is_empty() && f.alternate() {
                write!(f, "{stage}")?;
            } else {
                write!(f, " | {stage}")?;
            }
        }
        Ok(())
    }
}

impl fmt::Display for FilterSection {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let mut first = true;
        for term in &self.terms {
            // Skip all-levels term (it's a no-op)
            if let FilterTerm::Level(set) = term
                && set.is_all()
            {
                continue;
            }
            if !first {
                write!(f, " ")?;
            }
            write!(f, "{term}")?;
            first = false;
        }
        Ok(())
    }
}

impl fmt::Display for FilterTerm {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            FilterTerm::Level(set) => {
                let levels = set.enabled_levels();
                if levels.len() == 1 {
                    write!(f, "level={}", levels[0])
                } else {
                    let names: Vec<String> = levels.iter().map(|l| l.to_string()).collect();
                    write!(f, "level IN ({})", names.join(", "))
                }
            }
            FilterTerm::TextSearch(s) => write!(f, "\"{s}\""),
            FilterTerm::RegexSearch(s) => write!(f, "/{s}/"),
            FilterTerm::TargetGlob(pat) => write!(f, "target~\"{pat}\""),
            FilterTerm::TargetExclude(pat) => write!(f, "target!~\"{pat}\""),
            FilterTerm::Expr(expr) => write!(f, "{}", expr.description()),
        }
    }
}

impl fmt::Display for Stage {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let args = self.args();
        if args.is_empty() {
            write!(f, "{}", self.keyword())
        } else {
            write!(f, "{} {args}", self.keyword())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::filter::field::FieldOp;
    use crate::filter::predicate::FilterPredicate as _;
    use crate::model::entry::FieldMap;
    use crate::model::entry::{LogEntry, Value};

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

    // --- Compile tests ---

    #[test]
    fn compile_level_filter() {
        let section = FilterSection {
            terms: vec![FilterTerm::Level(LevelSet::from_levels(&[
                Level::Warn,
                Level::Error,
            ]))],
        };
        let predicates = section.compile().unwrap();
        assert_eq!(predicates.len(), 1);

        assert!(predicates[0].matches(&make_entry(Level::Warn, "app", "msg")));
        assert!(predicates[0].matches(&make_entry(Level::Error, "app", "msg")));
        assert!(!predicates[0].matches(&make_entry(Level::Info, "app", "msg")));
    }

    #[test]
    fn compile_all_levels_produces_no_predicate() {
        let section = FilterSection {
            terms: vec![FilterTerm::Level(LevelSet::all())],
        };
        let predicates = section.compile().unwrap();
        assert_eq!(predicates.len(), 0); // all-pass, no filter needed
    }

    #[test]
    fn compile_text_search() {
        let section = FilterSection {
            terms: vec![FilterTerm::TextSearch("timeout".to_string())],
        };
        let predicates = section.compile().unwrap();
        assert_eq!(predicates.len(), 1);

        assert!(predicates[0].matches(&make_entry(Level::Info, "app", "connection timeout")));
        assert!(!predicates[0].matches(&make_entry(Level::Info, "app", "success")));
    }

    #[test]
    fn compile_regex_search() {
        let section = FilterSection {
            terms: vec![FilterTerm::RegexSearch(r"error\d+".to_string())],
        };
        let predicates = section.compile().unwrap();
        assert_eq!(predicates.len(), 1);

        assert!(predicates[0].matches(&make_entry(Level::Info, "app", "error42 occurred")));
        assert!(!predicates[0].matches(&make_entry(Level::Info, "app", "no errors")));
    }

    #[test]
    fn compile_target_glob() {
        let section = FilterSection {
            terms: vec![FilterTerm::TargetGlob("myapp::*".to_string())],
        };
        let predicates = section.compile().unwrap();
        assert_eq!(predicates.len(), 1);

        assert!(predicates[0].matches(&make_entry(Level::Info, "myapp::handler", "msg")));
        assert!(!predicates[0].matches(&make_entry(Level::Info, "other::handler", "msg")));
    }

    #[test]
    fn compile_target_exclude() {
        let section = FilterSection {
            terms: vec![FilterTerm::TargetExclude("noise::*".to_string())],
        };
        let predicates = section.compile().unwrap();
        assert_eq!(predicates.len(), 1);

        assert!(!predicates[0].matches(&make_entry(Level::Info, "noise::verbose", "msg")));
        assert!(predicates[0].matches(&make_entry(Level::Info, "app::handler", "msg")));
    }

    #[test]
    fn compile_where_expr() {
        let section = FilterSection {
            terms: vec![FilterTerm::Expr(WhereExpr::Comparison {
                field: "count".to_string(),
                op: FieldOp::Gt,
                value: Value::Integer(5),
            })],
        };
        let predicates = section.compile().unwrap();
        assert_eq!(predicates.len(), 1);

        let entry_match =
            make_entry_with_fields(Level::Info, "app", "msg", &[("count", Value::Integer(10))]);
        let entry_no_match =
            make_entry_with_fields(Level::Info, "app", "msg", &[("count", Value::Integer(3))]);

        assert!(predicates[0].matches(&entry_match));
        assert!(!predicates[0].matches(&entry_no_match));
    }

    #[test]
    fn compile_multiple_terms_all_must_match() {
        let section = FilterSection {
            terms: vec![
                FilterTerm::Level(LevelSet::from_levels(&[Level::Error])),
                FilterTerm::TextSearch("timeout".to_string()),
            ],
        };
        let predicates = section.compile().unwrap();
        assert_eq!(predicates.len(), 2);

        // Both must match
        assert!(predicates.iter().all(|p| p.matches(&make_entry(
            Level::Error,
            "app",
            "connection timeout"
        ))));
        // Level matches but not search
        assert!(
            !predicates
                .iter()
                .all(|p| p.matches(&make_entry(Level::Error, "app", "success")))
        );
        // Search matches but not level
        assert!(!predicates.iter().all(|p| p.matches(&make_entry(
            Level::Info,
            "app",
            "connection timeout"
        ))));
    }

    #[test]
    fn compile_stages_stats() {
        let q = Query {
            filter: FilterSection::default(),
            stages: vec![Stage::Stats("count by level".to_string(), 0)],
        };
        let pipeline = q.compile_stages().unwrap();
        assert!(!pipeline.is_empty());
    }

    #[test]
    fn compile_stages_sort() {
        let q = Query {
            filter: FilterSection::default(),
            stages: vec![Stage::Sort("-count".to_string(), 0)],
        };
        let pipeline = q.compile_stages().unwrap();
        assert!(!pipeline.is_empty());
    }

    // --- Display tests ---

    #[test]
    fn display_empty_query() {
        let q = Query::default();
        assert_eq!(q.to_string(), "");
    }

    #[test]
    fn display_level_single() {
        let term = FilterTerm::Level(LevelSet::from_levels(&[Level::Error]));
        assert_eq!(term.to_string(), "level=ERROR");
    }

    #[test]
    fn display_level_multiple() {
        let term = FilterTerm::Level(LevelSet::from_levels(&[Level::Warn, Level::Error]));
        assert_eq!(term.to_string(), "level IN (WARN, ERROR)");
    }

    #[test]
    fn display_text_search() {
        let term = FilterTerm::TextSearch("timeout".to_string());
        assert_eq!(term.to_string(), "\"timeout\"");
    }

    #[test]
    fn display_regex_search() {
        let term = FilterTerm::RegexSearch(r"error\d+".to_string());
        assert_eq!(term.to_string(), r"/error\d+/");
    }

    #[test]
    fn display_target_glob() {
        let term = FilterTerm::TargetGlob("myapp::*".to_string());
        assert_eq!(term.to_string(), "target~\"myapp::*\"");
    }

    #[test]
    fn display_target_exclude() {
        let term = FilterTerm::TargetExclude("noise::*".to_string());
        assert_eq!(term.to_string(), "target!~\"noise::*\"");
    }

    #[test]
    fn display_expr() {
        let expr = WhereExpr::Comparison {
            field: "count".to_string(),
            op: FieldOp::Gt,
            value: Value::Integer(5),
        };
        let term = FilterTerm::Expr(expr);
        assert_eq!(term.to_string(), "count > 5");
    }

    #[test]
    fn display_full_query() {
        let q = Query {
            filter: FilterSection {
                terms: vec![
                    FilterTerm::Level(LevelSet::from_levels(&[Level::Warn, Level::Error])),
                    FilterTerm::TextSearch("timeout".to_string()),
                ],
            },
            stages: vec![
                Stage::Where("duration > 100".to_string(), 0),
                Stage::Stats("count by target".to_string(), 0),
            ],
        };
        assert_eq!(
            q.to_string(),
            "level IN (WARN, ERROR) \"timeout\" | where duration > 100 | stats count by target"
        );
    }

    #[test]
    fn display_all_levels_omitted() {
        let q = Query {
            filter: FilterSection {
                terms: vec![
                    FilterTerm::Level(LevelSet::all()),
                    FilterTerm::TextSearch("hello".to_string()),
                ],
            },
            stages: vec![],
        };
        // All-levels term is omitted in display
        assert_eq!(q.to_string(), "\"hello\"");
    }

    #[test]
    fn display_stage_only() {
        let q = Query {
            filter: FilterSection::default(),
            stages: vec![Stage::Stats("count by level".to_string(), 0)],
        };
        assert_eq!(q.to_string(), " | stats count by level");
    }
}
