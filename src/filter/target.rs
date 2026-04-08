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
/// (including path separators like `::`).
#[derive(Debug, Clone)]
pub struct TargetFilter {
    pattern: String,
    mode: Mode,
}

impl TargetFilter {
    /// Create a filter that includes entries whose target matches the pattern.
    pub fn include(pattern: &str) -> Self {
        Self {
            pattern: pattern.to_string(),
            mode: Mode::Include,
        }
    }

    /// Create a filter that excludes entries whose target matches the pattern.
    pub fn exclude(pattern: &str) -> Self {
        Self {
            pattern: pattern.to_string(),
            mode: Mode::Exclude,
        }
    }

    /// Check whether the given target string matches this filter's glob pattern.
    fn pattern_matches(&self, target: &str) -> bool {
        glob_match(&self.pattern, target)
    }
}

/// Simple glob matching that supports `*` wildcards.
///
/// Each `*` matches zero or more arbitrary characters. The match must cover the
/// entire input string (not just a prefix/substring).
fn glob_match(pattern: &str, text: &str) -> bool {
    let parts: Vec<&str> = pattern.split('*').collect();

    // No wildcards — exact match required.
    if parts.len() == 1 {
        return pattern == text;
    }

    let mut pos = 0;

    for (i, part) in parts.iter().enumerate() {
        if part.is_empty() {
            continue;
        }
        if i == 0 {
            // First segment must match at the start.
            if !text.starts_with(part) {
                return false;
            }
            pos = part.len();
        } else if i == parts.len() - 1 {
            // Last segment must match at the end.
            if !text[pos..].ends_with(part) {
                return false;
            }
            pos = text.len();
        } else {
            // Interior segment: find next occurrence after current position.
            match text[pos..].find(part) {
                Some(offset) => pos += offset + part.len(),
                None => return false,
            }
        }
    }

    true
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
    use std::collections::BTreeMap;

    use rstest::rstest;

    use crate::model::entry::Level;

    use super::*;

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
        assert_eq!(
            glob_match(pattern, text),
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
