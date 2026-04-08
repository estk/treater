# Keybindings

## Normal Mode

### Navigation
| Key | Action |
|-----|--------|
| `j` / `Down` | Scroll down |
| `k` / `Up` | Scroll up |
| `Ctrl+d` / `PageDown` | Page down |
| `Ctrl+u` / `PageUp` | Page up |
| `g` | Go to top |
| `G` | Go to bottom |

### Tabs
| Key | Action |
|-----|--------|
| `Tab` | Next tab |
| `Shift+Tab` | Previous tab |

### Filtering
| Key | Action |
|-----|--------|
| `1` | Toggle TRACE |
| `2` | Toggle DEBUG |
| `3` | Toggle INFO |
| `4` | Toggle WARN |
| `5` | Toggle ERROR |
| `/` | Enter search mode |
| `e` | Edit query bar (inline DSL editing) |
| `:` | Enter command mode |

### View
| Key | Action |
|-----|--------|
| `f` | Toggle tail (follow) mode |
| `Enter` | Toggle detail pane |
| `m` | Toggle log/span view mode |
| `o` | Open file browser |
| `?` | Toggle help overlay |
| `!` | Show last error/status message |
| `:q` / `:quit` | Quit (command mode) |

## Input Navigation (all text input modes: `/`, `:`, `e`)
| Key | Action |
|-----|--------|
| `←` / `→` | Move cursor |
| `Opt+←` / `Opt+→` | Move cursor by word |
| `Home` / `End` | Jump to start / end |

## Search Mode (`/`)
| Key | Action |
|-----|--------|
| Type text | Updates search query |
| `Enter` | Apply search filter |
| `Esc` | Cancel (discard search) |

## Command Mode (`:`)
| Key | Action |
|-----|--------|
| Type text | Edits command |
| `Enter` | Execute command |
| `Up` | Previous command from history |
| `Down` | Next command in history |
| `Esc` | Cancel |

### Commands
| Command | Action |
|---------|--------|
| `:q` | Quit |
| `:error` / `:err` | Show last error/status message |
| `:query <dsl>` | Replace entire filter+pipeline with a DSL query |
| `:filter <field> <op> <value>` | Add field filter |
| `:where <expr>` | Boolean filter (AND/OR/NOT with parens) |
| `:search <text>` | Apply search |
| `:clear` | Clear all filters and pipeline stages |
| `:clear N` | Remove filter/stage #N (1-based) |
| `:clear search` | Clear search only |
| `:clear levels` | Reset all level toggles |
| `:clear where` | Clear where expressions only |

### Query Pipeline Commands
| Command | Action |
|---------|--------|
| `:stats <func> [by <field>]` | Aggregate (count, avg, sum, min, max, dc) |
| `:top [N] <field>` | Show N most common values (default 10) |
| `:rare [N] <field>` | Show N least common values (default 10) |
| `:sort [-]<field>[, ...]` | Sort entries or table rows (- = descending) |
| `:dedup <field>[, ...]` | Remove duplicates by field(s) |
| `:timechart [span=<dur>] <func> [by <field>]` | Time-bucketed aggregation |
| `:rex "<pattern>"` | Extract fields from messages via regex |
| `:back` | Exit table view, return to log view |

### Unified Query DSL (`:query`)

The `:query` command accepts a Splunk-inspired DSL that replaces the entire filter and pipeline state. Filter terms before `|` are implicitly ANDed; pipeline stages follow after `|`.

#### Filter Terms (before `|`)
| Syntax | Meaning |
|--------|---------|
| `"text"` | Substring search on message |
| `/regex/` | Regex search on message |
| `level=ERROR` | Single level filter |
| `level IN (WARN, ERROR)` | Multi-level filter |
| `target~"myapp::*"` | Target glob include |
| `target!~"myapp::*"` | Target glob exclude |
| `field == value` | Field comparison (`=`, `==`, `!=`, `>`, `<`, `>=`, `<=`, `contains`) |
| `(a == 1 OR b == 2) AND c == 3` | Boolean expression with AND/OR/NOT |

#### Pipeline Stages (after `|`)
| Stage | Example |
|-------|---------|
| `where` | `\| where duration > 100` |
| `stats` | `\| stats count, avg(duration) by target` |
| `sort` | `\| sort -count` |
| `dedup` | `\| dedup message` |
| `top` | `\| top 10 target` |
| `rare` | `\| rare 5 level` |
| `timechart` | `\| timechart span=5m count by level` |
| `rex` | `\| rex "(?P<ip>\d+\.\d+)"` |

#### Full Examples
```
:query level IN (WARN, ERROR) "timeout"
:query "connection" target~"myapp::*" | stats count by level
:query level=ERROR | where duration > 100 | sort -duration
```

TUI actions (level toggles via 1-5, search via /) mutate the query directly. The filter bar displays the current query state as a DSL string.

### Filter Operators
`==`, `=`, `!=`, `>`, `<`, `>=`, `<=`, `contains`

Examples: `:filter yak < 2`, `:filter service == auth`, `:filter name contains foo`

### Where Expression Examples
```
:where level == ERROR OR level == WARN
:where NOT target contains health_check
:where (level == ERROR OR level == WARN) AND target contains auth
```

### Stats Examples
```
:stats count by level
:stats avg(duration), count by target
:stats dc(user_id) by service
```

## File Browser (`o`)
| Key | Action |
|-----|--------|
| `j` / `Down` | Navigate down |
| `k` / `Up` | Navigate up |
| `Enter` | Select (file: open as tab, dir: open all files in dir) |
| `l` / `Right` | Navigate into directory |
| `h` / `Left` / `Backspace` | Go to parent directory |
| `Esc` | Close browser |

## Query Edit Mode (`e`)
| Key | Action |
|-----|--------|
| Type text | Edits query DSL |
| `Enter` | Apply query (parse and filter) |
| `Backspace` | Delete character |
| `Tab` | Complete keyword / cycle through matches |
| `Up` / `Down` | Browse query history |
| `Esc` | Cancel (discard edits) |

## Help Mode (`?`)
| Key | Action |
|-----|--------|
| `?` / `Esc` | Close help |
| `j` / `k` | Scroll down / up |
| `Ctrl+d` / `Ctrl+u` | Page down / up |
| `PageDown` / `PageUp` | Page down / up (large) |
| `g` / `G` | Go to top / bottom |

## Table/Stats Mode (`:stats`, `:top`, `:rare`, `:timechart`)
| Key | Action |
|-----|--------|
| `j` / `k` | Navigate table rows |
| `Esc` / `:back` | Return to log view |
| `:sort [-]<field>` | Sort table by column |

## Span-Centric Mode (`m`)
| Key | Action |
|-----|--------|
| `j` / `k` | Navigate span tree |
| `Enter` / `Space` | Toggle expand/collapse |
