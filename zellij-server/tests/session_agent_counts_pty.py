"""Run with python3 session_agent_counts_pty.py /path/to/vc-frame on Unix."""

import os
from pathlib import Path
import re
import shutil
import subprocess
import sys
import tempfile
import time


def check(binary: Path, positive: bool) -> None:
    with tempfile.TemporaryDirectory(dir="/tmp", prefix="fleet-") as tmp:
        root = Path(tmp)
        env = dict(PATH="/usr/bin:/bin", SHELL="/bin/sh", TERM="xterm-256color")
        for key in ("HOME", "TMPDIR", "XDG_CONFIG_HOME", "XDG_CACHE_HOME",
                    "XDG_DATA_HOME", "XDG_RUNTIME_DIR", "XDG_STATE_HOME",
                    "VIBECRAFTED_HOME", "VIBECRAFTED_CONTROL_PLANE",
                    "VC_FRAME_SOCKET_DIR", "VC_FRAME_CONFIG_DIR"):
            path = root / key.lower()
            path.mkdir()
            env[key] = str(path)
        env["ZELLIJ_SOCKET_DIR"] = env["VC_FRAME_SOCKET_DIR"]

        def run(*args: str) -> str:
            return subprocess.check_output(
                [binary, *args], cwd=root, env=env, text=True, timeout=30
            )

        # A harmless local stand-in, never a real provider or an authenticated CLI.
        (root / "bin").mkdir()
        fake = root / "bin" / "codex"
        fake.symlink_to(shutil.which("sleep", path=env["PATH"]))
        (root / "codex").touch()
        tail = shutil.which("tail", path=env["PATH"])
        second = fake if positive else shutil.which("sleep", path=env["PATH"])
        layout = root / "test.kdl"
        layout.write_text(f'''layout {{
    pane command="{tail}" {{
        args "-f" "codex"
    }}
    pane command="{second}" {{
        args "120"
    }}
}}
''')
        name = root.name
        run("--layout", str(layout), "attach", "-b", name)
        try:
            # Wait for the actual pane metadata. An empty cache also reports zero.
            deadline = time.monotonic() + 30
            while time.monotonic() < deadline:
                if any(f"{tail} -f codex" in data and f"{second} 120" in data
                       for path in root.rglob("session-metadata.kdl")
                       for data in [path.read_text()]):
                    break
                time.sleep(0.25)
            else:
                raise AssertionError("missing fixture metadata")
            line = re.sub(r"\x1b\[[0-9;]*m", "", run("ls")).strip()
            print(line)
            assert line.startswith(name), line
            if positive:
                assert "1 agent (1 alive)" in line, line
            else:
                assert "agent" not in line, line
            assert run("ls", "-s").strip() == name
            assert run("ls", "-n").startswith(name + " [Created ")
        finally:
            run("kill-session", name)


if __name__ == "__main__":
    for case in (False, True):
        check(Path(sys.argv[1]).resolve(), case)
