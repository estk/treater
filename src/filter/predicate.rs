use crate::model::entry::LogEntry;

/// A predicate that can be applied to a log entry to determine if it should be shown.
pub trait FilterPredicate: Send + Sync {
    fn matches(&self, entry: &LogEntry) -> bool;
    fn description(&self) -> String;
}
