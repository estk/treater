use std::collections::BTreeMap;

use chrono::{DateTime, TimeDelta, Utc};

use crate::model::entry::Value;
use crate::model::store::LogStore as _;
use crate::query::aggregate::{Accumulator, AggregateFunction, parse_single_function, split_on_by};
use crate::query::{
    AggregateTable, ColumnAlignment, ColumnDef, PipelineStage, StageInput, StageOutput,
};

/// Pipeline stage that groups log entries into time buckets and computes
/// aggregates per bucket, optionally split by a field value.
pub struct TimechartStage {
    pub span: Option<TimeDelta>,
    pub function: AggregateFunction,
    pub split_by: Option<String>,
}

impl TimechartStage {
    /// Parse a timechart command argument string.
    ///
    /// Syntax: `[span=<duration>] <function> [by <field>]`
    ///
    /// Duration units: s (seconds), m (minutes), h (hours).
    /// Functions: count, avg(field), sum(field), min(field), max(field)
    pub fn parse(args: &str) -> Result<Self, String> {
        let args = args.trim();
        if args.is_empty() {
            return Err("timechart: expected at least one function".to_string());
        }

        let mut remaining = args;
        let mut span = None;

        // Parse optional span=<duration> prefix
        if let Some(rest) = remaining.strip_prefix("span=") {
            let space_idx = rest
                .find(' ')
                .ok_or_else(|| "timechart: expected function after span=<duration>".to_string())?;
            let duration_str = &rest[..space_idx];
            span = Some(parse_duration(duration_str)?);
            remaining = rest[space_idx..].trim();
        }

        // Split on "by" keyword to separate function from split-by field
        let (func_part, group_part) = split_on_by(remaining);

        let function =
            parse_single_function(func_part).map_err(|e| e.replace("stats:", "timechart:"))?;

        let split_by = group_part
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty());

        Ok(TimechartStage {
            span,
            function,
            split_by,
        })
    }
}

/// Parse a duration string like "1s", "5m", "2h" into a chrono TimeDelta.
fn parse_duration(s: &str) -> Result<TimeDelta, String> {
    let s = s.trim();
    if s.is_empty() {
        return Err("timechart: empty duration".to_string());
    }

    let (num_str, unit) = s.split_at(s.len() - 1);
    let n: i64 = num_str
        .parse()
        .map_err(|_| format!("timechart: invalid duration number '{num_str}'"))?;

    if n <= 0 {
        return Err(format!("timechart: duration must be positive, got '{s}'"));
    }

    match unit {
        "s" => {
            TimeDelta::try_seconds(n).ok_or_else(|| format!("timechart: duration overflow '{s}'"))
        }
        "m" => {
            TimeDelta::try_minutes(n).ok_or_else(|| format!("timechart: duration overflow '{s}'"))
        }
        "h" => TimeDelta::try_hours(n).ok_or_else(|| format!("timechart: duration overflow '{s}'")),
        _ => Err(format!(
            "timechart: unknown duration unit '{unit}' (expected s, m, h)"
        )),
    }
}

/// Pick a span that produces between 20 and 50 buckets for the given range.
fn auto_detect_span(range: TimeDelta) -> TimeDelta {
    let range_secs = range.num_seconds().max(1);

    // Try standard bucket sizes from smallest to largest.
    // Pick the first one that produces <= 50 buckets.
    let candidates = [
        1, 2, 5, 10, 15, 30, 60, 120, 300, 600, 900, 1800, 3600, 7200, 14400, 28800, 43200, 86400,
    ];

    for &secs in &candidates {
        let buckets = (range_secs + secs - 1) / secs; // ceil division
        if buckets <= 50 {
            return TimeDelta::seconds(secs);
        }
    }

    // Fallback: divide range into ~30 buckets
    let secs = (range_secs / 30).max(1);
    TimeDelta::seconds(secs)
}

/// Format a bucket timestamp based on the span duration.
/// Short spans (< 1 day) use HH:MM:SS, longer spans include the date.
fn format_bucket_time(ts: DateTime<Utc>, span: TimeDelta) -> String {
    if span.num_hours() >= 24 {
        ts.format("%Y-%m-%d %H:%M").to_string()
    } else {
        ts.format("%H:%M:%S").to_string()
    }
}

