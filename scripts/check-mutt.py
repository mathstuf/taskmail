#!/usr/bin/env python3
"""Benchmark real Mutt interactions on an isolated 10k Maildir and smoke-test bindings."""

import argparse
import fcntl
import json
import os
from pathlib import Path
import pty
import select
import shlex
import shutil
import sqlite3
import statistics
import struct
import subprocess
import tempfile
import termios
import time


class Terminal:
    def __init__(self, command, environment):
        self.master, slave = pty.openpty()
        fcntl.ioctl(slave, termios.TIOCSWINSZ, struct.pack("HHHH", 54, 120, 0, 0))

        def controlling_terminal():
            os.setsid()
            fcntl.ioctl(0, termios.TIOCSCTTY, 0)

        self.process = subprocess.Popen(
            command, stdin=slave, stdout=slave, stderr=slave,
            env=environment, preexec_fn=controlling_terminal,
        )
        os.close(slave)
        self.transcript = bytearray()
        self.pending = bytearray()

    def send(self, value):
        os.write(self.master, value.encode())

    def until(self, marker, timeout=30):
        output = self.pending
        self.pending = bytearray()
        end = time.monotonic() + timeout
        while marker not in output:
            remaining = end - time.monotonic()
            if remaining <= 0 or not select.select([self.master], [], [], max(0, remaining))[0]:
                raise RuntimeError(f"Timed out waiting for {marker!r}:\n{self.transcript[-4000:]!r}")
            try:
                data = os.read(self.master, 65536)
            except OSError as error:
                raise RuntimeError(f"Mutt exited:\n{self.transcript[-4000:]!r}") from error
            if not data:
                raise RuntimeError(f"Mutt closed the terminal:\n{self.transcript[-4000:]!r}")
            output.extend(data)
            self.transcript.extend(data)
        end = output.index(marker) + len(marker)
        self.pending = output[end:]
        return bytes(output[:end])

    def close(self):
        self.process.terminate()
        try:
            self.process.wait(timeout=5)
        except subprocess.TimeoutExpired:
            self.process.kill()
            self.process.wait()
        os.close(self.master)


