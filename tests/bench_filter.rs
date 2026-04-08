use std::path::Path;
use std::time::Instant;

use treater::model::entry::Level;
use treater::state::tab::TabState;

fn load_large_fixture() -> TabState {
    let path = Path::new("tests/fixtures/large.log");
    let content = std::fs::read_to_string(path).expect("large.log must exist — run gen_large.py");
    let lines: Vec<&str> = content.lines().collect();
    let format =
        treater::parse::detect_format(&lines[..5]).expect("should detect format of large.log");
    let mut parser = treater::parse::create_parser(format);
    let mut tab = TabState::new("bench");
    for line in &lines {
        for entry in parser.feed_line(line) {
            tab.push_entry(entry);
        }
    }
    if let Some(entry) = parser.flush() {
        tab.push_entry(entry);
    }
    tab.refilter();
    tab
}

fn bench<F: FnMut()>(label: &str, iterations: usize, mut f: F) {
    // Warmup
    f();
    let start = Instant::now();
    for _ in 0..iterations {
        f();
    }
    let elapsed = start.elapsed();
    let per_iter = elapsed / iterations as u32;
    eprintln!("{label}: {per_iter:?} per iteration ({iterations} iterations, {elapsed:?} total)");
}

#[test]
fn bench_refilter_no_filters() {
    let mut tab = load_large_fixture();
    let n = tab.filtered_ids.len();
    eprintln!("Loaded {n} entries");

    bench("refilter (no filters)", 10, || {
        tab.filter_dirty = true;
        tab.refilter();
        assert_eq!(tab.filtered_ids.len(), n);
    });
}

#[test]
fn bench_refilter_level_only() {
    let mut tab = load_large_fixture();
    tab.toggle_level(Level::Trace);
    tab.toggle_level(Level::Debug);
    let n = tab.filtered_ids.len();
    eprintln!("Filtered to {n} entries (INFO+WARN+ERROR only)");

    bench("refilter (level=INFO+WARN+ERROR)", 10, || {
        tab.filter_dirty = true;
        tab.refilter();
        assert_eq!(tab.filtered_ids.len(), n);
    });
}

#[test]
fn bench_refilter_text_search() {
    let mut tab = load_large_fixture();
    tab.set_search(Some("timeout".to_string()));
    let n = tab.filtered_ids.len();
    eprintln!("Text search 'timeout' matched {n} entries");

    bench("refilter (text search 'timeout')", 10, || {
        tab.filter_dirty = true;
        tab.refilter();
        assert_eq!(tab.filtered_ids.len(), n);
    });
}

#[test]
fn bench_refilter_where_expr() {
    let mut tab = load_large_fixture();
    let expr = treater::filter::where_expr::WhereExpr::parse("duration_ms > 1000").unwrap();
    tab.add_where_expr(expr);
    let n = tab.filtered_ids.len();
    eprintln!("Where duration_ms > 1000 matched {n} entries");

    bench("refilter (where duration_ms > 1000)", 10, || {
        tab.filter_dirty = true;
        tab.refilter();
        assert_eq!(tab.filtered_ids.len(), n);
    });
}

#[test]
fn bench_refilter_where_target() {
    let mut tab = load_large_fixture();
    let expr = treater::filter::where_expr::WhereExpr::parse("target contains myapp").unwrap();
    tab.add_where_expr(expr);
    let n = tab.filtered_ids.len();
    eprintln!("Where target contains 'myapp' matched {n} entries");

    bench("refilter (where target contains myapp)", 10, || {
        tab.filter_dirty = true;
        tab.refilter();
        assert_eq!(tab.filtered_ids.len(), n);
    });
}

#[test]
fn bench_refilter_combined() {
    let mut tab = load_large_fixture();
    tab.toggle_level(Level::Trace);
    tab.toggle_level(Level::Debug);
    tab.set_search(Some("timeout".to_string()));
    let expr = treater::filter::where_expr::WhereExpr::parse("duration_ms > 1000").unwrap();
    tab.add_where_expr(expr);
    let n = tab.filtered_ids.len();
    eprintln!("Combined filters matched {n} entries");

    bench("refilter (combined: level+search+where)", 10, || {
        tab.filter_dirty = true;
        tab.refilter();
        assert_eq!(tab.filtered_ids.len(), n);
    });
}
