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
- `PipelineStage` trait for composable query transforms (stats, sort, dedup, top, timechart)
- `QueryResult::Entries` vs `QueryResult::Aggregate` fork for log view vs table view rendering
