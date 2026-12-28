#!/usr/bin/env python3
"""Check repeated extension-property preservation using an isolated Todoman config."""
import argparse
import json
import os
import shlex
from pathlib import Path
import subprocess
import tempfile


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--todo", default="todo")
    parser.add_argument("--binary", type=Path)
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
        if args.binary:
            notmuch = directory / "notmuch"
            notmuch.write_text("#!/bin/sh\nprintf '[]\\n'\n")
            notmuch.chmod(0o700)
            taskmail_config = directory / "taskmail.toml"
            taskmail_config.write_text(
                "[profiles.default]\n"
                f"task_dirs = [{json.dumps(str(tasks))}]\n"
                f"cache = {json.dumps(str(directory / 'annotations.sqlite3'))}\n"
                f"state = {json.dumps(str(directory / 'state.sqlite3'))}\n"
                f"todo = {json.dumps(args.todo)}\n"
                f"todo_config = {json.dumps(str(config))}\n"
                f"notmuch = {json.dumps(str(notmuch))}\n"
            )
            command = [str(args.binary.resolve()), "--config", str(taskmail_config)]
            subprocess.run([
                *command, "link", "--new", "--list", "tasks", "--summary", "From email",
                "--message-id", "created@example.org",
            ], check=True)
            created = [item for item in json.loads(todo("list")) if item["summary"] == "From email"]
            assert len(created) == 1, created
            path = Path(todo("path", str(created[0]["id"])).strip())
            assert "X-TASK-MAIL-MESSAGE-ID;VALUE=TEXT:created@example.org" in path.read_text()
            shown = subprocess.check_output([*command, "task", str(created[0]["id"])], text=True)
            assert "From email" in shown, shown
            print("Task creation/linking and navigation through real Todoman passed.")
            email = directory / "message.eml"
            email.write_text(
                "Message-ID: <created@example.org>\nFrom: other@example.org\n"
                "Subject: From email\n\nBody\n"
            )
            notmuch.write_text(
                "#!/usr/bin/env python3\nimport sys\n"
                + f"print({json.dumps([str(email)])!r} if '--format=json' in sys.argv else {str(email)!r})\n"
            )
            mutt = directory / "mutt"
            mutt.write_text("#!/bin/sh\nprintf 'TASKMAIL-MUTT-LAUNCHED\\n'\n")
            mutt.chmod(0o700)
            with taskmail_config.open("a") as stream:
                stream.write(f"mutt = {json.dumps(str(mutt))}\n")
            shell_command = shlex.join([
                *command, "open", str(created[0]["id"]),
            ])
            repl = subprocess.run(
                [args.todo, "--config", str(config), "repl"],
                env=dict(os.environ, PATH=f"{directory}:" + os.environ["PATH"]),
                input=f"!{shell_command}\n", capture_output=True, text=True, check=True,
            )
            assert "TASKMAIL-MUTT-LAUNCHED" in repl.stdout, (repl.stdout, repl.stderr)
            print("Todoman REPL shell escape launches the Mutt helper and returns.")


if __name__ == "__main__":
    main()
