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
        # Replace only the viewer: capture the prepared view and arguments without opening a real terminal.
        mutt.write_text(
            "#!/usr/bin/env python3\nimport json, sys\nfrom pathlib import Path\n"
            "view = Path(sys.argv[sys.argv.index('-f') + 1])\n"
            f"Path({str(mutt_log)!r}).write_text(json.dumps({{"
            "'arguments': sys.argv[1:], "
            "'symlinks': all(p.is_symlink() for p in (view / 'cur').iterdir()), "
            "'messages': [p.read_text() for p in (view / 'cur').iterdir()]"
            "}))\n"
        )
        mutt.chmod(0o700)
        identity = directory / "identities.muttrc"
        identity.write_text("set from='me@example.org'\nalternates '^alias@example[.]org$'\n")
        notification_log = directory / "notifications.jsonl"
        notification_failure = directory / "fail-notifications"
        notify = directory / "notify-send"
        notify.write_text(
            "#!/usr/bin/env python3\nimport json, sys\nfrom pathlib import Path\n"
            f"if Path({str(notification_failure)!r}).exists(): sys.exit(1)\n"
            f"with Path({str(notification_log)!r}).open('a') as stream:\n"
            "    stream.write(json.dumps(sys.argv[1:]) + '\\n')\n"
        )
        notify.chmod(0o700)
        config.write_text(
            "[profiles.default]\nsent_query = 'tag:sent'\n"
            f"task_dirs = [{json.dumps(str(tasks))}]\n"
            f"cache = {json.dumps(str(directory / 'cache.sqlite3'))}\n"
            f"state = {json.dumps(str(directory / 'state.sqlite3'))}\n"
            f"notmuch = {json.dumps(args.notmuch)}\n"
            f"notmuch_config = {json.dumps(str(notmuch_config))}\n"
            f"mutt = {json.dumps(str(mutt))}\n"
            f"identity_file = {json.dumps(str(identity))}\n"
            f"notify_send = {json.dumps(str(notify))}\n"
        )

        def run(*arguments, input=None):
            return subprocess.check_output(
                [binary, "--config", str(config), *arguments], input=input, text=True
            )

        for operation, payload in [
            (["mutt-index", "root@example.org"], None),
            (["display"], "Message-ID: <root@example.org>\n\nUnchanged body\n"),
        ]:
            failed = subprocess.run(
                [binary, "--config", str(config), "--profile", "missing", *operation],
                input=payload, capture_output=True, text=True,
            )
            assert failed.returncode == 1 and "unknown profile: missing" in failed.stderr
            if payload is not None:
                assert failed.stdout == payload

        def add(mid, parent=None, sender="other@example.org", headers=""):
            index = len(list((mail / "new").iterdir()))
            (mail / "new" / str(index)).write_text(
                f"From: Sender <{sender}>\nTo: me@example.org\n"
                f"Date: Sat, 26 Dec 2026 12:{index:02}:00 +0000\n"
                f"Message-ID: <{mid}>\nSubject: Update {index}\n"
                + (f"In-Reply-To: <{parent}>\nReferences: <{parent}>\n" if parent else "")
                + headers
                + "\nBody\n"
            )
        def notmuch(*arguments):
            subprocess.run([args.notmuch, "--config", str(notmuch_config), *arguments],
                           check=True, stdout=subprocess.DEVNULL)

        def notifications():
            return [json.loads(line) for line in notification_log.read_text().splitlines()] \
                if notification_log.exists() else []

        add("root@example.org")
        add("reply@example.org", "root@example.org")
        add("unrelated@example.org")
        notmuch("new")
        snapshot = json.loads(run("refresh", "--json"))
        assert len(snapshot) == 1, snapshot
        assert {m["id"] for m in snapshot[0]["messages"]} == {
            "root@example.org", "reply@example.org"
        }, snapshot
        assert run("mutt-index", "reply@example.org").startswith("[T] ")
        assert not run("mutt-index", "unrelated@example.org").startswith("[T] ")
        assert "Taskmail-Task: task-1 -- Deploy [thread]" in run(
            "display", input="Message-ID: <reply@example.org>\n\nBody\n"
        )
        slug = run("reference", "uid:task-1", "--message-id", "reply@example.org").strip()
        assert slug.startswith("n-"), slug
        assert run("reference", "uid:task-1", "--message-id", "reply@example.org").strip() == slug
        run("open", slug)
        opened = json.loads(mutt_log.read_text())
        assert "-R" in opened["arguments"], opened
        assert opened["symlinks"], opened
        assert len(opened["messages"]) == 2, opened
        assert any("reply@example" in argument for argument in opened["arguments"]), opened
        run("notify")
        assert notifications() == [], notifications()
        add("fresh@example.org", "reply@example.org")
        notmuch("new")
        assert "Would notify:" in run("notify", "--dry-run")
        assert notifications() == []
        run("notify")
        assert len(notifications()) == 1, notifications()
        assert notifications()[0][-2] == "New task email: Deploy"
        assert "Ref: n-" in notifications()[0][-1]
        run("notify")
        assert len(notifications()) == 1

        add("answered@example.org", "fresh@example.org")
        add("mine@example.org", "answered@example.org", "alias@example.org")
        add("sibling@example.org", "root@example.org")
        notmuch("new")
        notmuch("tag", "+sent", "--", "id:mine@example.org")
        run("notify")
        assert len(notifications()) == 2, notifications()

        add("retry@example.org", "mine@example.org")
        notmuch("new")
        notification_failure.touch()
        failed = subprocess.run(
            [binary, "--config", str(config), "notify"], capture_output=True, text=True
        )
        assert failed.returncode == 1 and "will retry" in failed.stderr, failed
        notification_failure.unlink()
        run("notify")
        assert len(notifications()) == 3

        add("early-sent@example.org", "late-incoming@example.org", "me@example.org")
        notmuch("new")
        notmuch("tag", "+sent", "--", "id:early-sent@example.org")
        run("notify")
        add("late-incoming@example.org", "root@example.org")
        notmuch("new")
        run("notify")
        assert len(notifications()) == 3, notifications()

        # Mutt drafts must not count as sent replies even without a sent-mail query.
        config.write_text(config.read_text().replace("sent_query = 'tag:sent'\n", ""))
        add("draft-parent@example.org", "root@example.org")
        add("mutt-draft@example.org", "draft-parent@example.org", "me@example.org",
            headers="X-Mutt-Fcc: =Sent\n")
        add("foreign-draft@example.org", "root@example.org",
            headers="x-mutt-references: <root@example.org>\n")
        notmuch("new")
        run("notify")
        assert len(notifications()) == 4, notifications()
        messages = {m["id"]: m for m in json.loads(run("refresh", "--json"))[0]["messages"]}
        assert messages["mutt-draft@example.org"]["draft"]
        assert messages["foreign-draft@example.org"]["draft"]
        assert not messages["draft-parent@example.org"]["draft"]

        # A real sent copy with the draft's Message-ID must win over the draft.
        add("copy-parent@example.org", "root@example.org")
        add("duplicate-reply@example.org", "copy-parent@example.org", "me@example.org",
            headers="X-Mutt-Fcc: =Sent\n")
        notmuch("new")
        messages = json.loads(run("refresh", "--json"))[0]["messages"]
        assert next(m for m in messages if m["id"] == "duplicate-reply@example.org")["draft"]
        add("duplicate-reply@example.org", "copy-parent@example.org", "me@example.org")
        notmuch("new")
        messages = json.loads(run("refresh", "--json"))[0]["messages"]
        assert not next(m for m in messages if m["id"] == "duplicate-reply@example.org")["draft"]
        run("notify")
        assert len(notifications()) == 4, notifications()

        run("link", "uid:task-1", "--message-id", "reply@example.org")
        run("unlink", "uid:task-1", "--thread", "--message-id", "reply@example.org")
        assert "X-TASK-MAIL-MESSAGE-ID" not in task.read_text()
        assert not run("mutt-index", "root@example.org").startswith("[T] ")
        print("Real notmuch linking, navigation, notifications, suppression, and retry passed.")


if __name__ == "__main__":
    main()
