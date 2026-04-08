# Design Decisions

Decisions made during development, with rationale.

## TEA (The Elm Architecture) for App
`App::handle_event` processes input, `App::view` renders. State transitions are explicit and testable. Chosen for simplicity and test-friendliness over more complex state machine patterns.

## Parse in Source Tasks, Not UI Thread
Parsing (especially regex-based) can be slow for large files. Tokio tasks parse in the background and send `LogEntry` batches over mpsc channels. The UI thread only receives already-parsed data.

## `Vec<EntryId>` for Filtered Views
`filtered_ids` stores indices into the store, not clones of entries. With 100K entries, this is ~800KB vs copying full entries. Filtered view is rebuilt when filters change; for tailing, only new entries need filtering (incremental).

## `BTreeMap` for Fields
Deterministic ordering makes snapshot tests stable and display consistent. `HashMap` would be faster but order instability complicates testing.

## No Trait for Sources
Async traits with different internal state add complexity. Tokio tasks sending messages through mpsc channels is simpler, composable, and testable.

## Polling for File Tailing (Not inotify/kqueue)
200ms periodic poll via `tokio::time::interval`. Simpler than filesystem watchers, fewer platform-specific dependencies. Adequate for dev-scale workloads.

## `LogStore` Trait with `VecStore`
Trait exists to allow future swap to mmap-backed or streaming store for large-scale files. Current implementation is a thin Vec wrapper.

## KeyEventKind::Press Filter
Crossterm reports both Press and Release events on many terminals. Without filtering, every keystroke fires twice. This caused the `yak < 2` filter bug (doubled `<` character).

## Top-Level Tabs for Directory Files
Originally used directory tabs with sub-tabs (l/h to switch). Users found this confusing -- "I only get one file." Changed to open each file as its own top-level tab. Simpler, more discoverable.

## File Browser: Enter Selects, l/Right Navigates
Enter on a file opens it, Enter on a dir opens all files in it. l/Right descends into a directory for browsing. This makes Enter consistently mean "I want this" regardless of file/dir.

## Status Message for Command Errors
Failed `:filter` commands were silently swallowed. Added `app.status_message` shown in red in the status bar, cleared on next keypress.

## Command History
Up/Down in `:` command mode recalls previous commands. Deduplicates consecutive identical commands. Standard readline-like behavior.

## Numbered Filter Display
Filter bar shows `[1]yak < 2 [2]service == auth` so users can `:clear 1` to remove specific filters without clearing everything.

## Query Pipeline: Stages over Monolith
Aggregation (stats, top, sort, dedup, timechart) is implemented as composable `PipelineStage` transforms rather than a single omnibus command processor. Each stage has a focused responsibility, accepts `StageInput` and produces `StageOutput`, making them independently testable. Stages pass `Vec<EntryId>` (cheap indices) until an aggregation stage materializes an `AggregateTable`.

## Aggregation Produces Snapshots, Not Live Views
When `:stats count by level` runs, it computes from the current `filtered_ids` and stores the result. New entries from tailing do not auto-update the stats table. The user re-runs the command to refresh. This avoids incremental aggregation complexity and keeps the mental model simple.

## ~~Existing Filter Logic Stays As-Is~~ (superseded by Unified Query DSL)
See "Unified Query DSL" below. The separate filter fields (`level_filter`, `search_text`, `field_filters`, `where_exprs`) have been replaced by a single `Query` AST.

## ~~WhereExpr: Pratt Parser over Grammar Library~~ (superseded by winnow)
See "winnow for DSL Parsing" below. The Pratt parsing technique is preserved but implemented using winnow combinators.

## Pseudo-Fields for Built-In Properties
`level`, `target`, and `message` are accessible in all filter and query stages via `LogEntry::resolve_field()` without being in the `fields` BTreeMap. Field resolution order: pseudo-fields, then `entry.fields`, then span fields. This matches user intuition.

## Rex Mutates Store Directly
`:rex` extracts fields from messages via regex and inserts them into each entry's `fields` BTreeMap. Unlike other stages, it cannot use `PipelineStage` (which takes `&VecStore`) because it needs `&mut VecStore`. Extracted fields persist until the tab is closed and are immediately available in filters and stats.

## Table View Mirrors Log View Navigation
`ViewMode::Table` reuses the same j/k/g/G navigation as LogCentric mode. Esc or `:back` returns to the log view. This consistency means users don't need to learn new controls.

## Per-Level Counts in Status Bar
The status bar always shows `E:12 W:45 I:2891 D:463 T:0` -- per-level counts of filtered entries. Computed during `refilter()` in the same loop (zero extra cost). Gives instant distribution awareness without running `:stats`.

## Unified Query DSL (supersedes "Existing Filter Logic Stays As-Is")
All filter state (level toggles, search text, field comparisons, where expressions) is represented by a single `Query` AST. TUI actions (level toggle via 1-5, search via /) mutate the `Query` directly; it serializes to a Splunk-inspired DSL string shown in the filter bar. Users can also type the full DSL via `:query <dsl>`. This replaces the previous design where `level_filter`, `search_text`, `field_filters`, and `where_exprs` were separate fields on `TabState`.

## winnow for DSL Parsing
The unified DSL parser and the `WhereExpr` boolean expression parser both use winnow (parser combinators). Chosen over hand-rolled parsing for composable error infrastructure (`ContextError` + `cut_err()`) that produces precise positional error messages in the TUI status bar. The Pratt parsing technique (binding power) for operator precedence works naturally within winnow.
