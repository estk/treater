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
| `:` | Enter command mode |

### View
| Key | Action |
|-----|--------|
| `f` | Toggle tail (follow) mode |
| `Enter` | Toggle detail pane |
| `m` | Toggle log/span view mode |
| `o` | Open file browser |
| `?` | Toggle help overlay |
| `q` | Quit |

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
| `:filter <field> <op> <value>` | Add field filter |
| `:where <expr>` | Boolean filter (AND/OR/NOT with parens) |
| `:search <text>` | Apply search |
| `:clear` | Clear all filters |
| `:clear N` | Remove filter #N (1-based) |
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

### Filter DSL Operators
`==`, `!=`, `>`, `<`, `>=`, `<=`, `contains`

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

## Help Mode (`?`)
| Key | Action |
|-----|--------|
| `?` / `Esc` / `q` | Close help |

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
