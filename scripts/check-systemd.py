#!/usr/bin/env python3
"""Lint deployment contracts and parse units without installing or activating them."""

import configparser
import os
from pathlib import Path
import subprocess
import tempfile


def read_unit(path):
    unit = configparser.ConfigParser(interpolation=None, strict=False)
    unit.optionxform = str
    unit.read(path)
    return unit


def main():
    project = Path(__file__).resolve().parents[1]
    units = project / "contrib/systemd/user"
    for name, command in (
        ("taskmail-notify", "notify"),
        ("taskmail-refresh", "refresh"),
        ("taskmail-notify@", "--profile %i notify"),
        ("taskmail-refresh@", "--profile %i refresh"),
    ):
        unit = read_unit(units / f"{name}.service")
        service = unit["Service"]
        assert service["Type"] == "oneshot", name
        assert service["ExecStart"] == f"/usr/bin/env taskmailctl {command}", name
        assert service["EnvironmentFile"] == "-%E/taskmail/environment", name
        assert service["UMask"] == "0077", name
        assert service["NoNewPrivileges"] == "yes", name
        environment_lines = {
            line for line in (units / f"{name}.service").read_text().splitlines()
            if line.startswith("Environment=")
        }
        assert environment_lines == {
            'Environment="PATH=%h/.local/bin:%h/.cargo/bin:/usr/local/bin:/usr/bin:/bin"',
            'Environment="TASKMAIL_CONFIG=%E/taskmail/config.toml"',
        }, name
        assert "Restart" not in service, name
        assert "RemainAfterExit" not in service, name
        assert "Install" not in unit, name
    timer = read_unit(units / "taskmail-notify.timer")
    assert timer["Timer"]["Unit"] == "taskmail-notify.service"
    assert timer["Timer"]["OnActiveSec"] == "1min"
    assert timer["Timer"]["OnUnitInactiveSec"] == "2min"
    assert timer["Unit"]["PartOf"] == "graphical-session.target"
    assert timer["Install"]["WantedBy"] == "graphical-session.target"

    root = project / "tmp"
    root.mkdir(exist_ok=True)
    with tempfile.TemporaryDirectory(dir=root) as temporary:
        directory = Path(temporary)
        for source in units.iterdir():
            # Instantiate templates without relying on newer verifier flags.
            (directory / source.name.replace("@.", "@work.")).write_bytes(source.read_bytes())
        # Only dependency stubs are needed for offline parsing; never load the
        # current user's actual units, run generators, or connect to their bus.
        for target in ("basic", "shutdown", "graphical-session", "timers"):
            (directory / f"{target}.target").write_text(
                f"[Unit]\nDescription=Isolated {target} target\nDefaultDependencies=no\n"
            )
        environment = dict(
            os.environ,
            SYSTEMD_UNIT_PATH=str(directory),
            XDG_RUNTIME_DIR=str(directory),
            XDG_CONFIG_HOME=str(directory),
        )
        subprocess.run(
            [
                "systemd-analyze", "--user", "--generators=no", "--man=no",
                "--recursive-errors=yes", "verify",
                *(str(directory / path.name.replace("@.", "@work.")) for path in sorted(units.iterdir())),
            ],
            env=environment,
            check=True,
        )
    print("systemd user services and timer pass offline validation.")


if __name__ == "__main__":
    main()
