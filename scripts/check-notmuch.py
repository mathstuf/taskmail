#!/usr/bin/env python3
"""Exercise taskmail against a disposable real notmuch database."""
import argparse
import json
from pathlib import Path
import subprocess
import tempfile


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--binary", type=Path, required=True)
    parser.add_argument("--notmuch", default="notmuch")
    args = parser.parse_args()
    binary = str(args.binary.resolve())
    root = Path(__file__).resolve().parents[1] / "tmp"
    root.mkdir(exist_ok=True)
    with tempfile.TemporaryDirectory(dir=root) as temporary:
        directory = Path(temporary)
        mail = directory / "mail"
        for name in ("cur", "new", "tmp"):
            (mail / name).mkdir(parents=True)
        notmuch_config = directory / "notmuch.ini"
        notmuch_config.write_text(
            f"[database]\npath={mail}\n[user]\nname=Test\nprimary_email=me@example.org\n"
            "[new]\ntags=inbox;unread;\n[maildir]\nsynchronize_flags=false\n"
        )
        tasks = directory / "tasks"
        tasks.mkdir()
        task = tasks / "one.ics"
        task.write_text(
            "BEGIN:VCALENDAR\nVERSION:2.0\nBEGIN:VTODO\nUID:task-1\nSUMMARY:Deploy\n"
            "X-TASK-MAIL-MESSAGE-ID:root@example.org\n"
            "END:VTODO\nEND:VCALENDAR\n"
        )
        config = directory / "config.toml"
        mutt_log = directory / "mutt.json"
        mutt = directory / "mutt"
        mutt.write_text(
            "#!/usr/bin/env python3\nimport json, sys\nfrom pathlib import Path\n"
            "view = Path(sys.argv[sys.argv.index('-f') + 1])\n"
            f"Path({str(mutt_log)!r}).write_text(json.dumps({{"
            "'arguments': sys.argv[1:], "
            "'messages': [p.read_text() for p in (view / 'cur').iterdir()]"
            "}))\n"
        )
        mutt.chmod(0o700)
        config.write_text(
            f"task_dirs = [{json.dumps(str(tasks))}]\n"
            f"cache = {json.dumps(str(directory / 'cache.sqlite3'))}\n"
            f"state = {json.dumps(str(directory / 'state.sqlite3'))}\n"
            f"notmuch = {json.dumps(args.notmuch)}\n"
            f"notmuch_config = {json.dumps(str(notmuch_config))}\n"
            f"mutt = {json.dumps(str(mutt))}\n"
        )

        def run(*arguments, input=None):
            return subprocess.check_output(
                [binary, "--config", str(config), *arguments], input=input, text=True
            )

        for index, (mid, parent) in enumerate([
            ("root@example.org", None),
            ("reply@example.org", "root@example.org"),
            ("unrelated@example.org", None),
        ]):
            (mail / "new" / str(index)).write_text(
                f"From: Other <other@example.org>\nTo: me@example.org\n"
                f"Date: Sat, 26 Dec 2026 12:0{index}:00 +0000\n"
                f"Message-ID: <{mid}>\nSubject: Update {index}\n"
                + (f"In-Reply-To: <{parent}>\nReferences: <{parent}>\n" if parent else "")
                + "\nBody\n"
            )
        subprocess.run([args.notmuch, "--config", str(notmuch_config), "new"], check=True,
                       stdout=subprocess.DEVNULL)
        snapshot = json.loads(run("refresh", "--json"))
        assert len(snapshot) == 1, snapshot
        assert {m["id"] for m in snapshot[0]["messages"]} == {
            "root@example.org", "reply@example.org"
        }, snapshot
        assert run("index", "reply@example.org").startswith("[T] ")
        assert not run("index", "unrelated@example.org").startswith("[T] ")
        assert "Taskmail-Task: task-1 -- Deploy [thread]" in run(
            "display", input="Message-ID: <reply@example.org>\n\nBody\n"
        )
        slug = run("reference", "uid:task-1", "--message-id", "reply@example.org").strip()
        assert slug.startswith("n-"), slug
        assert run("reference", "uid:task-1", "--message-id", "reply@example.org").strip() == slug
        run("open", slug)
        opened = json.loads(mutt_log.read_text())
        assert len(opened["messages"]) == 2, opened
        assert any("reply@example" in argument for argument in opened["arguments"]), opened
        run("link", "uid:task-1", "--message-id", "reply@example.org")
        run("unlink", "uid:task-1", "--thread", "--message-id", "reply@example.org")
        assert "X-TASK-MAIL-MESSAGE-ID" not in task.read_text()
        assert not run("index", "root@example.org").startswith("[T] ")
        print("Real notmuch thread resolution, cache refresh, and thread unlink passed.")


if __name__ == "__main__":
    main()
