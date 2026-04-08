# Testing

## Running Tests

```bash
cargo nextest run          # all tests
cargo nextest run -E 'test(filter)'  # filter-related tests
cargo clippy               # linting
cargo +nightly fmt         # formatting
```

## Test Fixtures

`tests/fixtures/` contains sample log files for each format:
- `full.log` -- 12 entries in Full format (yak-shaving example)
- `compact.log` -- 12 entries in Compact format
- `pretty.log` -- 12 entries in Pretty format
- `json.log` -- 12 entries in JSON format

All fixtures contain equivalent logical content (same yak-shaving scenario).

## Test Organization

- **Parser tests** in each `parse/*.rs` file -- parameterized with `rstest`, fixture-based
- **Filter tests** in each `filter/*.rs` file -- parameterized matching/non-matching
- **Where expression tests** in `filter/where_expr.rs` -- parser correctness, boolean evaluation, pseudo-fields
- **Store tests** in `model/store.rs` -- push, get, get_mut, range
- **Query AST tests** in `query/ast.rs` -- Display round-tripping, compile bridge (AST to FilterPredicate)
- **DSL parser tests** in `query/dsl.rs` -- full DSL parsing, filter terms, pipeline stages, round-trips, error cases
- **State tests** in `state/view.rs`, `state/tab.rs` -- scroll, filter, query mutation, level/search accessors
- **App tests** in `app.rs` -- E2E key event handling, command execution, `:query` DSL, source event routing
- **SpanTree tests** in `model/span_tree.rs` -- tree building, field merging, entry counts
- **SpanViewState tests** in `state/span_view_state.rs` -- expand/collapse, flattening
- **Browser tests** in `source/browser.rs` -- real temp dirs via `tempfile`
- **File source tests** in `source/file.rs` -- async read + tail detection
- **Query pipeline tests** in `query/mod.rs` -- pipeline passthrough, table basics
- **Stats tests** in `query/aggregate.rs` -- parser, count, avg, sum, min, max, dc, group-by
- **Sort tests** in `query/sort.rs` -- parser, entry sort, table sort, multi-key, missing fields
- **Top/Rare tests** in `query/top.rs` -- parser, descending/ascending, percentages, multi-field
- **Dedup tests** in `query/dedup.rs` -- parser, keep-first/keep-latest, composite keys, missing fields
- **Timechart tests** in `query/timechart.rs` -- parser, bucketing, auto-detect span, split-by, no-timestamp entries
- **Rex tests** in `query/rex.rs` -- parser, field extraction, type inference, multiple captures, no-match

## Testing Philosophy

- TDD: tests written before implementation
- Real data only, no mocks
- `rstest` for parameterized cases
- `insta` available for snapshot tests (not heavily used yet)
- Integration tests parse real fixture files end-to-end
- App tests simulate full key event sequences through `handle_event`