def p95(values):
    values = sorted(values)
    return values[min(len(values) - 1, int(len(values) * 0.95))]


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--binary", type=Path, required=True)
    parser.add_argument("--mutt", default="mutt")
    parser.add_argument("--messages", type=int, default=10_000)
    parser.add_argument("--rounds", type=int, default=5)
    parser.add_argument("--budget-ms", type=float, default=None)
    args = parser.parse_args()
    binary = args.binary.resolve()
    project = Path(__file__).resolve().parents[1]
    root = project / "tmp"
    root.mkdir(exist_ok=True)
    with tempfile.TemporaryDirectory(dir=root) as temporary:
        directory = Path(temporary)
        mail = directory / "mail"
        for name in ("cur", "new", "tmp"):
            (mail / name).mkdir(parents=True)
        for index in range(args.messages):
            (mail / "cur" / f"{index}:2,S").write_text(
                f"Message-ID: <{index}@example.org>\n"
                "From: Sender <other@example.org>\nTo: me@example.org\n"
                f"Subject: Message {index}\nDate: Sat, 26 Dec 2026 12:00:00 +0000\n\n"
                "Benchmark body.\n"
            )
        database = directory / "cache.sqlite3"
        with sqlite3.connect(database) as connection:
            connection.execute(
                "CREATE TABLE annotation (message_id TEXT, task_uid TEXT, "
                "summary TEXT, direct INTEGER, PRIMARY KEY(message_id,task_uid)) WITHOUT ROWID"
            )
            connection.executemany(
                "INSERT INTO annotation VALUES (?, 'task-1', 'Deployment', 1)",
                ((f"{index}@example.org",) for index in range(args.messages)),
            )
        tasks = directory / "tasks"
        tasks.mkdir()
        task = tasks / "one.ics"
        task.write_text(
            "BEGIN:VCALENDAR\nVERSION:2.0\nBEGIN:VTODO\n"
            "UID:task-1\nSUMMARY:Deployment\nEND:VTODO\nEND:VCALENDAR\n"
        )
        todo = directory / "todo"
        todo.write_text(
            "#!/usr/bin/env python3\nimport sys\n"
            f"print({str(task)!r} if 'path' in sys.argv else '1: Deployment')\n"
        )
        todo.chmod(0o700)
        notmuch = directory / "notmuch"
        notmuch.write_text("#!/bin/sh\nprintf '[]\\n'\n")
        notmuch.chmod(0o700)
        config = directory / "config.toml"
        config.write_text(
            "[profiles.default]\n"
            f"cache = {json.dumps(str(database))}\n"
            f"state = {json.dumps(str(directory / 'state.sqlite3'))}\n"
            f"task_dirs = [{json.dumps(str(tasks))}]\n"
            f"todo = {json.dumps(str(todo))}\nnotmuch = {json.dumps(str(notmuch))}\n"
        )
        environment = dict(
            os.environ, HOME=str(directory), TERM="xterm-256color", LC_ALL="C.UTF-8",
            TASKMAIL_CONFIG=str(config), PATH=f"{directory}:{binary.parent}:{os.environ['PATH']}",
            TMPDIR=str(directory),
        )
        common = (
            "set quit=yes mark_old=no move=no wait_key=no\n"
            f"set folder={json.dumps(str(mail))} spoolfile={json.dumps(str(mail))}\n"
            "set sleep_time=0\n"
            "set pipe_decode=yes pipe_split=yes\n"
            "set index_format='%4C %Z %{%b %d} %-15.15L (%4c) %s'\n"
            "set mail_check=3600 timeout=600\n"
            "set status_format='TASKMAIL-INDEX %m' pager_format='TASKMAIL-PAGER %C'\n"
            "macro index Z '<previous-page><enter-command>echo SSSSSSSSSSSSSSSSSSSS<enter>'\n"
            "macro index Y '<limit>~s Message<enter><enter-command>echo FFFFFFFFFFFFFFFFFFFF<enter>'\n"
            "macro index V '<display-message><enter-command>echo DDDDDDDDDDDDDDDDDDDD<enter>'\n"
            "macro pager B '<exit><enter-command>echo BBBBBBBBBBBBBBBBBBBB<enter>'\n"
        )

        def session(annotated):
            muttrc = directory / ("annotated.muttrc" if annotated else "baseline.muttrc")
            muttrc.write_text(
                common + (
                    f"source {json.dumps(str(project / 'examples/taskmail.muttrc'))}\n"
                    if annotated else ""
                )
            )
            return Terminal(
                [args.mutt, "-n", "-F", str(muttrc), "-R", "-f", str(mail),
                 "-e", 'push "<enter-command>echo OOOOOOOOOOOOOOOOOOOO<enter>"'],
                environment,
            )

        def measure(annotated, expected_linked=True):
            start = time.perf_counter()
            terminal = session(annotated)
            try:
                initial = terminal.until(b"O" * 20)
                result = {"open": (time.perf_counter() - start) * 1000}
                if annotated and expected_linked:
                    assert b"[T]" in initial, initial[-4000:]
                for action, key, marker in [
                    ("scroll", "Z", b"S" * 20),
                    ("filter", "Y", b"F" * 20),
                    ("display", "V", b"D" * 20),
                ]:
                    start = time.perf_counter()
                    terminal.send(key)
                    output = terminal.until(marker)
                    result[action] = (time.perf_counter() - start) * 1000
                    if annotated and expected_linked and action == "display":
                        assert b"Taskmail-Task:" in output, output[-4000:]
                return result
            finally:
                terminal.close()

        pairs = [(measure(False), measure(True)) for _ in range(args.rounds)]
        report = {}
        for action in ("open", "scroll", "filter", "display"):
            overhead = [max(0, annotated[action] - baseline[action])
                        for baseline, annotated in pairs]
            report[action] = {
                "baseline_median_ms": round(statistics.median(b[action] for b, _ in pairs), 2),
                "annotated_median_ms": round(statistics.median(a[action] for _, a in pairs), 2),
                "added_p95_ms": round(p95(overhead), 2),
            }
        print(json.dumps({"messages": args.messages, "interactions": report,
                          "scope": "real Mutt PTY; warm filesystem, 54x120 terminal"}, indent=2))
        assert args.budget_ms is None or all(item["added_p95_ms"] <= args.budget_ms for item in report.values()), \
            "interactive budget exceeded: redesign the hot path"

        # Fail-open paths must meet the same screen budget as healthy lookups.
        original = database.read_bytes()
        failure_report = {}
        for failure in ("missing", "corrupt", "locked"):
            lock = None
            try:
                if failure == "missing":
                    database.unlink()
                elif failure == "corrupt":
                    database.write_bytes(b"not a SQLite database")
                else:
                    lock = sqlite3.connect(database)
                    lock.execute("BEGIN EXCLUSIVE")
                baseline = measure(False)
                fallback = measure(True, expected_linked=False)
                overhead = {key: round(max(0, fallback[key] - baseline[key]), 2)
                            for key in baseline}
                failure_report[failure] = overhead
                assert args.budget_ms is None or max(overhead.values()) <= args.budget_ms, (failure, overhead)
            finally:
                if lock:
                    lock.rollback()
                    lock.close()
                database.write_bytes(original)
        print(json.dumps({"fallback_added_ms": failure_report}, indent=2))

        # Message-IDs are untrusted input to Mutt's external format-string parser.
        injected = directory / "unexpected-shell-execution"
        hostile_id = f"x'`touch${{IFS}}{injected}`'@example.org"
        (mail / "cur" / "hostile:2,S").write_text(
            f"Message-ID: <{hostile_id}>\nFrom: other@example.org\n"
            "Subject: Hostile ID\nDate: Sun, 27 Dec 2026 12:00:00 +0000\n\nBody\n"
        )
        terminal = session(True)
        try:
            terminal.until(b"O" * 20)
            assert not injected.exists(), "Mutt's formatter evaluated a hostile Message-ID"
        finally:
            terminal.close()
            (mail / "cur" / "hostile:2,S").unlink()

        # Open a short reference through the actual CLI and Mutt, checking focus
        # and terminal handoff while leaving the real notmuch database untouched.
        target = mail / "cur" / "0:2,S"
        original_message = target.read_text()
        target.write_text(original_message.replace("Sat, 26 Dec", "Sun, 27 Dec"))
        paths = [str(target), str(mail / "cur" / f"{min(10, args.messages - 1)}:2,S")]
        notmuch.write_text(
            "#!/usr/bin/env python3\nimport sys\n"
            + f"print({json.dumps(paths)!r} if '--format=json' in sys.argv else {chr(10).join(paths)!r})\n"
        )
        navigation_config = directory / "navigation.muttrc"
        navigation_config.write_text(common + "set pager_format='FOCUS:%i'\n")
        wrapper = directory / "mutt-wrapper"
        wrapper.write_text(
            "#!/bin/sh\nexec " + shlex.join([
                shutil.which(args.mutt) or args.mutt, "-n", "-F", str(navigation_config), "-R",
                "-e", 'push "<enter-command>echo NNNNNNNNNNNNNNNNNNNN<enter>"',
            ]) + ' "$@"\n'
        )
        wrapper.chmod(0o700)
        with config.open("a") as stream:
            stream.write(f"mutt = {json.dumps(str(wrapper))}\n")
        slug = subprocess.check_output(
            [str(binary), "reference", "uid:task-1", "--message-id", "0@example.org"],
            env=environment, text=True,
        ).strip()
        terminal = Terminal([str(binary), "open", slug], environment)
        try:
            terminal.until(b"N" * 20)
            terminal.send("\n")
            terminal.until(b"FOCUS:<0@example.org>")
            terminal.send("qq")
            assert terminal.process.wait(timeout=5) == 0
        finally:
            terminal.close()
            target.write_text(original_message)
            notmuch.write_text("#!/bin/sh\nprintf '[]\\n'\n")

        # Exercise the actual macros and /dev/tty picker, not only their command strings.
        terminal = session(True)
        try:
            terminal.until(b"O" * 20)
            terminal.send(",ta")
            terminal.until(b"empty cancels): ")
            terminal.send("uid:does-not-exist\n")
            terminal.until(b"Invalid selection:")
            terminal.until(b"empty cancels): ")
            terminal.send("1\n")
            terminal.until(b"Taskmail: linked email to task")
            terminal.send(':echo "RESTORED:$pipe_decode,$pipe_split"\n')
            terminal.until(b"RESTORED:yes,yes")
            assert "X-TASK-MAIL-MESSAGE-ID;VALUE=TEXT:" in task.read_text(), task.read_text()
            terminal.send(",td")
            terminal.until(b"empty cancels): ")
            terminal.send("1\n")
            terminal.until(b"Taskmail: removed task link(s)")
            terminal.send(':echo UUUUUUUUUUUUUUUUUUUU\n')
            terminal.until(b"U" * 20)
            assert "X-TASK-MAIL-MESSAGE-ID:" not in task.read_text(), task.read_text()
            terminal.send(",td")
            terminal.until(b"this message has no task links")
            terminal.until(b"Press any key to continue")
            terminal.send(" ")
            terminal.until(b"TASKMAIL-INDEX")
            terminal.send(':echo "CONFIRMED:$pipe_decode,$pipe_split"\n')
            terminal.until(b"CONFIRMED:yes,yes")
        finally:
            terminal.close()
        print("Mutt index/display annotations and interactive link/unlink bindings passed.")


if __name__ == "__main__":
    main()
