use crate::model::store::VecStore;

/// Keywords available after a `|` (pipeline stage names).
const STAGE_KEYWORDS: &[&str] = &[
    "where",
    "stats",
    "sort",
    "dedup",
    "top",
    "rare",
    "timechart",
    "rex",
];

/// Aggregate function names (used after `stats` or `timechart`).
const STATS_FUNCTIONS: &[&str] = &["count", "avg", "sum", "min", "max", "dc", "by"];

/// Boolean / filter keywords.
const FILTER_KEYWORDS: &[&str] = &[
    "AND", "OR", "NOT", "contains", "IN", "level", "target", "message",
];

/// Level names.
const LEVEL_NAMES: &[&str] = &["TRACE", "DEBUG", "INFO", "WARN", "ERROR"];

/// Compute completion candidates for the given query input and cursor position.
///
/// Returns a list of candidate strings that could replace the partial word
/// at the cursor, sorted by relevance to the context.
pub fn completions(input: &str, cursor: usize, store: &VecStore) -> Vec<String> {
    let before = &input[..cursor.min(input.len())];

    // Extract the partial word being typed (alphanumeric chars before cursor)
    let prefix_start = before
        .rfind(|c: char| !c.is_alphanumeric() && c != '_')
        .map(|i| i + 1)
        .unwrap_or(0);
    let prefix = &before[prefix_start..];

    if prefix.is_empty() {
        return Vec::new();
    }

    let context = determine_context(before, prefix_start);
    let mut candidates: Vec<String> = Vec::new();

    match context {
        Context::AfterPipe => {
            add_matching(STAGE_KEYWORDS, prefix, &mut candidates);
        }
        Context::AfterStats | Context::AfterTimechart => {
            add_matching(STATS_FUNCTIONS, prefix, &mut candidates);
            add_field_names(store, prefix, &mut candidates);
        }
        Context::AfterStageKeyword => {
            add_field_names(store, prefix, &mut candidates);
            add_matching(FILTER_KEYWORDS, prefix, &mut candidates);
        }
        Context::AfterLevel => {
            add_matching(LEVEL_NAMES, prefix, &mut candidates);
            add_matching(&["IN"], prefix, &mut candidates);
        }
        Context::FilterSection => {
            add_matching(FILTER_KEYWORDS, prefix, &mut candidates);
            add_matching(LEVEL_NAMES, prefix, &mut candidates);
            add_field_names(store, prefix, &mut candidates);
        }
    }

    candidates.dedup();
    candidates
}

/// Return the byte offset where the prefix starts in the input.
pub fn prefix_start(input: &str, cursor: usize) -> usize {
    let before = &input[..cursor.min(input.len())];
    before
        .rfind(|c: char| !c.is_alphanumeric() && c != '_')
        .map(|i| i + 1)
        .unwrap_or(0)
}

#[derive(Debug)]
enum Context {
    AfterPipe,
    AfterStats,
    AfterTimechart,
    AfterStageKeyword,
    AfterLevel,
    FilterSection,
}

fn determine_context(before_prefix: &str, prefix_start: usize) -> Context {
    let before = before_prefix[..prefix_start].trim_end();

    // Check if we're right after a `|`
    if before.ends_with('|') {
        return Context::AfterPipe;
    }

    // Find the last `|` to determine if we're in a pipeline stage
    if let Some(pipe_pos) = before.rfind('|') {
        let after_pipe = before[pipe_pos + 1..].trim();
        let first_word = after_pipe.split_whitespace().next().unwrap_or("");
        return match first_word {
            "stats" => Context::AfterStats,
            "timechart" => Context::AfterTimechart,
            "sort" | "dedup" | "top" | "rare" | "where" | "rex" => Context::AfterStageKeyword,
            _ => Context::AfterPipe,
        };
    }

    // We're in the filter section (before any |)
    // Check if the word before our prefix is "level"
    let last_word = before.split_whitespace().next_back().unwrap_or("");
    if last_word.eq_ignore_ascii_case("level") {
        return Context::AfterLevel;
    }

    Context::FilterSection
}

fn add_matching(keywords: &[&str], prefix: &str, out: &mut Vec<String>) {
    let prefix_lower = prefix.to_lowercase();
    for kw in keywords {
        if kw.to_lowercase().starts_with(&prefix_lower) && kw.len() > prefix.len() {
            out.push(kw.to_string());
        }
    }
}

fn add_field_names(store: &VecStore, prefix: &str, out: &mut Vec<String>) {
    let prefix_lower = prefix.to_lowercase();
    let mut seen = std::collections::HashSet::new();

    // Sample up to 200 entries to discover field names
    for (_, entry) in store.iter().take(200) {
        for (key, _) in entry.fields.iter() {
            if key.to_lowercase().starts_with(&prefix_lower)
                && key.len() > prefix.len()
                && seen.insert(key.clone())
            {
                out.push(key.clone());
            }
        }
        for span in &entry.spans {
            for (key, _) in span.fields.iter() {
                if key.to_lowercase().starts_with(&prefix_lower)
                    && key.len() > prefix.len()
                    && seen.insert(key.clone())
                {
                    out.push(key.clone());
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn completes_stage_after_pipe() {
        let store = VecStore::new();
        let candidates = completions("| st", 4, &store);
        assert!(
            candidates.contains(&"stats".to_string()),
            "expected 'stats' in {candidates:?}"
        );
        // "sort" starts with "so", not "st"
        let candidates = completions("| so", 4, &store);
        assert!(
            candidates.contains(&"sort".to_string()),
            "expected 'sort' in {candidates:?}"
        );
    }

    #[test]
    fn completes_stats_functions() {
        let store = VecStore::new();
        let candidates = completions("| stats co", 10, &store);
        assert!(candidates.contains(&"count".to_string()));
    }

    #[test]
    fn completes_filter_keywords() {
        let store = VecStore::new();
        let candidates = completions("level == ERROR AN", 17, &store);
        assert!(candidates.contains(&"AND".to_string()));
    }

    #[test]
    fn completes_level_names() {
        let store = VecStore::new();
        let candidates = completions("level IN (WA", 12, &store);
        assert!(candidates.contains(&"WARN".to_string()));
    }

    #[test]
    fn empty_prefix_returns_nothing() {
        let store = VecStore::new();
        let candidates = completions("| ", 2, &store);
        assert!(candidates.is_empty());
    }
}