impl PipelineStage for TimechartStage {
    fn apply(
        &self,
        input: StageInput,
        store: &crate::model::store::VecStore,
    ) -> Result<StageOutput, String> {
        let entry_ids = match input {
            StageInput::EntryIds(ids) => ids,
            StageInput::Table(_) => {
                return Err(
                    "timechart: cannot aggregate a table (must follow entry list)".to_string(),
                );
            }
        };

        // Collect entries that have timestamps
        let mut timestamped: Vec<(DateTime<Utc>, usize)> = Vec::new();
        for &id in &entry_ids {
            if let Some(entry) = store.get(id)
                && let Some(ts) = entry.timestamp
            {
                timestamped.push((ts, id));
            }
        }

        if timestamped.is_empty() {
            // Return an empty table
            let columns = vec![
                ColumnDef {
                    name: "time".to_string(),
                    alignment: ColumnAlignment::Left,
                },
                ColumnDef {
                    name: self.function.column_name(),
                    alignment: ColumnAlignment::Right,
                },
            ];
            return Ok(StageOutput::Table(AggregateTable::new(columns)));
        }

        // Determine time range
        let min_ts = timestamped.iter().map(|(ts, _)| *ts).min().unwrap();
        let max_ts = timestamped.iter().map(|(ts, _)| *ts).max().unwrap();
        let range = max_ts - min_ts;

        // Determine span
        let span = self.span.unwrap_or_else(|| auto_detect_span(range));

        let span_secs = span.num_seconds().max(1);

        // Assign each entry to a bucket index
        // bucket_index = (entry_ts - min_ts).num_seconds() / span_secs
        let num_buckets = if range.num_seconds() == 0 {
            1
        } else {
            (range.num_seconds() / span_secs) as usize + 1
        };

        if self.split_by.is_some() {
            self.apply_split(&timestamped, store, min_ts, span, span_secs, num_buckets)
        } else {
            self.apply_simple(&timestamped, store, min_ts, span, span_secs, num_buckets)
        }
    }

    fn description(&self) -> String {
        let mut parts = Vec::new();
        if let Some(span) = self.span {
            parts.push(format!("span={}", format_span(span)));
        }
        parts.push(self.function.column_name());
        if let Some(ref field) = self.split_by {
            parts.push(format!("by {field}"));
        }
        format!("timechart {}", parts.join(" "))
    }
}

impl TimechartStage {
    fn apply_simple(
        &self,
        timestamped: &[(DateTime<Utc>, usize)],
        store: &crate::model::store::VecStore,
        min_ts: DateTime<Utc>,
        span: TimeDelta,
        span_secs: i64,
        num_buckets: usize,
    ) -> Result<StageOutput, String> {
        let mut accumulators: Vec<Accumulator> = (0..num_buckets)
            .map(|_| Accumulator::new(&self.function))
            .collect();

        for &(ts, id) in timestamped {
            let bucket = ((ts - min_ts).num_seconds() / span_secs) as usize;
            let bucket = bucket.min(num_buckets - 1);

            if let Some(entry) = store.get(id) {
                let field_value = match &self.function {
                    AggregateFunction::Count => None,
                    AggregateFunction::Avg(f)
                    | AggregateFunction::Sum(f)
                    | AggregateFunction::Min(f)
                    | AggregateFunction::Max(f)
                    | AggregateFunction::Dc(f) => entry.resolve_field(f),
                };
                accumulators[bucket].feed(field_value.as_ref());
            }
        }

        let columns = vec![
            ColumnDef {
                name: "time".to_string(),
                alignment: ColumnAlignment::Left,
            },
            ColumnDef {
                name: self.function.column_name(),
                alignment: ColumnAlignment::Right,
            },
        ];

        let mut table = AggregateTable::new(columns);
        for (i, acc) in accumulators.iter().enumerate() {
            let bucket_ts = min_ts + span * i as i32;
            let time_str = format_bucket_time(bucket_ts, span);
            table.push_row(vec![Value::String(time_str), acc.finalize()]);
        }

        Ok(StageOutput::Table(table))
    }

