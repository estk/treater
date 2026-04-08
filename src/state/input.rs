use crate::source::browser::FileBrowserState;

#[derive(Debug)]
pub enum InputMode {
    Normal,
    Search { input: String, cursor: usize },
    Command { input: String, cursor: usize },
    FileBrowser(FileBrowserState),
    Help,
}

impl InputMode {
    pub fn is_normal(&self) -> bool {
        matches!(self, InputMode::Normal)
    }

    /// Insert a character at the cursor position in the active input buffer.
    pub fn insert_char(&mut self, ch: char) {
        match self {
            InputMode::Search { input, cursor } | InputMode::Command { input, cursor } => {
                input.insert(*cursor, ch);
                *cursor += ch.len_utf8();
            }
            InputMode::Normal | InputMode::FileBrowser(_) | InputMode::Help => {}
        }
    }

    /// Delete the character before the cursor (backspace).
    pub fn delete_char(&mut self) {
        match self {
            InputMode::Search { input, cursor } | InputMode::Command { input, cursor } => {
                if *cursor > 0 {
                    // Find the previous char boundary
                    let prev = input[..*cursor]
                        .char_indices()
                        .next_back()
                        .map(|(i, _)| i)
                        .unwrap_or(0);
                    input.remove(prev);
                    *cursor = prev;
                }
            }
            InputMode::Normal | InputMode::FileBrowser(_) | InputMode::Help => {}
        }
    }

    /// Get the current input text, if in an input mode.
    pub fn input_text(&self) -> Option<&str> {
        match self {
            InputMode::Search { input, .. } | InputMode::Command { input, .. } => Some(input),
            InputMode::Normal | InputMode::FileBrowser(_) | InputMode::Help => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn insert_char_in_search() {
        let mut mode = InputMode::Search {
            input: String::new(),
            cursor: 0,
        };
        mode.insert_char('a');
        mode.insert_char('b');
        assert_eq!(mode.input_text(), Some("ab"));
    }

    #[test]
    fn delete_char_in_search() {
        let mut mode = InputMode::Search {
            input: "abc".to_string(),
            cursor: 3,
        };
        mode.delete_char();
        assert_eq!(mode.input_text(), Some("ab"));
        mode.delete_char();
        assert_eq!(mode.input_text(), Some("a"));
    }

    #[test]
    fn delete_char_at_start_is_noop() {
        let mut mode = InputMode::Search {
            input: "abc".to_string(),
            cursor: 0,
        };
        mode.delete_char();
        assert_eq!(mode.input_text(), Some("abc"));
    }

    #[test]
    fn normal_mode_insert_is_noop() {
        let mut mode = InputMode::Normal;
        mode.insert_char('x');
        assert!(mode.is_normal());
    }
}
