#!/usr/bin/env python3
"""Measure cache-only Mutt formatter subprocess costs, not Mutt itself."""

import argparse
import json
import os
from pathlib import Path
import sqlite3
import statistics
import subprocess
import tempfile
import time


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--binary", type=Path, required=True)
    parser.add_argument("--messages", type=int, default=10_000)
    parser.add_argument("--rows", type=int, default=50)
    parser.add_argument("--rounds", type=int, default=10)
    parser.add_argument("--budget-ms", type=float, default=None)
    args = parser.parse_args()
    root = Path(__file__).resolve().parents[1] / "tmp"
    root.mkdir(exist_ok=True)
    binary = str(args.binary.resolve())
    with tempfile.TemporaryDirectory(dir=root) as temporary:
        directory = Path(temporary)
        database = directory / "cache.sqlite3"
        with sqlite3.connect(database) as connection:
            connection.execute(
                "CREATE TABLE annotation (message_id TEXT, task_uid TEXT, "
                "summary TEXT, direct INTEGER, PRIMARY KEY(message_id, task_uid)) WITHOUT ROWID"
            )
            connection.executemany(
                "INSERT INTO annotation VALUES (?, 'task-1', 'Deployment', 0)",
                ((f"{index}@example.org",) for index in range(args.messages)),
            )
        config = directory / "config.toml"
        config.write_text(f"[profiles.default]\ncache = {json.dumps(str(database))}\n")
        environment = dict(os.environ, TASKMAIL_CONFIG=str(config))

        def screen():
            start = time.perf_counter()
            for index in range(args.rows):
                result = subprocess.run(
                    [binary, "mutt-index", f"{index}@example.org"],
                    env=environment, capture_output=True, check=True,
                )
                if not result.stdout.startswith(b"[T] "):
                    raise RuntimeError(result.stdout.decode(errors="replace"))
            return (time.perf_counter() - start) * 1000

        first = screen()
        samples = sorted(screen() for _ in range(args.rounds))
        p95 = samples[min(len(samples) - 1, int(len(samples) * 0.95))]
        print(json.dumps({
            "messages": args.messages, "rows": args.rows,
            "first_screen_ms": round(first, 2),
            "warm_median_ms": round(statistics.median(samples), 2),
            "warm_p95_ms": round(p95, 2),
            "budget_ms": args.budget_ms,
            "scope": "formatter subprocesses only; first run is not an OS cold-cache test",
        }, indent=2))
        if args.budget_ms is not None and max(first, p95) > args.budget_ms:
            raise SystemExit("budget exceeded: redesign before adding hot-path work")


if __name__ == "__main__":
    main()
