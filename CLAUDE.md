# Treater

A joyful TUI for viewing `tracing`/`tracing_subscriber` logs.

## Build & Test

```bash
cargo nextest run          # run tests
cargo clippy               # lint
cargo +nightly fmt         # format
cargo run -- file.log      # open a file
cargo run -- logs/         # open all files in a directory
cargo run                  # open file browser
```

## Project Documentation

See [docs/](docs/) for detailed documentation:
- [docs/architecture.md](docs/architecture.md) -- module structure, data flow, core types
- [docs/keybindings.md](docs/keybindings.md) -- all keybindings and commands
- [docs/log-formats.md](docs/log-formats.md) -- supported tracing_subscriber formats
- [docs/design-decisions.md](docs/design-decisions.md) -- rationale for key choices
- [docs/testing.md](docs/testing.md) -- test organization and fixtures

## Key Conventions

- Rust 2024 edition
- `std::sync::LazyLock` for static regex patterns
- `rstest` for parameterized tests, `insta` for snapshots
- `BTreeMap` for fields (deterministic ordering)
- `KeyEventKind::Press` filter on all key handling (crossterm double-fire bug)
- Async sources via tokio tasks + mpsc channels
- TEA pattern: `App::handle_event` + `App::view`
- `LogEntry::resolve_field()` for unified pseudo-field + entry field + span field lookup
- `Query` AST (`query/ast.rs`) as single source of truth for all filter + pipeline state
- Splunk-inspired DSL parsed by winnow (`query/dsl.rs`); `:query` command for full DSL input
- `PipelineStage` trait for composable query transforms (stats, sort, dedup, top, timechart)
- `QueryResult::Entries` vs `QueryResult::Aggregate` fork for log view vs table view rendering

## AI Todos

- Pipeline commands (`:stats`, `:sort`, etc.) currently execute immediately but don't store in `query.stages` — they should be unified so `:query` can reconstruct the full pipeline
- `query/parse.rs` (`split_pipeline`) is now redundant with the winnow-based DSL parser in `query/dsl.rs` — consider removing
- The `filter/field.rs` `FieldFilter` type is no longer used by TabState (replaced by `WhereExpr`) — consider removing or deprecating
- Rex stage handling in `:query` command needs testing — it mutates the store, so it must be applied separately from the pipeline
