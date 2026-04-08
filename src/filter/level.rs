use crate::model::entry::{Level, LogEntry};

use super::predicate::FilterPredicate;

/// Bitflag-based filter that enables/disables individual log levels.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LevelFilter {
    bits: u8,
}

impl LevelFilter {
    /// All levels enabled.
    pub fn all() -> Self {
        Self {
            bits: Level::Trace.as_bit()
                | Level::Debug.as_bit()
                | Level::Info.as_bit()
                | Level::Warn.as_bit()
                | Level::Error.as_bit(),
        }
    }

    /// No levels enabled.
    pub fn none() -> Self {
        Self { bits: 0 }
    }

    /// Toggle a level on or off.
    pub fn toggle(&mut self, level: Level) {
        self.bits ^= level.as_bit();
    }

    /// Check whether a given level is currently enabled.
    pub fn is_enabled(&self, level: Level) -> bool {
        self.bits & level.as_bit() != 0
    }

    /// Returns true if all levels are enabled.
    pub fn is_all(&self) -> bool {
        *self == Self::all()
    }
}

impl FilterPredicate for LevelFilter {
    fn matches(&self, entry: &LogEntry) -> bool {
        self.is_enabled(entry.level)
    }

    fn description(&self) -> String {
        let levels: Vec<&str> = [
            Level::Trace,
            Level::Debug,
            Level::Info,
            Level::Warn,
            Level::Error,
        ]
        .iter()
        .filter(|l| self.is_enabled(**l))
        .map(|l| match l {
            Level::Trace => "TRACE",
            Level::Debug => "DEBUG",
            Level::Info => "INFO",
            Level::Warn => "WARN",
            Level::Error => "ERROR",
        })
        .collect();
        format!("level: {}", levels.join("|"))
    }
}

#[cfg(test)]
mod tests {
    use crate::model::entry::FieldMap;

    use rstest::rstest;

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
    fn all_enables_every_level() {
        let f = LevelFilter::all();
        for level in [
            Level::Trace,
            Level::Debug,
            Level::Info,
            Level::Warn,
            Level::Error,
        ] {
            assert!(f.is_enabled(level), "expected {level} to be enabled");
        }
    }

    #[test]
    fn none_disables_every_level() {
        let f = LevelFilter::none();
        for level in [
            Level::Trace,
            Level::Debug,
            Level::Info,
            Level::Warn,
            Level::Error,
        ] {
            assert!(!f.is_enabled(level), "expected {level} to be disabled");
        }
    }

    #[rstest]
    #[case(Level::Trace)]
    #[case(Level::Debug)]
    #[case(Level::Info)]
    #[case(Level::Warn)]
    #[case(Level::Error)]
    fn toggle_flips_level(#[case] level: Level) {
        let mut f = LevelFilter::all();
        f.toggle(level);
        assert!(!f.is_enabled(level));
        f.toggle(level);
        assert!(f.is_enabled(level));
    }

    #[test]
    fn matches_respects_enabled_levels() {
        let mut f = LevelFilter::all();
        f.toggle(Level::Trace);
        f.toggle(Level::Debug);

        assert!(!f.matches(&make_entry(Level::Trace, "t", "msg")));
        assert!(!f.matches(&make_entry(Level::Debug, "t", "msg")));
        assert!(f.matches(&make_entry(Level::Info, "t", "msg")));
        assert!(f.matches(&make_entry(Level::Warn, "t", "msg")));
        assert!(f.matches(&make_entry(Level::Error, "t", "msg")));
    }

    #[test]
    fn description_shows_enabled_levels() {
        let mut f = LevelFilter::none();
        f.toggle(Level::Warn);
        f.toggle(Level::Error);
        assert_eq!(f.description(), "level: WARN|ERROR");
    }
}
