pub mod field;
pub mod level;
pub mod predicate;
pub mod search;
pub mod span_filter;
pub mod target;
pub mod where_expr;

use crate::model::entry::LogEntry;

use predicate::FilterPredicate;

/// A pipeline of filter predicates ANDed together.
///
/// An entry must match every predicate in the pipeline to pass through.
/// An empty pipeline matches everything.
pub struct FilterPipeline {
    predicates: Vec<Box<dyn FilterPredicate>>,
}

impl FilterPipeline {
    pub fn new() -> Self {
        Self {
            predicates: Vec::new(),
        }
    }

    /// Returns true if the entry matches all predicates (logical AND).
    pub fn matches(&self, entry: &LogEntry) -> bool {
        self.predicates.iter().all(|p| p.matches(entry))
    }

    /// Add a predicate to the pipeline.
    pub fn add(&mut self, predicate: Box<dyn FilterPredicate>) {
        self.predicates.push(predicate);
    }

    /// Remove all predicates.
    pub fn clear(&mut self) {
        self.predicates.clear();
    }

    /// Returns true if the pipeline has no predicates (matches everything).
    pub fn is_empty(&self) -> bool {
        self.predicates.is_empty()
    }

    /// Collect descriptions from all predicates, for display in a status bar.
    pub fn descriptions(&self) -> Vec<String> {
        self.predicates.iter().map(|p| p.description()).collect()
    }
}

impl Default for FilterPipeline {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use crate::model::entry::FieldMap;

    use crate::model::entry::Level;
    use crate::parse;

    use super::level::LevelFilter;
    use super::search::SearchFilter;
    use super::target::TargetFilter;
    use super::*;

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

    #[test]
    fn empty_pipeline_matches_everything() {
        let pipeline = FilterPipeline::new();
        assert!(pipeline.is_empty());
        assert!(pipeline.matches(&make_entry(Level::Error, "t", "anything")));
    }

    #[test]
    fn single_predicate_pipeline() {
        let mut pipeline = FilterPipeline::new();
        let mut lf = LevelFilter::all();
        lf.toggle(Level::Trace);
        pipeline.add(Box::new(lf));

        assert!(!pipeline.matches(&make_entry(Level::Trace, "t", "msg")));
        assert!(pipeline.matches(&make_entry(Level::Info, "t", "msg")));
    }

    #[test]
    fn multiple_predicates_are_anded() {
        let mut pipeline = FilterPipeline::new();

        // Only WARN and ERROR
        let mut lf = LevelFilter::none();
        lf.toggle(Level::Warn);
        lf.toggle(Level::Error);
        pipeline.add(Box::new(lf));

        // Target must start with "my_crate::"
        pipeline.add(Box::new(TargetFilter::include("my_crate::*")));

        // WARN + matching target => pass
        assert!(pipeline.matches(&make_entry(Level::Warn, "my_crate::foo", "msg")));
        // ERROR + matching target => pass
        assert!(pipeline.matches(&make_entry(Level::Error, "my_crate::bar", "msg")));
        // INFO + matching target => fail (level)
        assert!(!pipeline.matches(&make_entry(Level::Info, "my_crate::foo", "msg")));
        // WARN + wrong target => fail (target)
        assert!(!pipeline.matches(&make_entry(Level::Warn, "other::foo", "msg")));
    }

    #[test]
    fn clear_resets_pipeline() {
        let mut pipeline = FilterPipeline::new();
        pipeline.add(Box::new(LevelFilter::none()));
        assert!(!pipeline.is_empty());

        pipeline.clear();
        assert!(pipeline.is_empty());
        assert!(pipeline.matches(&make_entry(Level::Error, "t", "msg")));
    }

    #[test]
    fn descriptions_collects_all() {
        let mut pipeline = FilterPipeline::new();
        pipeline.add(Box::new(LevelFilter::all()));
        pipeline.add(Box::new(TargetFilter::include("foo::*")));
        pipeline.add(Box::new(SearchFilter::text("bar", false)));

        let descs = pipeline.descriptions();
        assert_eq!(descs.len(), 3);
        assert!(descs[0].starts_with("level:"));
        assert!(descs[1].starts_with("target~"));
        assert!(descs[2].starts_with("search:"));
    }

    // Integration test: parse fixture files and verify filter counts.
    fn parse_fixture(path: &str) -> Vec<LogEntry> {
        let content = std::fs::read_to_string(path).expect("fixture file should exist");
        let lines: Vec<&str> = content.lines().collect();
        let format =
            parse::detect_format(&lines[..5.min(lines.len())]).expect("should detect format");
        let mut parser = parse::create_parser(format);
        let mut entries: Vec<LogEntry> = lines.iter().flat_map(|l| parser.feed_line(l)).collect();
        if let Some(e) = parser.flush() {
            entries.push(e);
        }
        entries
    }

    #[test]
    fn integration_json_level_filter() {
        let entries = parse_fixture("tests/fixtures/json.log");
        assert_eq!(entries.len(), 12);

        // Only TRACE entries
        let mut lf = LevelFilter::none();
        lf.toggle(Level::Trace);
        let count = entries.iter().filter(|e| lf.matches(e)).count();
        assert_eq!(count, 5, "expected 5 TRACE entries in json fixture");
    }

    #[test]
    fn integration_json_target_filter() {
        let entries = parse_fixture("tests/fixtures/json.log");

        let tf = TargetFilter::include("fmt_json::*");
        let count = entries.iter().filter(|e| tf.matches(e)).count();
        assert_eq!(count, 10, "expected 10 entries with target fmt_json::*");

        let tf_exclude = TargetFilter::exclude("fmt_json::*");
        let count_excluded = entries.iter().filter(|e| tf_exclude.matches(e)).count();
        assert_eq!(
            count_excluded, 2,
            "expected 2 entries not matching fmt_json::*"
        );
    }

    #[test]
    fn integration_json_search_filter() {
        let entries = parse_fixture("tests/fixtures/json.log");

        let sf = SearchFilter::text("yak", false);
        let count = entries.iter().filter(|e| sf.matches(e)).count();
        assert_eq!(count, 12, "expected all 12 entries mentioning 'yak'");

        let sf_regex = SearchFilter::regex(r"^preparing").unwrap();
        let count_regex = entries.iter().filter(|e| sf_regex.matches(e)).count();
        assert_eq!(count_regex, 1, "expected 1 entry starting with 'preparing'");
    }

    #[test]
    fn integration_full_combined_pipeline() {
        let entries = parse_fixture("tests/fixtures/full.log");
        assert_eq!(entries.len(), 12);

        let mut pipeline = FilterPipeline::new();

        // Only DEBUG level
        let mut lf = LevelFilter::none();
        lf.toggle(Level::Debug);
        pipeline.add(Box::new(lf));

        // Target must be in yak_shave
        pipeline.add(Box::new(TargetFilter::include("*::yak_shave")));

        let count = entries.iter().filter(|e| pipeline.matches(e)).count();
        assert_eq!(
            count, 3,
            "expected 3 DEBUG yak_shave entries in full fixture"
        );
    }
}
