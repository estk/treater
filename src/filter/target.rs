use crate::model::entry::LogEntry;

use super::predicate::FilterPredicate;

/// Whether the pattern includes or excludes matching targets.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Mode {
    Include,
    Exclude,
}

/// Glob-like filter on the log entry's target string.
///
/// Supports `*` as a wildcard that matches any sequence of characters
/// (including path separators like `::`). The pattern is pre-split at
/// construction time to avoid per-match allocation.
#[derive(Debug, Clone)]
pub struct TargetFilter {
    pattern: String,
    /// Pre-split pattern segments for glob matching.
    parts: Vec<String>,
    mode: Mode,
}

impl TargetFilter {
    /// Create a filter that includes entries whose target matches the pattern.
    pub fn include(pattern: &str) -> Self {
        let parts: Vec<String> = pattern.split('*').map(|s| s.to_string()).collect();
        Self {
            pattern: pattern.to_string(),
            parts,
            mode: Mode::Include,
        }
    }

    /// Create a filter that excludes entries whose target matches the pattern.
    pub fn exclude(pattern: &str) -> Self {
        let parts: Vec<String> = pattern.split('*').map(|s| s.to_string()).collect();
        Self {
            pattern: pattern.to_string(),
            parts,
            mode: Mode::Exclude,
        }
    }

    /// Check whether the given target string matches this filter's glob pattern.
    pub(crate) fn pattern_matches(&self, target: &str) -> bool {
        // No wildcards — exact match required.
        if self.parts.len() == 1 {
            return self.pattern == target;
        }

        let mut pos = 0;

        for (i, part) in self.parts.iter().enumerate() {
            if part.is_empty() {
                continue;
            }
            if i == 0 {
                if !target.starts_with(part.as_str()) {
                    return false;
                }
                pos = part.len();
            } else if i == self.parts.len() - 1 {
                if !target[pos..].ends_with(part.as_str()) {
                    return false;
                }
                pos = target.len();
            } else {
                match target[pos..].find(part.as_str()) {
                    Some(offset) => pos += offset + part.len(),
                    None => return false,
                }
            }
        }

        true
    }
}

impl FilterPredicate for TargetFilter {
    fn matches(&self, entry: &LogEntry) -> bool {
        let matched = self.pattern_matches(&entry.target);
        match self.mode {
            Mode::Include => matched,
            Mode::Exclude => !matched,
        }
    }

    fn description(&self) -> String {
        let prefix = match self.mode {
            Mode::Include => "target~",
            Mode::Exclude => "target!~",
        };
        format!("{prefix}{}", self.pattern)
    }
}

#[cfg(test)]
mod tests {
    use crate::model::entry::FieldMap;

    use rstest::rstest;

    use crate::model::entry::Level;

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

    #[rstest]
    #[case("my_crate::*", "my_crate::foo", true)]
    #[case("my_crate::*", "my_crate::foo::bar", true)]
    #[case("my_crate::*", "my_crate::", true)]
    #[case("my_crate::*", "other_crate::foo", false)]
    #[case("*::yak_shave", "fmt::yak_shave", true)]
    #[case("*::yak_shave", "fmt_json::yak_shave", true)]
    #[case("*::yak_shave", "yak_shave", false)] // no `::` prefix
    #[case("*", "anything", true)]
    #[case("exact_match", "exact_match", true)]
    #[case("exact_match", "exact_match_not", false)]
    #[case("*foo*", "xfoox", true)]
    #[case("*foo*", "foo", true)]
    #[case("a*b*c", "abc", true)]
    #[case("a*b*c", "aXXbYYc", true)]
    #[case("a*b*c", "aXXc", false)]
    fn glob_matching(#[case] pattern: &str, #[case] text: &str, #[case] expected: bool) {
        let filter = TargetFilter::include(pattern);
        assert_eq!(
            filter.pattern_matches(text),
            expected,
            "glob_match({pattern:?}, {text:?})"
        );
    }

    #[test]
    fn include_filter_matches() {
        let f = TargetFilter::include("fmt_json::*");
        assert!(f.matches(&make_entry(Level::Info, "fmt_json::yak_shave", "msg")));
        assert!(!f.matches(&make_entry(Level::Info, "fmt", "msg")));
    }

    #[test]
    fn exclude_filter_rejects() {
        let f = TargetFilter::exclude("fmt_json::*");
        assert!(!f.matches(&make_entry(Level::Info, "fmt_json::yak_shave", "msg")));
        assert!(f.matches(&make_entry(Level::Info, "fmt", "msg")));
    }

    #[test]
    fn description_include() {
        let f = TargetFilter::include("my_crate::*");
        assert_eq!(f.description(), "target~my_crate::*");
    }

    #[test]
    fn description_exclude() {
        let f = TargetFilter::exclude("my_crate::*");
        assert_eq!(f.description(), "target!~my_crate::*");
    }
}
