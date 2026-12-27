#!/usr/bin/env python3
"""Check repeated extension-property preservation using an isolated Todoman config."""
import argparse
import json
from pathlib import Path
import subprocess
import tempfile


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--todo", default="todo")
    args = parser.parse_args()
    root = Path(__file__).resolve().parents[1] / "tmp"
    root.mkdir(exist_ok=True)
    with tempfile.TemporaryDirectory(dir=root) as temporary:
        directory = Path(temporary)
        tasks = directory / "tasks"
        tasks.mkdir()
        task = tasks / "one.ics"
        task.write_text(
            "BEGIN:VCALENDAR\r\nVERSION:2.0\r\nPRODID:-//taskmail//EN\r\n"
            "BEGIN:VTODO\r\nUID:taskmail-roundtrip\r\nSUMMARY:Before\r\n"
            "DTSTAMP:20261226T120000Z\r\n"
            "X-TASK-MAIL-MESSAGE-ID:first@example.org\r\n"
            "X-TASK-MAIL-MESSAGE-ID:second@example.org\r\n"
            "END:VTODO\r\nEND:VCALENDAR\r\n"
        )
        config = directory / "todo.py"
        config.write_text(
            f"path = {str(tasks)!r}\n"
            f"cache_path = {str(directory / 'todo-cache.sqlite3')!r}\n"
        )

        def todo(*arguments):
            return subprocess.check_output(
                [args.todo, "--config", str(config), "--porcelain", *arguments],
                text=True,
            )

        items = json.loads(todo("list"))
        assert len(items) == 1, items
        todo("edit", "--location", "After", "--priority", "0", str(items[0]["id"]))
        properties = [
            line for line in task.read_text().splitlines()
            if line.startswith("X-TASK-MAIL-MESSAGE-ID:")
        ]
        assert sorted(properties) == [
            "X-TASK-MAIL-MESSAGE-ID:first@example.org",
            "X-TASK-MAIL-MESSAGE-ID:second@example.org",
        ], properties
        print("Todoman edit preserves both repeated X-TASK-MAIL-MESSAGE-ID properties.")


if __name__ == "__main__":
    main()
