use std::collections::HashMap;

use crate::model::entry::Value;
use crate::model::store::{LogStore as _, VecStore};
use crate::query::{
    AggregateTable, ColumnAlignment, ColumnDef, PipelineStage, StageInput, StageOutput,
};

/// An aggregate function to compute over a group of entries.
#[derive(Debug, Clone)]
pub enum AggregateFunction {
    Count,
    Avg(String),
    Sum(String),
    Min(String),
    Max(String),
    /// Distinct count of unique values.
    Dc(String),
}

impl AggregateFunction {
    pub fn column_name(&self) -> String {
        match self {
            AggregateFunction::Count => "count".to_string(),
            AggregateFunction::Avg(f) => format!("avg({f})"),
            AggregateFunction::Sum(f) => format!("sum({f})"),
            AggregateFunction::Min(f) => format!("min({f})"),
            AggregateFunction::Max(f) => format!("max({f})"),
            AggregateFunction::Dc(f) => format!("dc({f})"),
        }
    }
}

/// Accumulator for computing a single aggregate function over a group.
#[derive(Debug)]
pub enum Accumulator {
    Count(usize),
    Avg {
        sum: f64,
        count: usize,
    },
    Sum(f64),
    Min(Option<f64>),
    Max(Option<f64>),
    Dc {
        seen: std::collections::HashSet<Value>,
    },
}

impl Accumulator {
    pub fn new(func: &AggregateFunction) -> Self {
        match func {
            AggregateFunction::Count => Accumulator::Count(0),
            AggregateFunction::Avg(_) => Accumulator::Avg { sum: 0.0, count: 0 },
            AggregateFunction::Sum(_) => Accumulator::Sum(0.0),
            AggregateFunction::Min(_) => Accumulator::Min(None),
            AggregateFunction::Max(_) => Accumulator::Max(None),
            AggregateFunction::Dc(_) => Accumulator::Dc {
                seen: std::collections::HashSet::new(),
            },
        }
    }

    pub fn feed(&mut self, field_value: Option<&Value>) {
        match self {
            Accumulator::Count(n) => *n += 1,
            Accumulator::Avg { sum, count } => {
                if let Some(v) = field_value.and_then(as_f64) {
                    *sum += v;
                    *count += 1;
                }
            }
            Accumulator::Sum(s) => {
                if let Some(v) = field_value.and_then(as_f64) {
                    *s += v;
                }
            }
            Accumulator::Min(current) => {
                if let Some(v) = field_value.and_then(as_f64) {
                    *current = Some(current.map_or(v, |c: f64| c.min(v)));
                }
            }
            Accumulator::Max(current) => {
                if let Some(v) = field_value.and_then(as_f64) {
                    *current = Some(current.map_or(v, |c: f64| c.max(v)));
                }
            }
            Accumulator::Dc { seen, .. } => {
                if let Some(v) = field_value {
                    seen.insert(v.clone());
                }
            }
        }
    }

    pub fn finalize(&self) -> Value {
        match self {
            Accumulator::Count(n) => Value::Integer(*n as i64),
            Accumulator::Avg { sum, count } => {
                if *count == 0 {
                    Value::Float(0.0)
                } else {
                    Value::Float(*sum / *count as f64)
                }
            }
            Accumulator::Sum(s) => Value::Float(*s),
            Accumulator::Min(v) => v.map_or(Value::String("null".to_string()), Value::Float),
            Accumulator::Max(v) => v.map_or(Value::String("null".to_string()), Value::Float),
            Accumulator::Dc { seen, .. } => Value::Integer(seen.len() as i64),
        }
    }
}

fn as_f64(v: &Value) -> Option<f64> {
    match v {
        Value::Integer(n) => Some(*n as f64),
        Value::Float(f) => Some(*f),
        _ => None,
    }
}

/// Pipeline stage that computes aggregate functions, optionally grouped by fields.
pub struct StatsStage {
    pub functions: Vec<AggregateFunction>,
    pub group_by: Vec<String>,
}

