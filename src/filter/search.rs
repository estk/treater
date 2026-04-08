use regex::Regex;

use crate::model::entry::LogEntry;

use super::predicate::FilterPredicate;

/// Filter that searches the message field via substring or regex.
#[derive(Debug, Clone)]
pub struct SearchFilter {
    kind: SearchKind,
}

#[derive(Debug, Clone)]
enum SearchKind {
    Text {
        needle: String,
        /// Lowercased needle for case-insensitive search.
        needle_lower: Option<String>,
        case_sensitive: bool,
    },
    Regex {
        pattern_str: String,
        regex: Regex,
    },
}

impl SearchFilter {
    /// Create a text substring search filter.
    pub fn text(needle: &str, case_sensitive: bool) -> Self {
        let needle_lower = if case_sensitive {
            None
        } else {
            Some(needle.to_lowercase())
        };
        Self {
            kind: SearchKind::Text {
                needle: needle.to_string(),
                needle_lower,
                case_sensitive,
            },
        }
    }

    /// Create a regex search filter.
    pub fn regex(pattern: &str) -> Result<Self, regex::Error> {
        let regex = Regex::new(pattern)?;
        Ok(Self {
            kind: SearchKind::Regex {
                pattern_str: pattern.to_string(),
                regex,
            },
        })
    }
}

impl FilterPredicate for SearchFilter {
    fn matches(&self, entry: &LogEntry) -> bool {
        match &self.kind {
            SearchKind::Text {
                needle,
                needle_lower,
                case_sensitive,
            } => {
                if *case_sensitive {
                    entry.message.contains(needle.as_str())
                } else {
                    let lower = entry.message.to_lowercase();
                    lower.contains(needle_lower.as_deref().unwrap_or(needle))
                }
            }
            SearchKind::Regex { regex, .. } => regex.is_match(&entry.message),
        }
    }

    fn description(&self) -> String {
        match &self.kind {
            SearchKind::Text {
                needle,
                case_sensitive,
                ..
            } => {
                let flag = if *case_sensitive { "" } else { " (i)" };
                format!("search: \"{needle}\"{flag}")
            }
            SearchKind::Regex { pattern_str, .. } => {
                format!("search: /{pattern_str}/")
            }
        }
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
    #[case("yak", true, "shave a yak", true)]
    #[case("yak", true, "SHAVE A YAK", false)]
    #[case("yak", false, "SHAVE A YAK", true)]
    #[case("yak", false, "shave a yak", true)]
    #[case("missing", true, "shave a yak", false)]
    fn text_search(
        #[case] needle: &str,
        #[case] case_sensitive: bool,
        #[case] message: &str,
        #[case] expected: bool,
    ) {
        let f = SearchFilter::text(needle, case_sensitive);
        let entry = make_entry(Level::Info, "t", message);
        assert_eq!(f.matches(&entry), expected);
    }

    #[rstest]
    #[case(r"yak.*successfully", "yak shaved successfully", true)]
    #[case(r"yak.*successfully", "yak was not done", false)]
    #[case(r"^hello", "hello! I'm gonna shave a yak", true)]
    #[case(r"^hello", "say hello", false)]
    fn regex_search(#[case] pattern: &str, #[case] message: &str, #[case] expected: bool) {
        let f = SearchFilter::regex(pattern).unwrap();
        let entry = make_entry(Level::Info, "t", message);
        assert_eq!(f.matches(&entry), expected);
    }

    #[test]
    fn regex_invalid_pattern_returns_error() {
        assert!(SearchFilter::regex(r"(unclosed").is_err());
    }

    #[test]
    fn description_text_case_sensitive() {
        let f = SearchFilter::text("yak", true);
        assert_eq!(f.description(), "search: \"yak\"");
    }

    #[test]
    fn description_text_case_insensitive() {
        let f = SearchFilter::text("yak", false);
        assert_eq!(f.description(), "search: \"yak\" (i)");
    }

    #[test]
    fn description_regex() {
        let f = SearchFilter::regex(r"yak\d+").unwrap();
        assert_eq!(f.description(), r"search: /yak\d+/");
    }
}
