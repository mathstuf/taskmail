#!/usr/bin/env python3
"""Exercise taskmail against vdirsyncer's real collection-status transactions."""

import argparse
from contextlib import contextmanager
import json
from pathlib import Path
import select
import subprocess
import sys
import tempfile


def line_from(process):
    if not select.select([process.stdout], [], [], 10)[0]:
        raise RuntimeError("timed out waiting for lock-holder readiness")
    line = process.stdout.readline()
    if not line:
        raise RuntimeError(process.stderr.read())
    return line.strip()


@contextmanager
def running(command):
    process = subprocess.Popen(command, stdin=subprocess.PIPE, stdout=subprocess.PIPE,
                               stderr=subprocess.PIPE, text=True)
    try:
        yield process
    finally:
        if process.poll() is None:
            process.terminate()
        try:
            process.wait(timeout=5)
        except subprocess.TimeoutExpired:
            process.kill()
            process.wait()
        for stream in (process.stdin, process.stdout, process.stderr):
            stream.close()


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--binary", type=Path, required=True)
    parser.add_argument("--python", default=sys.executable,
                        help="Python with vdirsyncer 0.20 installed")
    args = parser.parse_args()
    binary = str(args.binary.resolve())
    project = Path(__file__).resolve().parents[1]
    root = project / "tmp"
    root.mkdir(exist_ok=True)
    with tempfile.TemporaryDirectory(dir=root) as temporary:
        directory = Path(temporary)
        tasks = directory / "tasks"
        tasks.mkdir()
        task = tasks / "one.ics"
        original = (
            "BEGIN:VCALENDAR\r\nVERSION:2.0\r\nBEGIN:VTODO\r\n"
            "UID:task-1\r\nSUMMARY:Deployment\r\nEND:VTODO\r\nEND:VCALENDAR\r\n"
        )
        task.write_bytes(original.encode())
        status = directory / "pair.items"
        subprocess.run([
            args.python, "-c",
            "from vdirsyncer.sync.status import SqliteStatus; import sys; "
            "s = SqliteStatus(sys.argv[1]); s.close()", str(status),
        ], check=True)
        notmuch = directory / "notmuch"
        notmuch.write_text("#!/bin/sh\nprintf '[]\\n'\n")
        notmuch.chmod(0o700)
        todo = directory / "todo"
        todo.write_text(
            "#!/usr/bin/env python3\nimport json,sys\n"
            f"task = {str(task)!r}\n"
            "if 'list' in sys.argv: print(json.dumps([{'id':1}]))\n"
            "elif 'path' in sys.argv: print(task)\n"
            "elif 'edit' in sys.argv:\n"
            "    print('EDITOR-LOCKED', flush=True)\n"
            "    sys.stdin.readline()\n"
        )
        todo.chmod(0o700)
        config = directory / "config.toml"
        config.write_text(
            "[profiles.default]\n"
            f"task_dirs = [{json.dumps(str(tasks))}]\n"
            f"cache = {json.dumps(str(directory / 'cache.sqlite3'))}\n"
            f"state = {json.dumps(str(directory / 'state.sqlite3'))}\n"
            f"notmuch = {json.dumps(str(notmuch))}\n"
            f"todo = {json.dumps(str(todo))}\n"
            "[[profiles.default.vdirsyncer_locks]]\n"
            f"task_dir = {json.dumps(str(tasks))}\n"
            f"status_database = {json.dumps(str(status))}\n"
        )
        cli = [binary, "--config", str(config)]
        holder = [
            args.python, "-u", "-c",
            "from vdirsyncer.sync.status import SqliteStatus\n"
            "import sys\n"
            "s = SqliteStatus(sys.argv[1])\n"
            "with s.transaction():\n"
            "    print('VDIRSYNCER-LOCKED', flush=True)\n"
            "    sys.stdin.readline()\n"
            "s.close()\n", str(status),
        ]
        with running(holder) as process:
            assert line_from(process) == "VDIRSYNCER-LOCKED"
            failed = subprocess.run(
                [*cli, "link", "uid:task-1", "--message-id", "blocked@example.org"],
                capture_output=True, text=True,
            )
            assert failed.returncode == 1 and "retry after synchronization" in failed.stderr, failed
            assert task.read_bytes() == original.encode()
            process.stdin.write("\n")
            process.stdin.flush()
            assert process.wait(timeout=5) == 0, process.stderr.read()

        before = status.read_bytes()
        subprocess.run(
            [*cli, "link", "uid:task-1", "--message-id", "new@example.org"], check=True
        )
        assert "X-TASK-MAIL-MESSAGE-ID;VALUE=TEXT:new@example.org" in task.read_text()
        assert status.read_bytes() == before, "taskmail changed vdirsyncer's database"

        with running([*cli, "task", "uid:task-1", "--edit"]) as process:
            assert line_from(process) == "EDITOR-LOCKED"
            attempted_sync = subprocess.run([
                args.python, "-c",
                "from vdirsyncer.sync.status import SqliteStatus\n"
                "import sqlite3, sys\n"
                "s = SqliteStatus(sys.argv[1])\n"
                "s._c.execute('PRAGMA busy_timeout=0')\n"
                "try:\n"
                "    with s.transaction():\n"
                "        raise RuntimeError('lock did not exclude vdirsyncer')\n"
                "except sqlite3.OperationalError as error:\n"
                "    assert str(error) == 'database is locked', error\n"
                "finally:\n"
                "    s.close()\n", str(status),
            ], capture_output=True, text=True)
            assert attempted_sync.returncode == 0, attempted_sync.stderr
            process.stdin.write("\n")
            process.stdin.flush()
            assert process.wait(timeout=5) == 0, process.stderr.read()
        assert status.read_bytes() == before

        # An explicitly configured missing database must not silently fall back.
        status.unlink()
        previous = task.read_bytes()
        failed = subprocess.run(
            [*cli, "unlink", "uid:task-1", "--message-id", "new@example.org"],
            capture_output=True, text=True,
        )
        assert failed.returncode == 1 and "run its initial sync first" in failed.stderr, failed
        assert task.read_bytes() == previous and not status.exists()
        print("Actual vdirsyncer transactions exclude edits in both directions; status is unchanged.")


if __name__ == "__main__":
    main()