impl StatsStage {
    /// Parse a stats command argument string.
    ///
    /// Syntax: `func[, func]... [by field[, field]...]`
    ///
    /// Functions: count, avg(field), sum(field), min(field), max(field), dc(field)
    pub fn parse(args: &str) -> Result<Self, String> {
        let args = args.trim();
        if args.is_empty() {
            return Err("stats: expected at least one function".to_string());
        }

        // Split on "by" keyword (case-insensitive) to separate functions from group-by
        let (func_part, group_part) = split_on_by(args);

        let functions = parse_functions(func_part)?;
        if functions.is_empty() {
            return Err("stats: expected at least one function".to_string());
        }

        let group_by: Vec<String> = if let Some(gp) = group_part {
            gp.split(',')
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty())
                .collect()
        } else {
            Vec::new()
        };

        Ok(StatsStage {
            functions,
            group_by,
        })
    }
}

/// Split on the keyword "by" that appears as a standalone word.
pub fn split_on_by(input: &str) -> (&str, Option<&str>) {
    // Find " by " or end-anchored " by"
    let lower = input.to_lowercase();
    for (i, _) in lower.match_indices(" by") {
        let after = i + 3;
        // Check that "by" is a standalone word
        if after >= lower.len() || lower.as_bytes()[after] == b' ' {
            let func_part = input[..i].trim();
            let group_part = if after < input.len() {
                Some(input[after..].trim())
            } else {
                None
            };
            return (func_part, group_part);
        }
    }
    (input.trim(), None)
}

fn parse_functions(input: &str) -> Result<Vec<AggregateFunction>, String> {
    let mut functions = Vec::new();
    for part in input.split(',') {
        let part = part.trim();
        if part.is_empty() {
            continue;
        }
        functions.push(parse_single_function(part)?);
    }
    Ok(functions)
}

pub fn parse_single_function(input: &str) -> Result<AggregateFunction, String> {
    let input = input.trim();

    if input.eq_ignore_ascii_case("count") {
        return Ok(AggregateFunction::Count);
    }

    // Parse function(field) pattern
    if let Some(paren_start) = input.find('(') {
        let paren_end = input
            .find(')')
            .ok_or_else(|| format!("stats: missing closing parenthesis in '{input}'"))?;
        let func_name = input[..paren_start].trim();
        let field = input[paren_start + 1..paren_end].trim();
        if field.is_empty() {
            return Err(format!("stats: empty field name in '{input}'"));
        }

        return match func_name.to_lowercase().as_str() {
            "avg" => Ok(AggregateFunction::Avg(field.to_string())),
            "sum" => Ok(AggregateFunction::Sum(field.to_string())),
            "min" => Ok(AggregateFunction::Min(field.to_string())),
            "max" => Ok(AggregateFunction::Max(field.to_string())),
            "dc" => Ok(AggregateFunction::Dc(field.to_string())),
            _ => Err(format!(
                "stats: unknown function '{func_name}' — expected one of: avg, sum, min, max, dc"
            )),
        };
    }

    // Check if the token is a known function name missing its argument
    let known_with_arg = ["avg", "sum", "min", "max", "dc"];
    let lower = input.to_lowercase();
    if known_with_arg.iter().any(|f| lower == *f) {
        Err(format!(
            "stats: {input} requires a field argument — use {input}(field_name)"
        ))
    } else {
        Err(format!(
            "stats: unknown token '{input}' — expected a function: count, avg(field), sum(field), min(field), max(field), dc(field)"
        ))
    }
}

impl PipelineStage for StatsStage {
    fn apply(&self, input: StageInput, store: &VecStore) -> Result<StageOutput, String> {
        let entry_ids = match input {
            StageInput::EntryIds(ids) => ids,
            StageInput::Table(_) => {
                return Err("stats: cannot aggregate a table (must follow entry list)".to_string());
            }
        };

        // Build group keys and accumulators
        // Key: Vec<Value> for group-by fields (empty vec if no group-by)
        let mut groups: HashMap<Vec<Value>, Vec<Accumulator>> = HashMap::new();
        // Track insertion order for deterministic output
        let mut group_order: Vec<Vec<Value>> = Vec::new();

        for &id in &entry_ids {
            let Some(entry) = store.get(id) else {
                continue;
            };

            // Build group key
            let group_key: Vec<Value> = self
                .group_by
                .iter()
                .map(|field| {
                    entry
                        .resolve_field(field)
                        .unwrap_or(Value::String("(null)".to_string()))
                })
                .collect();

            let accumulators = groups.entry(group_key.clone()).or_insert_with(|| {
                group_order.push(group_key.clone());
                self.functions.iter().map(Accumulator::new).collect()
            });

            // Feed each accumulator the relevant field value
            for (acc, func) in accumulators.iter_mut().zip(&self.functions) {
                let field_value = match func {
                    AggregateFunction::Count => None,
                    AggregateFunction::Avg(f)
                    | AggregateFunction::Sum(f)
                    | AggregateFunction::Min(f)
                    | AggregateFunction::Max(f)
                    | AggregateFunction::Dc(f) => entry.resolve_field(f),
                };
                acc.feed(field_value.as_ref());
            }
        }

        // Build output columns
        let mut columns: Vec<ColumnDef> = self
            .group_by
            .iter()
            .map(|name| ColumnDef {
                name: name.clone(),
                alignment: ColumnAlignment::Left,
            })
            .collect();

        for func in &self.functions {
            columns.push(ColumnDef {
                name: func.column_name(),
                alignment: ColumnAlignment::Right,
            });
        }

        let mut table = AggregateTable::new(columns);

        // Build rows in insertion order
        for key in &group_order {
            let accumulators = &groups[key];
            let mut row: Vec<Value> = key.clone();
            for acc in accumulators {
                row.push(acc.finalize());
            }
            table.push_row(row);
        }

        Ok(StageOutput::Table(table))
    }

