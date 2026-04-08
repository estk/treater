use std::path::PathBuf;

#[derive(Debug)]
pub struct FileBrowserState {
    pub current_dir: PathBuf,
    pub entries: Vec<BrowserEntry>,
    pub selected: usize,
    pub scroll_offset: usize,
}

#[derive(Debug)]
pub struct BrowserEntry {
    pub name: String,
    pub path: PathBuf,
    pub is_dir: bool,
}

impl FileBrowserState {
    /// List directory contents, sorted (dirs first, then files alphabetically).
    pub fn new(dir: PathBuf) -> Self {
        let mut state = Self {
            current_dir: dir,
            entries: Vec::new(),
            selected: 0,
            scroll_offset: 0,
        };
        state.refresh();
        state
    }

    /// Re-read the current directory and update the entries list.
    pub fn refresh(&mut self) {
        self.entries.clear();

        let read_dir = match std::fs::read_dir(&self.current_dir) {
            Ok(rd) => rd,
            Err(_) => return,
        };

        let mut dirs = Vec::new();
        let mut files = Vec::new();

        for entry in read_dir.flatten() {
            let path = entry.path();
            let name = entry.file_name().to_string_lossy().to_string();
            let is_dir = path.is_dir();

            let browser_entry = BrowserEntry { name, path, is_dir };

            if is_dir {
                dirs.push(browser_entry);
            } else {
                files.push(browser_entry);
            }
        }

        dirs.sort_by(|a, b| a.name.cmp(&b.name));
        files.sort_by(|a, b| a.name.cmp(&b.name));

        self.entries.extend(dirs);
        self.entries.extend(files);

        // Clamp selection
        if self.entries.is_empty() {
            self.selected = 0;
        } else if self.selected >= self.entries.len() {
            self.selected = self.entries.len() - 1;
        }
        self.scroll_offset = 0;
    }

    /// If selected is a dir, descend into it and return None.
    /// If selected is a file, return its path.
    pub fn enter(&mut self) -> Option<PathBuf> {
        let entry = self.entries.get(self.selected)?;
        if entry.is_dir {
            self.current_dir = entry.path.clone();
            self.selected = 0;
            self.scroll_offset = 0;
            self.refresh();
            None
        } else {
            Some(entry.path.clone())
        }
    }

    /// Navigate to the parent directory.
    pub fn go_up(&mut self) {
        if let Some(parent) = self.current_dir.parent() {
            self.current_dir = parent.to_path_buf();
            self.selected = 0;
            self.scroll_offset = 0;
            self.refresh();
        }
    }

    /// Get a reference to the currently selected entry.
    pub fn selected_entry(&self) -> Option<&BrowserEntry> {
        self.entries.get(self.selected)
    }

    pub fn scroll_down(&mut self) {
        if !self.entries.is_empty() && self.selected + 1 < self.entries.len() {
            self.selected += 1;
        }
    }

    pub fn scroll_up(&mut self) {
        self.selected = self.selected.saturating_sub(1);
    }

    /// Ensure scroll_offset keeps the selected line visible.
    pub fn clamp_scroll(&mut self, visible_height: usize) {
        if visible_height == 0 {
            return;
        }
        if self.selected < self.scroll_offset {
            self.scroll_offset = self.selected;
        }
        if self.selected >= self.scroll_offset + visible_height {
            self.scroll_offset = self.selected - visible_height + 1;
        }
    }
}

#[cfg(test)]
mod tests {
    use std::fs;

    use tempfile::TempDir;

    use super::*;

    fn setup_temp_dir() -> TempDir {
        let dir = TempDir::new().unwrap();
        fs::create_dir(dir.path().join("alpha_dir")).unwrap();
        fs::create_dir(dir.path().join("beta_dir")).unwrap();
        fs::write(dir.path().join("charlie.log"), "log data").unwrap();
        fs::write(dir.path().join("delta.txt"), "text data").unwrap();
        dir
    }

    #[test]
    fn new_lists_sorted_dirs_first() {
        let dir = setup_temp_dir();
        let state = FileBrowserState::new(dir.path().to_path_buf());

        assert_eq!(state.entries.len(), 4);
        // Dirs come first, sorted alphabetically
        assert!(state.entries[0].is_dir);
        assert_eq!(state.entries[0].name, "alpha_dir");
        assert!(state.entries[1].is_dir);
        assert_eq!(state.entries[1].name, "beta_dir");
        // Then files, sorted alphabetically
        assert!(!state.entries[2].is_dir);
        assert_eq!(state.entries[2].name, "charlie.log");
        assert!(!state.entries[3].is_dir);
        assert_eq!(state.entries[3].name, "delta.txt");
    }

    #[test]
    fn scroll_down_and_up() {
        let dir = setup_temp_dir();
        let mut state = FileBrowserState::new(dir.path().to_path_buf());

        assert_eq!(state.selected, 0);
        state.scroll_down();
        assert_eq!(state.selected, 1);
        state.scroll_down();
        assert_eq!(state.selected, 2);
        state.scroll_up();
        assert_eq!(state.selected, 1);
        state.scroll_up();
        assert_eq!(state.selected, 0);
        // Scrolling up at 0 stays at 0
        state.scroll_up();
        assert_eq!(state.selected, 0);
    }

    #[test]
    fn scroll_down_clamps_at_end() {
        let dir = setup_temp_dir();
        let mut state = FileBrowserState::new(dir.path().to_path_buf());

        // Go to last entry
        state.selected = state.entries.len() - 1;
        state.scroll_down();
        assert_eq!(state.selected, state.entries.len() - 1);
    }

    #[test]
    fn enter_dir_descends() {
        let dir = setup_temp_dir();
        let mut state = FileBrowserState::new(dir.path().to_path_buf());

        // Selected is "alpha_dir" (first entry, a directory)
        assert_eq!(state.selected_entry().unwrap().name, "alpha_dir");
        let result = state.enter();
        assert!(result.is_none()); // Descended into dir
        assert_eq!(state.current_dir, dir.path().join("alpha_dir"));
        assert_eq!(state.selected, 0);
    }

    #[test]
    fn enter_file_returns_path() {
        let dir = setup_temp_dir();
        let mut state = FileBrowserState::new(dir.path().to_path_buf());

        // Navigate to first file (index 2, "charlie.log")
        state.selected = 2;
        assert_eq!(state.selected_entry().unwrap().name, "charlie.log");
        let result = state.enter();
        assert!(result.is_some());
        assert_eq!(result.unwrap(), dir.path().join("charlie.log"));
    }

    #[test]
    fn go_up_navigates_to_parent() {
        let dir = setup_temp_dir();
        let sub = dir.path().join("alpha_dir");
        let mut state = FileBrowserState::new(sub.clone());

        state.go_up();
        assert_eq!(state.current_dir, dir.path());
        // After going up, entries should list the temp dir contents
        assert_eq!(state.entries.len(), 4);
    }

    #[test]
    fn selected_entry_empty_dir() {
        let dir = TempDir::new().unwrap();
        let state = FileBrowserState::new(dir.path().to_path_buf());
        assert!(state.entries.is_empty());
        assert!(state.selected_entry().is_none());
    }

    #[test]
    fn clamp_scroll_follows_selection() {
        let dir = setup_temp_dir();
        let mut state = FileBrowserState::new(dir.path().to_path_buf());

        state.selected = 3;
        state.scroll_offset = 0;
        state.clamp_scroll(2);
        assert_eq!(state.scroll_offset, 2);

        state.selected = 0;
        state.clamp_scroll(2);
        assert_eq!(state.scroll_offset, 0);
    }
}
