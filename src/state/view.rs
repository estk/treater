#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ViewMode {
    LogCentric,
    SpanCentric,
    /// Aggregate table view (produced by :stats, :top, etc.)
    Table,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TimestampFormat {
    Utc,
    Local,
    Relative,
    Hidden,
}

pub struct ViewState {
    pub mode: ViewMode,
    pub scroll_offset: usize,
    pub selected: usize,
    pub detail_open: bool,
    pub tail_mode: bool,
    pub timestamp_format: TimestampFormat,
}

impl ViewState {
    pub fn new() -> Self {
        Self {
            mode: ViewMode::LogCentric,
            scroll_offset: 0,
            selected: 0,
            detail_open: false,
            tail_mode: false,
            timestamp_format: TimestampFormat::Utc,
        }
    }

    pub fn scroll_down(&mut self, total_entries: usize) {
        if total_entries == 0 {
            return;
        }
        if self.selected + 1 < total_entries {
            self.selected += 1;
        }
    }

    pub fn scroll_up(&mut self) {
        self.selected = self.selected.saturating_sub(1);
    }

    pub fn page_down(&mut self, visible_height: usize, total_entries: usize) {
        if total_entries == 0 {
            return;
        }
        self.selected = (self.selected + visible_height).min(total_entries - 1);
    }

    pub fn page_up(&mut self, visible_height: usize) {
        self.selected = self.selected.saturating_sub(visible_height);
    }

    pub fn go_to_top(&mut self) {
        self.selected = 0;
        self.scroll_offset = 0;
    }

    pub fn go_to_bottom(&mut self, total_entries: usize) {
        if total_entries == 0 {
            return;
        }
        self.selected = total_entries - 1;
    }

    pub fn toggle_tail(&mut self) {
        self.tail_mode = !self.tail_mode;
    }

    pub fn toggle_detail(&mut self) {
        self.detail_open = !self.detail_open;
    }

    pub fn toggle_mode(&mut self) {
        self.mode = match self.mode {
            ViewMode::LogCentric => ViewMode::SpanCentric,
            ViewMode::SpanCentric => ViewMode::LogCentric,
            // From table view, toggle goes back to log-centric
            ViewMode::Table => ViewMode::LogCentric,
        };
    }

    /// Ensure scroll_offset keeps the selected line visible within visible_height rows.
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

impl Default for ViewState {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scroll_down_within_bounds() {
        let mut v = ViewState::new();
        v.scroll_down(10);
        assert_eq!(v.selected, 1);
        v.scroll_down(10);
        assert_eq!(v.selected, 2);
    }

    #[test]
    fn scroll_down_clamps_at_end() {
        let mut v = ViewState::new();
        v.selected = 9;
        v.scroll_down(10);
        assert_eq!(v.selected, 9);
    }

    #[test]
    fn scroll_down_noop_when_empty() {
        let mut v = ViewState::new();
        v.scroll_down(0);
        assert_eq!(v.selected, 0);
    }

    #[test]
    fn scroll_up_within_bounds() {
        let mut v = ViewState::new();
        v.selected = 5;
        v.scroll_up();
        assert_eq!(v.selected, 4);
    }

    #[test]
    fn scroll_up_clamps_at_zero() {
        let mut v = ViewState::new();
        v.scroll_up();
        assert_eq!(v.selected, 0);
    }

    #[test]
    fn page_down_within_bounds() {
        let mut v = ViewState::new();
        v.page_down(5, 20);
        assert_eq!(v.selected, 5);
    }

    #[test]
    fn page_down_clamps_at_end() {
        let mut v = ViewState::new();
        v.selected = 18;
        v.page_down(5, 20);
        assert_eq!(v.selected, 19);
    }

    #[test]
    fn page_up_within_bounds() {
        let mut v = ViewState::new();
        v.selected = 10;
        v.page_up(5);
        assert_eq!(v.selected, 5);
    }

    #[test]
    fn page_up_clamps_at_zero() {
        let mut v = ViewState::new();
        v.selected = 2;
        v.page_up(5);
        assert_eq!(v.selected, 0);
    }

    #[test]
    fn go_to_top_resets() {
        let mut v = ViewState::new();
        v.selected = 10;
        v.scroll_offset = 5;
        v.go_to_top();
        assert_eq!(v.selected, 0);
        assert_eq!(v.scroll_offset, 0);
    }

    #[test]
    fn go_to_bottom_sets_last() {
        let mut v = ViewState::new();
        v.go_to_bottom(20);
        assert_eq!(v.selected, 19);
    }

    #[test]
    fn go_to_bottom_noop_when_empty() {
        let mut v = ViewState::new();
        v.go_to_bottom(0);
        assert_eq!(v.selected, 0);
    }

    #[test]
    fn toggle_tail() {
        let mut v = ViewState::new();
        assert!(!v.tail_mode);
        v.toggle_tail();
        assert!(v.tail_mode);
        v.toggle_tail();
        assert!(!v.tail_mode);
    }

    #[test]
    fn toggle_detail() {
        let mut v = ViewState::new();
        assert!(!v.detail_open);
        v.toggle_detail();
        assert!(v.detail_open);
        v.toggle_detail();
        assert!(!v.detail_open);
    }

    #[test]
    fn clamp_scroll_follows_selection_down() {
        let mut v = ViewState::new();
        v.selected = 15;
        v.scroll_offset = 0;
        v.clamp_scroll(10);
        assert_eq!(v.scroll_offset, 6);
    }

    #[test]
    fn clamp_scroll_follows_selection_up() {
        let mut v = ViewState::new();
        v.selected = 2;
        v.scroll_offset = 5;
        v.clamp_scroll(10);
        assert_eq!(v.scroll_offset, 2);
    }
}