    fn description(&self) -> String {
        let funcs: Vec<String> = self.functions.iter().map(|f| f.column_name()).collect();
        if self.group_by.is_empty() {
            format!("stats {}", funcs.join(", "))
        } else {
            format!("stats {} by {}", funcs.join(", "), self.group_by.join(", "))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::entry::{Level, LogEntry};
    use crate::query::PipelineStage as _;

    use crate::model::entry::FieldMap;
    use rstest::rstest;

    fn make_entry(level: Level, target: &str, fields: &[(&str, Value)]) -> LogEntry {
        let f: FieldMap = fields
            .iter()
            .map(|(k, v)| (k.to_string(), v.clone()))
            .collect();
        LogEntry {
            timestamp: None,
            level,
            target: target.to_string(),
            message: "test".to_string(),
            fields: f,
            spans: Vec::new(),
            source_location: None,
            raw: String::new(),
        }
    }

    fn build_store(entries: Vec<LogEntry>) -> VecStore {
        let mut store = VecStore::new();
        for e in entries {
            store.push(e);
        }
        store
    }

    // --- Parser tests ---

    #[rstest]
    #[case("count", 1, 0)]
    #[case("count by level", 1, 1)]
    #[case("count, avg(duration) by target", 2, 1)]
    #[case("count by target, level", 1, 2)]
    fn parse_valid(
        #[case] input: &str,
        #[case] expected_funcs: usize,
        #[case] expected_groups: usize,
    ) {
        let stage = StatsStage::parse(input).unwrap();
        assert_eq!(stage.functions.len(), expected_funcs);
        assert_eq!(stage.group_by.len(), expected_groups);
    }

    #[rstest]
    #[case("")]
    #[case("by level")]
    fn parse_invalid(#[case] input: &str) {
        assert!(StatsStage::parse(input).is_err());
    }

    #[test]
    fn parse_all_functions() {
        let stage = StatsStage::parse("count, avg(x), sum(x), min(x), max(x), dc(x)").unwrap();
        assert_eq!(stage.functions.len(), 6);
    }

    // --- Execution tests ---

    #[test]
    fn stats_count_no_group() {
        let store = build_store(vec![
            make_entry(Level::Info, "a", &[]),
            make_entry(Level::Warn, "b", &[]),
            make_entry(Level::Error, "c", &[]),
        ]);

        let stage = StatsStage::parse("count").unwrap();
        let result = stage
            .apply(StageInput::EntryIds(vec![0, 1, 2]), &store)
            .unwrap();

        match result {
            StageOutput::Table(table) => {
                assert_eq!(table.num_rows(), 1);
                assert_eq!(table.rows[0][0], Value::Integer(3));
            }
            _ => panic!("expected table output"),
        }
    }

    #[test]
    fn stats_count_by_level() {
        let store = build_store(vec![
            make_entry(Level::Info, "a", &[]),
            make_entry(Level::Warn, "b", &[]),
            make_entry(Level::Info, "c", &[]),
            make_entry(Level::Error, "d", &[]),
            make_entry(Level::Info, "e", &[]),
        ]);

        let stage = StatsStage::parse("count by level").unwrap();
        let result = stage
            .apply(StageInput::EntryIds(vec![0, 1, 2, 3, 4]), &store)
            .unwrap();

        match result {
            StageOutput::Table(table) => {
                assert_eq!(table.num_cols(), 2); // level, count
                assert_eq!(table.num_rows(), 3); // INFO, WARN, ERROR

                // First group should be INFO (first seen)
                assert_eq!(table.rows[0][0], Value::String("INFO".to_string()));
                assert_eq!(table.rows[0][1], Value::Integer(3));

                // Second group: WARN
                assert_eq!(table.rows[1][0], Value::String("WARN".to_string()));
                assert_eq!(table.rows[1][1], Value::Integer(1));

                // Third group: ERROR
                assert_eq!(table.rows[2][0], Value::String("ERROR".to_string()));
                assert_eq!(table.rows[2][1], Value::Integer(1));
            }
            _ => panic!("expected table output"),
        }
    }

    #[test]
    fn stats_avg_sum() {
        let store = build_store(vec![
            make_entry(Level::Info, "a", &[("duration", Value::Integer(10))]),
            make_entry(Level::Info, "a", &[("duration", Value::Integer(20))]),
            make_entry(Level::Info, "a", &[("duration", Value::Integer(30))]),
        ]);

        let stage = StatsStage::parse("avg(duration), sum(duration)").unwrap();
        let result = stage
            .apply(StageInput::EntryIds(vec![0, 1, 2]), &store)
            .unwrap();

        match result {
            StageOutput::Table(table) => {
                assert_eq!(table.num_rows(), 1);
                assert_eq!(table.rows[0][0], Value::Float(20.0)); // avg
                assert_eq!(table.rows[0][1], Value::Float(60.0)); // sum
            }
            _ => panic!("expected table output"),
        }
    }

    #[test]
    fn stats_min_max() {
        let store = build_store(vec![
            make_entry(Level::Info, "a", &[("x", Value::Integer(5))]),
            make_entry(Level::Info, "a", &[("x", Value::Integer(2))]),
            make_entry(Level::Info, "a", &[("x", Value::Integer(8))]),
        ]);

        let stage = StatsStage::parse("min(x), max(x)").unwrap();
        let result = stage
            .apply(StageInput::EntryIds(vec![0, 1, 2]), &store)
            .unwrap();

        match result {
            StageOutput::Table(table) => {
                assert_eq!(table.rows[0][0], Value::Float(2.0)); // min
                assert_eq!(table.rows[0][1], Value::Float(8.0)); // max
            }
            _ => panic!("expected table output"),
        }
    }

    #[test]
    fn stats_dc() {
        let store = build_store(vec![
            make_entry(Level::Info, "a", &[("user", Value::String("alice".into()))]),
            make_entry(Level::Info, "a", &[("user", Value::String("bob".into()))]),
            make_entry(Level::Info, "a", &[("user", Value::String("alice".into()))]),
        ]);

        let stage = StatsStage::parse("dc(user)").unwrap();
        let result = stage
            .apply(StageInput::EntryIds(vec![0, 1, 2]), &store)
            .unwrap();

        match result {
            StageOutput::Table(table) => {
                assert_eq!(table.rows[0][0], Value::Integer(2)); // 2 distinct users
            }
            _ => panic!("expected table output"),
        }
    }

    #[test]
    fn stats_with_multiple_group_by() {
        let store = build_store(vec![
            make_entry(Level::Info, "svc_a", &[]),
            make_entry(Level::Error, "svc_a", &[]),
            make_entry(Level::Info, "svc_b", &[]),
        ]);

        let stage = StatsStage::parse("count by target, level").unwrap();
        let result = stage
            .apply(StageInput::EntryIds(vec![0, 1, 2]), &store)
            .unwrap();

        match result {
            StageOutput::Table(table) => {
                assert_eq!(table.num_cols(), 3); // target, level, count
                assert_eq!(table.num_rows(), 3); // 3 unique combos
            }
            _ => panic!("expected table output"),
        }
    }

    #[test]
    fn description_format() {
        let stage = StatsStage::parse("count, avg(dur) by target").unwrap();
        assert_eq!(stage.description(), "stats count, avg(dur) by target");
    }

    #[test]
    fn split_on_by_handles_byword_in_field() {
        // "bytes" contains "by" but should not be split
        let (func, group) = split_on_by("count, avg(bytes)");
        assert_eq!(func, "count, avg(bytes)");
        assert!(group.is_none());
    }
}
