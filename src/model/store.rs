use super::entry::LogEntry;

pub type EntryId = usize;

pub trait LogStore: Send {
    fn push(&mut self, entry: LogEntry);
    fn get(&self, id: EntryId) -> Option<&LogEntry>;
    fn len(&self) -> usize;
    fn is_empty(&self) -> bool;
    fn last_id(&self) -> Option<EntryId>;
}

/// Simple in-memory log store backed by a Vec.
pub struct VecStore {
    entries: Vec<LogEntry>,
}

impl VecStore {
    pub fn new() -> Self {
        Self {
            entries: Vec::new(),
        }
    }

    pub fn iter(&self) -> impl Iterator<Item = (EntryId, &LogEntry)> {
        self.entries.iter().enumerate()
    }

    pub fn get_mut(&mut self, id: EntryId) -> Option<&mut LogEntry> {
        self.entries.get_mut(id)
    }

    pub fn range(
        &self,
        start: EntryId,
        end: EntryId,
    ) -> impl Iterator<Item = (EntryId, &LogEntry)> {
        let end = end.min(self.entries.len());
        let start = start.min(end);
        self.entries[start..end]
            .iter()
            .enumerate()
            .map(move |(i, e)| (start + i, e))
    }
}

impl Default for VecStore {
    fn default() -> Self {
        Self::new()
    }
}

impl LogStore for VecStore {
    fn push(&mut self, entry: LogEntry) {
        self.entries.push(entry);
    }

    fn get(&self, id: EntryId) -> Option<&LogEntry> {
        self.entries.get(id)
    }

    fn len(&self) -> usize {
        self.entries.len()
    }

    fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    fn last_id(&self) -> Option<EntryId> {
        if self.entries.is_empty() {
            None
        } else {
            Some(self.entries.len() - 1)
        }
    }
}

#[cfg(test)]
mod tests {
    use crate::model::entry::FieldMap;

    use super::*;
    use crate::model::entry::Level;

    fn make_entry(msg: &str) -> LogEntry {
        LogEntry {
            timestamp: None,
            level: Level::Info,
            target: String::new(),
            message: msg.to_string(),
            fields: FieldMap::new(),
            spans: Vec::new(),
            source_location: None,
            raw: msg.to_string(),
        }
    }

    #[test]
    fn push_and_get() {
        let mut store = VecStore::new();
        store.push(make_entry("hello"));
        store.push(make_entry("world"));

        assert_eq!(store.len(), 2);
        assert_eq!(store.get(0).unwrap().message, "hello");
        assert_eq!(store.get(1).unwrap().message, "world");
        assert!(store.get(2).is_none());
        assert_eq!(store.last_id(), Some(1));
    }

    #[test]
    fn empty_store() {
        let store = VecStore::new();
        assert!(store.is_empty());
        assert_eq!(store.len(), 0);
        assert_eq!(store.last_id(), None);
    }

    #[test]
    fn range_iteration() {
        let mut store = VecStore::new();
        for i in 0..5 {
            store.push(make_entry(&format!("msg {i}")));
        }

        let entries: Vec<_> = store.range(1, 4).collect();
        assert_eq!(entries.len(), 3);
        assert_eq!(entries[0].0, 1);
        assert_eq!(entries[0].1.message, "msg 1");
        assert_eq!(entries[2].0, 3);
        assert_eq!(entries[2].1.message, "msg 3");
    }
}
