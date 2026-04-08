#!/usr/bin/env python3
"""Generate a large tracing log fixture for benchmarking."""
import random
import sys
from datetime import datetime, timedelta

LEVELS = ["TRACE", "DEBUG", " INFO", " WARN", "ERROR"]
LEVEL_WEIGHTS = [20, 25, 35, 15, 5]
TARGETS = [
    "myapp::server",
    "myapp::db",
    "myapp::handler",
    "myapp::auth",
    "hyper::proto",
    "tower::service",
    "tokio::runtime",
    "sqlx::query",
]
MESSAGES = [
    "handling request",
    "query completed",
    "connection established",
    "authentication succeeded",
    "cache hit",
    "cache miss",
    "timeout waiting for response",
    "retrying operation",
    "rate limit exceeded",
    "spawning background task",
    "shutting down gracefully",
    "received signal",
    "processing batch",
    "compressing payload",
    "decompressing response",
]
SPANS = [
    'request{{id={id}}}',
    'handler{{method="GET"}}',
    'handler{{method="POST"}}',
    'query{{table="users"}}',
    'query{{table="orders"}}',
    'auth{{user_id={uid}}}',
]
FIELDS = [
    'duration_ms={dur}',
    'bytes={b}',
    'status={s}',
    'retries={r}',
]

def gen_line(ts, rng):
    level = rng.choices(LEVELS, LEVEL_WEIGHTS)[0]
    target = rng.choice(TARGETS)
    msg = rng.choice(MESSAGES)

    # Build span chain (0-3 spans)
    n_spans = rng.randint(0, 3)
    span_parts = []
    for _ in range(n_spans):
        tpl = rng.choice(SPANS)
        span_parts.append(tpl.format(
            id=rng.randint(1, 100000),
            uid=rng.randint(1, 5000),
        ))
    span_str = ":".join(span_parts)

    # Build fields (0-2 fields)
    n_fields = rng.randint(0, 2)
    field_parts = []
    for _ in range(n_fields):
        tpl = rng.choice(FIELDS)
        field_parts.append(tpl.format(
            dur=rng.randint(1, 5000),
            b=rng.randint(64, 1048576),
            s=rng.choice([200, 201, 204, 301, 400, 401, 403, 404, 500, 502, 503]),
            r=rng.randint(0, 5),
        ))
    field_str = " ".join(field_parts)

    ts_str = ts.strftime("%Y-%m-%dT%H:%M:%S.") + f"{ts.microsecond:06d}Z"

    if span_str:
        if field_str:
            return f"{ts_str} {level} {span_str}: {target}: {msg} {field_str}"
        else:
            return f"{ts_str} {level} {span_str}: {target}: {msg}"
    else:
        if field_str:
            return f"{ts_str} {level} {target}: {msg} {field_str}"
        else:
            return f"{ts_str} {level} {target}: {msg}"

def main():
    n = int(sys.argv[1]) if len(sys.argv) > 1 else 500_000
    rng = random.Random(42)
    ts = datetime(2024, 6, 15, 10, 0, 0)
    delta = timedelta(microseconds=50)

    for _ in range(n):
        print(gen_line(ts, rng))
        ts += delta

if __name__ == "__main__":
    main()