    fn apply_split(
        &self,
        timestamped: &[(DateTime<Utc>, usize)],
        store: &crate::model::store::VecStore,
        min_ts: DateTime<Utc>,
        span: TimeDelta,
        span_secs: i64,
        num_buckets: usize,
    ) -> Result<StageOutput, String> {
        let split_field = self.split_by.as_ref().unwrap();

        // Discover split values and track their insertion order
        let mut split_order: Vec<String> = Vec::new();
        let mut split_index: BTreeMap<String, usize> = BTreeMap::new();

        // First pass: discover all split values
        for &(_ts, id) in timestamped {
            if let Some(entry) = store.get(id) {
                let val = entry
                    .resolve_field(split_field)
                    .map(|v| v.to_string())
                    .unwrap_or_else(|| "(null)".to_string());
                if !split_index.contains_key(&val) {
                    split_index.insert(val.clone(), split_order.len());
                    split_order.push(val);
                }
            }
        }

        let num_splits = split_order.len();

        // Create a 2D array: accumulators[bucket][split_index]
        let mut accumulators: Vec<Vec<Accumulator>> = (0..num_buckets)
            .map(|_| {
                (0..num_splits)
                    .map(|_| Accumulator::new(&self.function))
                    .collect()
            })
            .collect();

        // Second pass: feed accumulators
        for &(ts, id) in timestamped {
            let bucket = ((ts - min_ts).num_seconds() / span_secs) as usize;
            let bucket = bucket.min(num_buckets - 1);

            if let Some(entry) = store.get(id) {
                let val = entry
                    .resolve_field(split_field)
                    .map(|v| v.to_string())
                    .unwrap_or_else(|| "(null)".to_string());
                let si = split_index[&val];

                let field_value = match &self.function {
                    AggregateFunction::Count => None,
                    AggregateFunction::Avg(f)
                    | AggregateFunction::Sum(f)
                    | AggregateFunction::Min(f)
                    | AggregateFunction::Max(f)
                    | AggregateFunction::Dc(f) => entry.resolve_field(f),
                };
                accumulators[bucket][si].feed(field_value.as_ref());
            }
        }

        // Build columns: [time, split_val_1, split_val_2, ...]
        let mut columns = vec![ColumnDef {
            name: "time".to_string(),
            alignment: ColumnAlignment::Left,
        }];
        for val in &split_order {
            columns.push(ColumnDef {
                name: val.clone(),
                alignment: ColumnAlignment::Right,
            });
        }

        let mut table = AggregateTable::new(columns);
        for (i, bucket_accs) in accumulators.iter().enumerate() {
            let bucket_ts = min_ts + span * i as i32;
            let time_str = format_bucket_time(bucket_ts, span);
            let mut row = vec![Value::String(time_str)];
            for acc in bucket_accs {
                row.push(acc.finalize());
            }
            table.push_row(row);
        }

        Ok(StageOutput::Table(table))
    }
}

