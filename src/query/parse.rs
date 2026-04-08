/// Parse a pipe-delimited query string into stage keywords and their arguments.
///
/// Example: `"where level == ERROR | stats count by target | sort -count"`
/// produces: `[("where", "level == ERROR"), ("stats", "count by target"), ("sort", "-count")]`
pub fn split_pipeline(input: &str) -> Vec<(&str, &str)> {
    input
        .split('|')
        .filter_map(|segment| {
            let trimmed = segment.trim();
            if trimmed.is_empty() {
                return None;
            }
            // Split into keyword and rest
            match trimmed.split_once(char::is_whitespace) {
                Some((keyword, rest)) => Some((keyword, rest.trim())),
                None => Some((trimmed, "")),
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn single_stage() {
        let result = split_pipeline("stats count by level");
        assert_eq!(result, vec![("stats", "count by level")]);
    }

    #[test]
    fn multiple_stages() {
        let result = split_pipeline("where level == ERROR | stats count by target | sort -count");
        assert_eq!(
            result,
            vec![
                ("where", "level == ERROR"),
                ("stats", "count by target"),
                ("sort", "-count"),
            ]
        );
    }

    #[test]
    fn empty_input() {
        let result = split_pipeline("");
        assert!(result.is_empty());
    }

    #[test]
    fn keyword_only_stage() {
        let result = split_pipeline("count");
        assert_eq!(result, vec![("count", "")]);
    }

    #[test]
    fn extra_whitespace() {
        let result = split_pipeline("  stats  count  |  sort -name  ");
        assert_eq!(result, vec![("stats", "count"), ("sort", "-name")]);
    }
}
