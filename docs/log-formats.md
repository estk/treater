# Supported Log Formats

Treater auto-detects and parses all four `tracing_subscriber::fmt` output formats.

## JSON

One JSON object per line. Easiest to parse, richest data.

```json
{"timestamp":"2022-02-15T18:47:10.821315Z","level":"INFO","fields":{"message":"preparing to shave yaks","number_of_yaks":3},"target":"fmt_json"}
{"timestamp":"2022-02-15T18:47:10.821495Z","level":"TRACE","fields":{"message":"hello!","excitement":"yay!"},"target":"fmt_json::yak_shave","spans":[{"yaks":3,"name":"shaving_yaks"},{"yak":1,"name":"shave"}]}
```

**Fields**: timestamp, level, target, message (from `fields.message`), remaining fields, spans array with name + fields.

## Full (default)

Single-line, span context with braced fields inline.

```
2022-02-15T18:40:14.289898Z  INFO fmt: preparing to shave yaks number_of_yaks=3
2022-02-15T18:40:14.290011Z TRACE shaving_yaks{yaks=3}:shave{yak=1}: fmt::yak_shave: hello! excitement="yay!"
```

**Structure**: `<timestamp> <LEVEL> [span_chain]: <target>: <message> [fields]`

## Compact

Single-line, span fields appended at end (no span names shown).

```
2022-02-17T19:51:05.809416Z TRACE fmt_compact::yak_shave: hello! excitement="yay!" yak=1 yaks=3
```

**Structure**: `<timestamp> <LEVEL> <target>: <message> [all_fields]`

Span fields are mixed with event fields at the end of the line. Span names are not preserved.

## Pretty

Multi-line, human-readable. Source locations included.

```
2022-02-15T18:44:24.535442Z TRACE fmt_pretty::yak_shave: hello!, excitement: "yay!"
  at examples/examples/fmt/yak_shave.rs:16 on main
  in fmt_pretty::yak_shave::shave with yak: 1
  in fmt_pretty::yak_shave::shaving_yaks with yaks: 3
```

**Structure**: Header line + indented `at` (source location) and `in` (span context) lines. Spans listed leaf-to-root, reversed to root-to-leaf in LogEntry.

## Auto-Detection Strategy

1. First non-empty line starts with `{` -> **JSON**
2. Subsequent lines have indented `at`/`in` -> **Pretty**
3. Any line has `name{fields}:` pattern -> **Full**
4. Default -> **Full** (indistinguishable from Compact for spanless entries)
