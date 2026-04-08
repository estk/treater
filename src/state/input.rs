use crate::query::dsl::DslError;
use crate::source::browser::FileBrowserState;

#[derive(Debug)]
pub enum InputMode {
    Normal,
    Search {
        input: String,
        cursor: usize,
    },
    Command {
        input: String,
        cursor: usize,
    },
    QueryEdit {
        input: String,
        cursor: usize,
        error: Option<DslError>,
    },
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
            InputMode::Search { input, cursor }
            | InputMode::Command { input, cursor }
            | InputMode::QueryEdit { input, cursor, .. } => {
                input.insert(*cursor, ch);
                *cursor += ch.len_utf8();
            }
            InputMode::Normal | InputMode::FileBrowser(_) | InputMode::Help => {}
        }
    }

    /// Delete the character before the cursor (backspace).
    pub fn delete_char(&mut self) {
        match self {
            InputMode::Search { input, cursor }
            | InputMode::Command { input, cursor }
            | InputMode::QueryEdit { input, cursor, .. } => {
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

    /// Move cursor one character to the left.
    pub fn cursor_left(&mut self) {
        match self {
            InputMode::Search { input, cursor }
            | InputMode::Command { input, cursor }
            | InputMode::QueryEdit { input, cursor, .. } => {
                if *cursor > 0 {
                    // Find previous char boundary
                    *cursor = input[..*cursor]
                        .char_indices()
                        .next_back()
                        .map(|(i, _)| i)
                        .unwrap_or(0);
                }
            }
            InputMode::Normal | InputMode::FileBrowser(_) | InputMode::Help => {}
        }
    }

    /// Move cursor one character to the right.
    pub fn cursor_right(&mut self) {
        match self {
            InputMode::Search { input, cursor }
            | InputMode::Command { input, cursor }
            | InputMode::QueryEdit { input, cursor, .. } => {
                if *cursor < input.len() {
                    // Find next char boundary
                    *cursor = input[*cursor..]
                        .char_indices()
                        .nth(1)
                        .map(|(i, _)| *cursor + i)
                        .unwrap_or(input.len());
                }
            }
            InputMode::Normal | InputMode::FileBrowser(_) | InputMode::Help => {}
        }
    }

    /// Move cursor to the beginning.
    pub fn cursor_home(&mut self) {
        match self {
            InputMode::Search { cursor, .. }
            | InputMode::Command { cursor, .. }
            | InputMode::QueryEdit { cursor, .. } => {
                *cursor = 0;
            }
            InputMode::Normal | InputMode::FileBrowser(_) | InputMode::Help => {}
        }
    }

    /// Move cursor to the end.
    pub fn cursor_end(&mut self) {
        match self {
            InputMode::Search { input, cursor }
            | InputMode::Command { input, cursor }
            | InputMode::QueryEdit { input, cursor, .. } => {
                *cursor = input.len();
            }
            InputMode::Normal | InputMode::FileBrowser(_) | InputMode::Help => {}
        }
    }

    /// Move cursor one word to the left (Option+Left / Alt+Left).
    pub fn cursor_word_left(&mut self) {
        match self {
            InputMode::Search { input, cursor }
            | InputMode::Command { input, cursor }
            | InputMode::QueryEdit { input, cursor, .. } => {
                let bytes = input.as_bytes();
                let mut pos = *cursor;
                // Skip whitespace/punctuation going left
                while pos > 0 && !bytes[pos - 1].is_ascii_alphanumeric() {
                    pos -= 1;
                }
                // Skip word characters going left
                while pos > 0 && bytes[pos - 1].is_ascii_alphanumeric() {
                    pos -= 1;
                }
                *cursor = pos;
            }
            InputMode::Normal | InputMode::FileBrowser(_) | InputMode::Help => {}
        }
    }

    /// Move cursor one word to the right (Option+Right / Alt+Right).
    pub fn cursor_word_right(&mut self) {
        match self {
            InputMode::Search { input, cursor }
            | InputMode::Command { input, cursor }
            | InputMode::QueryEdit { input, cursor, .. } => {
                let bytes = input.as_bytes();
                let len = bytes.len();
                let mut pos = *cursor;
                // Skip word characters going right
                while pos < len && bytes[pos].is_ascii_alphanumeric() {
                    pos += 1;
                }
                // Skip whitespace/punctuation going right
                while pos < len && !bytes[pos].is_ascii_alphanumeric() {
                    pos += 1;
                }
                *cursor = pos;
            }
            InputMode::Normal | InputMode::FileBrowser(_) | InputMode::Help => {}
        }
    }

    /// Get the current input text, if in an input mode.
    pub fn input_text(&self) -> Option<&str> {
        match self {
            InputMode::Search { input, .. }
            | InputMode::Command { input, .. }
            | InputMode::QueryEdit { input, .. } => Some(input),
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