/// Format a span duration back into a human-readable string.
fn format_span(d: TimeDelta) -> String {
    let secs = d.num_seconds();
    if secs % 3600 == 0 {
        format!("{}h", secs / 3600)
    } else if secs % 60 == 0 {
        format!("{}m", secs / 60)
    } else {
        format!("{secs}s")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::entry::{Level, LogEntry};
    use crate::model::store::{LogStore as _, VecStore};
    use crate::query::PipelineStage as _;
    use chrono::TimeZone as _;
    use rstest::rstest;
    use std::collections::BTreeMap;

    fn make_entry_at(ts: DateTime<Utc>, level: Level, fields: &[(&str, Value)]) -> LogEntry {
        let f: BTreeMap<String, Value> = fields
            .iter()
            .map(|(k, v)| (k.to_string(), v.clone()))
            .collect();
        LogEntry {
            timestamp: Some(ts),
            level,
            target: "test".to_string(),
            message: "test".to_string(),
            fields: f,
            spans: Vec::new(),
            source_location: None,
            raw: String::new(),
        }
    }

    fn make_entry_no_ts(level: Level) -> LogEntry {
        LogEntry {
            timestamp: None,
            level,
            target: "test".to_string(),
            message: "test".to_string(),
            fields: BTreeMap::new(),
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

    fn ts(hour: u32, min: u32, sec: u32) -> DateTime<Utc> {
        Utc.with_ymd_and_hms(2025, 1, 15, hour, min, sec).unwrap()
    }

    // --- Parser tests ---

    #[rstest]
    #[case("count", None, "count", None)]
    #[case("span=1m count", Some(60), "count", None)]
    #[case("span=5m count by level", Some(300), "count", Some("level"))]
    #[case("avg(duration)", None, "avg(duration)", None)]
    #[case("span=1h avg(duration)", Some(3600), "avg(duration)", None)]
    fn parse_valid(
        #[case] input: &str,
        #[case] expected_span_secs: Option<i64>,
        #[case] expected_func_name: &str,
        #[case] expected_split: Option<&str>,
    ) {
        let stage = TimechartStage::parse(input).unwrap();
        assert_eq!(
            stage.span.map(|d| d.num_seconds()),
            expected_span_secs,
            "span mismatch for input '{input}'"
        );
        assert_eq!(
            stage.function.column_name(),
            expected_func_name,
            "function mismatch for input '{input}'"
        );
        assert_eq!(
            stage.split_by.as_deref(),
            expected_split,
            "split_by mismatch for input '{input}'"
        );
    }

    #[rstest]
    #[case("")]
    #[case("span=1m")]
    fn parse_invalid(#[case] input: &str) {
        assert!(TimechartStage::parse(input).is_err());
    }

    // --- Auto-detect span ---

    #[test]
    fn auto_detect_span_produces_reasonable_bucket_count() {
        // 1 hour range
        let range = TimeDelta::hours(1);
        let span = auto_detect_span(range);
        let buckets = range.num_seconds() / span.num_seconds();
        assert!(
            (1..=50).contains(&buckets),
            "expected 1-50 buckets, got {buckets} with span={span}"
        );

        // 24 hour range
        let range = TimeDelta::hours(24);
        let span = auto_detect_span(range);
        let buckets = range.num_seconds() / span.num_seconds();
        assert!(
            (1..=50).contains(&buckets),
            "expected 1-50 buckets, got {buckets} with span={span}"
        );

        // 5 minute range
        let range = TimeDelta::minutes(5);
        let span = auto_detect_span(range);
        let buckets = range.num_seconds() / span.num_seconds();
        assert!(
            (1..=50).contains(&buckets),
            "expected 1-50 buckets, got {buckets} with span={span}"
        );
    }

    // --- Time bucketing ---

    #[test]
    fn entries_assigned_to_correct_buckets() {
        let store = build_store(vec![
            make_entry_at(ts(10, 0, 0), Level::Info, &[]),
            make_entry_at(ts(10, 0, 30), Level::Info, &[]),
            make_entry_at(ts(10, 1, 0), Level::Info, &[]),
            make_entry_at(ts(10, 1, 30), Level::Info, &[]),
            make_entry_at(ts(10, 2, 0), Level::Info, &[]),
        ]);

        let stage = TimechartStage::parse("span=1m count").unwrap();
        let ids: Vec<usize> = (0..5).collect();
        let result = stage.apply(StageInput::EntryIds(ids), &store).unwrap();

        match result {
            StageOutput::Table(table) => {
                assert_eq!(table.num_cols(), 2); // time, count
                assert_eq!(table.num_rows(), 3); // 3 buckets: 10:00, 10:01, 10:02

                // Bucket 10:00:00 should have 2 entries (10:00:00, 10:00:30)
                assert_eq!(table.rows[0][1], Value::Integer(2));
                // Bucket 10:01:00 should have 2 entries (10:01:00, 10:01:30)
                assert_eq!(table.rows[1][1], Value::Integer(2));
                // Bucket 10:02:00 should have 1 entry (10:02:00)
                assert_eq!(table.rows[2][1], Value::Integer(1));
            }
            _ => panic!("expected table output"),
        }
    }

    // --- Split-by ---

    #[test]
    fn split_by_produces_multiple_columns() {
        let store = build_store(vec![
            make_entry_at(ts(10, 0, 0), Level::Info, &[]),
            make_entry_at(ts(10, 0, 30), Level::Warn, &[]),
            make_entry_at(ts(10, 1, 0), Level::Info, &[]),
            make_entry_at(ts(10, 1, 30), Level::Error, &[]),
        ]);

        let stage = TimechartStage::parse("span=1m count by level").unwrap();
        let ids: Vec<usize> = (0..4).collect();
        let result = stage.apply(StageInput::EntryIds(ids), &store).unwrap();

        match result {
            StageOutput::Table(table) => {
                // Columns: time, INFO, WARN, ERROR
                assert_eq!(table.num_cols(), 4);
                assert_eq!(table.columns[0].name, "time");
                // Column names are the split values (in insertion order)
                assert!(table.columns.iter().any(|c| c.name == "INFO"));
                assert!(table.columns.iter().any(|c| c.name == "WARN"));
                assert!(table.columns.iter().any(|c| c.name == "ERROR"));

                // Should have 2 time buckets
                assert_eq!(table.num_rows(), 2);
            }
            _ => panic!("expected table output"),
        }
    }

    // --- Entries without timestamps are skipped ---

    #[test]
    fn entries_without_timestamps_are_skipped() {
        let store = build_store(vec![
            make_entry_at(ts(10, 0, 0), Level::Info, &[]),
            make_entry_no_ts(Level::Warn),
            make_entry_at(ts(10, 1, 0), Level::Info, &[]),
            make_entry_no_ts(Level::Error),
        ]);

        let stage = TimechartStage::parse("span=1m count").unwrap();
        let ids: Vec<usize> = (0..4).collect();
        let result = stage.apply(StageInput::EntryIds(ids), &store).unwrap();

        match result {
            StageOutput::Table(table) => {
                // Only 2 entries have timestamps, yielding 2 buckets
                assert_eq!(table.num_rows(), 2);
                // Each bucket has exactly 1 entry
                assert_eq!(table.rows[0][1], Value::Integer(1));
                assert_eq!(table.rows[1][1], Value::Integer(1));
            }
            _ => panic!("expected table output"),
        }
    }

    #[test]
    fn all_entries_without_timestamps_gives_empty_table() {
        let store = build_store(vec![
            make_entry_no_ts(Level::Info),
            make_entry_no_ts(Level::Warn),
        ]);

        let stage = TimechartStage::parse("count").unwrap();
        let ids: Vec<usize> = (0..2).collect();
        let result = stage.apply(StageInput::EntryIds(ids), &store).unwrap();

        match result {
            StageOutput::Table(table) => {
                assert_eq!(table.num_rows(), 0);
            }
            _ => panic!("expected table output"),
        }
    }

    #[test]
    fn table_input_returns_error() {
        let stage = TimechartStage::parse("count").unwrap();
        let table = AggregateTable::new(vec![]);
        let store = VecStore::new();
        let result = stage.apply(StageInput::Table(table), &store);
        assert!(result.is_err());
    }

    #[test]
    fn description_format() {
        let stage = TimechartStage::parse("span=5m count by level").unwrap();
        assert_eq!(stage.description(), "timechart span=5m count by level");

        let stage = TimechartStage::parse("avg(duration)").unwrap();
        assert_eq!(stage.description(), "timechart avg(duration)");
    }

    #[test]
    fn duration_parsing() {
        assert_eq!(parse_duration("1s").unwrap().num_seconds(), 1);
        assert_eq!(parse_duration("5m").unwrap().num_seconds(), 300);
        assert_eq!(parse_duration("2h").unwrap().num_seconds(), 7200);

        assert!(parse_duration("0s").is_err());
        assert!(parse_duration("-1m").is_err());
        assert!(parse_duration("5d").is_err());
        assert!(parse_duration("").is_err());
    }
}
