# Architecture

Treater is a Rust TUI for viewing tracing/tracing_subscriber logs.

## Data Flow

```
[File/Dir/Stdin] -> tokio task (parse in background) -> mpsc channel
    -> App::update -> TabState.store.push(entry)
    -> TabState::refilter() -> Vec<EntryId> (cached, incremental)
    -> [optional] QueryPipeline stages (stats, sort, dedup, top, timechart)
    -> QueryResult::Entries or QueryResult::Aggregate
    -> UI renders log_view (entries) or table_view (aggregates)
```

## Module Structure

```
src/
  main.rs              -- async entry point, terminal init, event loop
  lib.rs               -- pub mod declarations
  cli.rs               -- clap CLI arg parsing
  app.rs               -- App struct (TEA pattern), key handling, view rendering
  event.rs             -- EventLoop merging terminal + source + tick events

  model/
    entry.rs           -- LogEntry, SpanContext, Level, Value, SourceLocation
    store.rs           -- LogStore trait + VecStore (in-memory, trait for future swap)
    span_tree.rs       -- SpanTree, SpanNode for span-centric view

  parse/
    mod.rs             -- Format enum, detect_format(), create_parser(), LineParser trait
    common.rs          -- Shared helpers: timestamp, level, kv-field parsing
    full.rs            -- Full format parser (single-line, braced spans)
    compact.rs         -- Compact format parser (single-line, no span names)
    pretty.rs          -- Pretty format parser (multi-line, stateful accumulator)
    json.rs            -- JSON format parser (serde_json)

  source/
    mod.rs             -- SourceId, SourceEvent enum, ID generator
    file.rs            -- Async file reader + tailer (200ms poll)
    dir.rs             -- Directory watcher (500ms poll for new files)
    stdin.rs           -- Async stdin reader
    browser.rs         -- FileBrowserState data model for file picker

  filter/
    mod.rs             -- FilterPipeline (ANDs predicates)
    predicate.rs       -- FilterPredicate trait
    level.rs           -- LevelFilter (u8 bitflag)
    target.rs          -- TargetFilter (glob patterns)
    search.rs          -- SearchFilter (text/regex)
    field.rs           -- FieldFilter (comparison DSL: ==, !=, >, <, >=, <=, contains)
    span_filter.rs     -- SpanFilter (by name/field)
    where_expr.rs      -- WhereExpr (boolean AND/OR/NOT with Pratt parser)

  query/
    mod.rs             -- QueryPipeline, PipelineStage trait, QueryResult, AggregateTable
    parse.rs           -- Pipe-delimited query string splitter
    aggregate.rs       -- StatsStage (count, avg, sum, min, max, dc)
    sort.rs            -- SortStage (multi-key, ascending/descending)
    top.rs             -- TopStage / RareStage (most/least common values)
    dedup.rs           -- DedupStage (deduplicate by field combination)
    timechart.rs       -- TimechartStage (time-bucketed aggregation)
    rex.rs             -- RexStage (regex field extraction from messages)

  state/
    mod.rs
    tab.rs             -- TabState: store, view, filters, filtered_ids, query_result
    view.rs            -- ViewState: scroll, selection, mode (Log/Span/Table), tail, detail
    input.rs           -- InputMode enum (Normal, Search, Command, FileBrowser, Help)
    span_view_state.rs -- SpanViewState: selection, expanded nodes, flattening

  ui/
    mod.rs             -- level_color() theme helper
    log_view.rs        -- Scrollable log entry list
    log_detail.rs      -- Expanded entry detail pane
    table_view.rs      -- Scrollable aggregate table (for stats/top/timechart results)
    histogram.rs       -- Histogram widget (placeholder for future ASCII bar charts)
    span_view.rs       -- Span tree view (expand/collapse)
    tab_bar.rs         -- Horizontal tab bar
    status_bar.rs      -- Mode (NORMAL/STATS), per-level counts, filters, position
    filter_bar.rs      -- Active filter summary (numbered for :clear N)
    search_bar.rs      -- / search input
    command_bar.rs     -- : command input
    file_browser.rs    -- File picker overlay
    help.rs            -- ? help overlay
```

## Core Types

### LogEntry (`model/entry.rs`)
The central type. Normalized from any format:
- `timestamp`, `level`, `target`, `message`
- `fields: BTreeMap<String, Value>` -- structured kv pairs
- `spans: Vec<SpanContext>` -- root-to-leaf span chain
- `source_location` -- file:line (Pretty format only)
- `raw` -- original text
- `resolve_field(name)` -- unified field lookup: pseudo-fields (level, target, message), then entry fields, then span fields

### Value (`model/entry.rs`)
Field values with type inference: `String`, `Integer(i64)`, `Float(f64)`, `Bool`. Implements `Hash + Eq` for use as group-by keys in aggregation.

### TabState (`state/tab.rs`)
Each tab holds:
- `store: VecStore` -- all entries
- `view: ViewState` -- scroll position, mode (LogCentric / SpanCentric / Table)
- `level_filter`, `search_text`, `field_filters`, `where_exprs` -- active filters
- `filtered_ids: Vec<usize>` -- cached filter results (entry indices)
- `level_counts: [usize; 5]` -- per-level counts of filtered entries
- `query_result: Option<QueryResult>` -- result of last pipeline execution (:stats, :top, etc.)
- `source_id` -- links to async source task
- `span_tree` -- built on demand for span-centric mode

### QueryPipeline (`query/mod.rs`)
Composable sequence of `PipelineStage` transforms:
- Receives `Vec<EntryId>` (from `filtered_ids`)
- Produces `QueryResult::Entries(Vec<usize>)` or `QueryResult::Aggregate(AggregateTable)`
- Stages: stats, sort, dedup, top/rare, timechart
- Rex is a special case: mutates the store directly, not a pipeline stage

### AggregateTable (`query/mod.rs`)
Tabular output from aggregation stages:
- `columns: Vec<ColumnDef>` -- name + alignment (Left/Right)
- `rows: Vec<Vec<Value>>` -- data cells
- Rendered by `table_view.rs` in `ViewMode::Table`

### App (`app.rs`)
TEA (The Elm Architecture) pattern:
- `handle_event(Event)` dispatches to mode-specific handlers
- `view(Frame)` renders the full UI (log_view, table_view, or span_view)
- `handle_source_event(SourceEvent)` routes async data to tabs
- `execute_command(cmd)` parses filter, where, stats, sort, dedup, top, rare, timechart, rex, back
- Filters `KeyEventKind::Press` only to avoid double-fire on many terminals

## Format Auto-Detection

`parse::detect_format()` examines first few lines:
1. Starts with `{` -> JSON
2. Indented `at`/`in` continuation lines -> Pretty
3. `name{fields}:` pattern in any line -> Full
4. Default -> Full (Full and Compact are identical for spanless entries)

## Async Architecture

- `main.rs` runs a `#[tokio::main]` async runtime
- Each file/stdin source is a `tokio::spawn`ed task
- Tasks send `SourceEvent::NewEntries` batches (up to 100) via `mpsc::Sender`
- `EventLoop` uses `tokio::select!` to merge terminal events, source events, and 200ms ticks
- File tailing polls every 200ms for new content (tracks file position with seek)
- Dir watching polls every 500ms for new files
