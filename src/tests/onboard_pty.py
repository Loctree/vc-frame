#!/usr/bin/env python3
"""PTY proof for `vc-frame onboard`: first run, finish, second run, cancel.

Keystrokes (dialoguer SimpleTheme Confirm/Select):
  Enter  — accept default (Continue / grayscale / Finish)
  n+Enter — cancel a Confirm (writes nothing)

First-launch starts an isolated session on a private socket dir and then
terminates it. It never points at the live operator socket.
"""

from __future__ import annotations

import errno
import fcntl
import os
import pty
import select
import signal
import struct
import subprocess
import sys
import tempfile
import termios
import time
from pathlib import Path


def _bin() -> str:
    path = os.environ.get("VC_FRAME_BIN")
    if not path:
        raise SystemExit("VC_FRAME_BIN is required")
    return path


def _set_winsize(fd: int, rows: int = 24, cols: int = 100) -> None:
    packed = struct.pack("HHHH", rows, cols, 0, 0)
    fcntl.ioctl(fd, termios.TIOCSWINSZ, packed)


def _spawn(args: list[str], env: dict[str, str]) -> tuple[int, int]:
    pid, master = pty.fork()
    if pid == 0:
        os.execvpe(args[0], args, env)
    _set_winsize(master)
    return pid, master


def _read_until(master: int, needles: list[str], timeout: float, collected: list[str]) -> str:
    deadline = time.time() + timeout
    buf = ""
    while time.time() < deadline:
        remain = deadline - time.time()
        ready, _, _ = select.select([master], [], [], max(0.05, remain))
        if not ready:
            continue
        try:
            chunk = os.read(master, 4096)
        except OSError as exc:
            if exc.errno == errno.EIO:
                break
            raise
        if not chunk:
            break
        text = chunk.decode("utf-8", "replace")
        buf += text
        collected.append(text)
        if any(needle in buf for needle in needles):
            return buf
    raise AssertionError(
        "timed out waiting for {needles!r}\n--- output ---\n{out}".format(
            needles=needles, out="".join(collected)
        )
    )


def _drain(master: int, seconds: float, collected: list[str]) -> None:
    deadline = time.time() + seconds
    while time.time() < deadline:
        ready, _, _ = select.select([master], [], [], 0.1)
        if not ready:
            continue
        try:
            chunk = os.read(master, 4096)
        except OSError:
            return
        if not chunk:
            return
        collected.append(chunk.decode("utf-8", "replace"))


def _write(master: int, data: str) -> None:
    os.write(master, data.encode("utf-8"))


def _wait(pid: int, timeout: float) -> int:
    deadline = time.time() + timeout
    while time.time() < deadline:
        waited, status = os.waitpid(pid, os.WNOHANG)
        if waited == pid:
            if os.WIFEXITED(status):
                return os.WEXITSTATUS(status)
            return 1
        time.sleep(0.05)
    os.kill(pid, signal.SIGTERM)
    time.sleep(0.2)
    try:
        os.kill(pid, signal.SIGKILL)
    except OSError:
        pass
    os.waitpid(pid, 0)
    raise AssertionError("process did not exit")


def _isolated_env(scratch: str) -> dict[str, str]:
    root = Path(scratch)
    env = {key: os.environ[key] for key in ("PATH", "USER", "LOGNAME", "LANG") if key in os.environ}
    env.update(TERM="xterm-256color", COLORTERM="truecolor", SHELL="/bin/sh")
    env["CLICOLOR"] = "0"
    env["NO_COLOR"] = "1"
    for key in (
        "HOME",
        "TMPDIR",
        "XDG_CONFIG_HOME",
        "XDG_CACHE_HOME",
        "XDG_DATA_HOME",
        "XDG_STATE_HOME",
        "XDG_RUNTIME_DIR",
        "VIBECRAFTED_HOME",
        "VIBECRAFTED_CONTROL_PLANE",
        "VC_FRAME_CONFIG_DIR",
    ):
        path = root / key.lower()
        path.mkdir(parents=True, exist_ok=True)
        env[key] = str(path)
    # macOS sockaddr_un is 104 bytes. Keep the socket root under /tmp, never
    # the long Darwin TMPDIR, and never the live /tmp/vc-frame-$UID tree.
    socket_dir = Path(tempfile.mkdtemp(prefix="vco", dir="/tmp"))
    env["VC_FRAME_SOCKET_DIR"] = str(socket_dir)
    env["ZELLIJ_SOCKET_DIR"] = str(socket_dir)
    env.pop("VC_FRAME", None)
    env.pop("ZELLIJ", None)
    env.pop("VC_FRAME_SESSION_NAME", None)
    env.pop("ZELLIJ_SESSION_NAME", None)
    config_dir = Path(env["VC_FRAME_CONFIG_DIR"])
    (config_dir / "config.kdl").write_text(
        'default_shell "/bin/sh"\n'
        "show_startup_tips false\n"
        "show_release_notes false\n"
        "session_serialization false\n"
        "auto_lock_after_seconds 0\n"
    )
    return env


def _finish_wizard(master: int, collected: list[str]) -> None:
    _read_until(master, ["What this is", "Continue?"], 8, collected)
    _write(master, "\r")
    _read_until(master, ["How it works"], 8, collected)
    _write(master, "\r")
    _read_until(master, ["Theme", "User preference"], 8, collected)
    _write(master, "\r")  # grayscale
    for _ in range(4):
        time.sleep(0.15)
        _write(master, "\r")
    _read_until(master, ["Finish", "Quick start"], 8, collected)
    _write(master, "\r")
    _drain(master, 1.5, collected)


def _reap(pid: int, timeout: float) -> None:
    deadline = time.time() + timeout
    while time.time() < deadline:
        waited, _status = os.waitpid(pid, os.WNOHANG)
        if waited == pid:
            return
        time.sleep(0.05)
    try:
        os.kill(pid, signal.SIGKILL)
    except OSError:
        pass
    deadline = time.time() + 2
    while time.time() < deadline:
        waited, _status = os.waitpid(pid, os.WNOHANG)
        if waited == pid:
            return
        time.sleep(0.05)


def _stop_isolated(bin_path: str, env: dict[str, str], pid: int, master: int) -> None:
    try:
        os.kill(pid, signal.SIGTERM)
    except OSError:
        pass
    _reap(pid, 3)
    try:
        os.close(master)
    except OSError:
        pass
    socket_dir = Path(env["VC_FRAME_SOCKET_DIR"]).resolve()
    live_default = Path("/tmp") / f"vc-frame-{os.getuid()}"
    if socket_dir == live_default.resolve() or str(live_default) in str(socket_dir):
        raise AssertionError(f"refusing to kill sessions on live socket dir {socket_dir}")
    subprocess.run(
        [bin_path, "delete-all-sessions", "-y", "--force"],
        env=env,
        capture_output=True,
        timeout=8,
        check=False,
    )
    time.sleep(0.2)
    if socket_dir.exists() and socket_dir.name.startswith("vco"):
        subprocess.run(["/bin/rm", "-rf", str(socket_dir)], check=False)


def test_finish(bin_path: str) -> None:
    with tempfile.TemporaryDirectory(
        prefix="vc-frame-onboard-", ignore_cleanup_errors=True
    ) as tmp:
        env = _isolated_env(tmp)
        pid, master = _spawn([bin_path, "--config-dir", env["VC_FRAME_CONFIG_DIR"], "onboard"], env)
        collected: list[str] = []
        try:
            _finish_wizard(master, collected)
            status = _wait(pid, 8)
        finally:
            try:
                os.close(master)
            except OSError:
                pass
        out = "".join(collected)
        if status != 0:
            raise AssertionError(f"onboard finish exited {status}\n{out}")
        prefs = os.path.join(env["VC_FRAME_CONFIG_DIR"], "config.toml")
        if not os.path.isfile(prefs):
            raise AssertionError(f"finish did not write {prefs}\n{out}")
        text = open(prefs, encoding="utf-8").read()
        if "completed = true" not in text:
            raise AssertionError(f"missing completed marker\n{text}")
        if 'theme = "grayscale"' not in text:
            raise AssertionError(f"expected grayscale default\n{text}")


def test_cancel(bin_path: str) -> None:
    with tempfile.TemporaryDirectory(
        prefix="vc-frame-onboard-", ignore_cleanup_errors=True
    ) as tmp:
        env = _isolated_env(tmp)
        pid, master = _spawn([bin_path, "--config-dir", env["VC_FRAME_CONFIG_DIR"], "onboard"], env)
        collected: list[str] = []
        try:
            _read_until(master, ["What this is", "Continue?"], 8, collected)
            _write(master, "n\r")
            _drain(master, 1.5, collected)
            status = _wait(pid, 8)
        finally:
            try:
                os.close(master)
            except OSError:
                pass
        out = "".join(collected)
        if status != 0:
            raise AssertionError(f"onboard cancel exited {status}\n{out}")
        prefs = os.path.join(env["VC_FRAME_CONFIG_DIR"], "config.toml")
        if os.path.exists(prefs):
            raise AssertionError(f"cancel wrote {prefs}\n{out}")
        if "Cancelled" not in out and "Nothing was written" not in out:
            raise AssertionError(f"cancel was not explained\n{out}")


def test_second_run(bin_path: str) -> None:
    with tempfile.TemporaryDirectory(
        prefix="vc-frame-onboard-", ignore_cleanup_errors=True
    ) as tmp:
        env = _isolated_env(tmp)
        pid, master = _spawn([bin_path, "--config-dir", env["VC_FRAME_CONFIG_DIR"], "onboard"], env)
        collected: list[str] = []
        try:
            _finish_wizard(master, collected)
            status = _wait(pid, 8)
        finally:
            os.close(master)
        if status != 0:
            raise AssertionError("first finish failed")
        first = open(os.path.join(env["VC_FRAME_CONFIG_DIR"], "config.toml"), encoding="utf-8").read()
        pid, master = _spawn([bin_path, "--config-dir", env["VC_FRAME_CONFIG_DIR"], "onboard"], env)
        collected = []
        try:
            _read_until(master, ["What this is", "Continue?"], 8, collected)
            _write(master, "n\r")
            _drain(master, 1.5, collected)
            status = _wait(pid, 8)
        finally:
            os.close(master)
        if status != 0:
            raise AssertionError(f"second-run cancel exited {status}")
        second = open(os.path.join(env["VC_FRAME_CONFIG_DIR"], "config.toml"), encoding="utf-8").read()
        if first != second:
            raise AssertionError("second-run cancel mutated config.toml")


def test_first_launch_offer(bin_path: str) -> None:
    with tempfile.TemporaryDirectory(
        prefix="vc-frame-onboard-", ignore_cleanup_errors=True
    ) as tmp:
        env = _isolated_env(tmp)
        pid, master = _spawn([bin_path], env)
        collected: list[str] = []
        try:
            _read_until(master, ["first run", "What this is", "wizard"], 12, collected)
            _write(master, "n\r")
            _drain(master, 1.0, collected)
            out = "".join(collected)
            if "Skipping onboarding" not in out and "Nothing was written" not in out:
                raise AssertionError(f"first-run skip was not explained\n{out}")
        finally:
            _stop_isolated(bin_path, env, pid, master)
        prefs = os.path.join(env["VC_FRAME_CONFIG_DIR"], "config.toml")
        if os.path.exists(prefs):
            raise AssertionError(f"first-run skip wrote config.toml\n{''.join(collected)}")


def test_first_launch_finish_starts_workspace(bin_path: str) -> None:
    with tempfile.TemporaryDirectory(
        prefix="vc-frame-onboard-", ignore_cleanup_errors=True
    ) as tmp:
        env = _isolated_env(tmp)
        pid, master = _spawn([bin_path], env)
        collected: list[str] = []
        try:
            _read_until(master, ["first run", "wizard"], 12, collected)
            _write(master, "\r")
            _finish_wizard(master, collected)
            out = "".join(collected)
            if "Preferences saved" not in out and "Starting the workspace" not in out:
                _read_until(
                    master,
                    ["Starting the workspace", "Preferences saved"],
                    8,
                    collected,
                )
            _drain(master, 0.8, collected)
            out = "".join(collected)
            if "IPC socket path is too long" in out:
                raise AssertionError(f"isolated socket path overflowed\n{out}")
        finally:
            _stop_isolated(bin_path, env, pid, master)
        prefs = os.path.join(env["VC_FRAME_CONFIG_DIR"], "config.toml")
        if not os.path.isfile(prefs):
            raise AssertionError(f"first-run finish did not write {prefs}\n{''.join(collected)}")
        text = open(prefs, encoding="utf-8").read()
        if "completed = true" not in text:
            raise AssertionError(f"missing completed marker\n{text}")


def main() -> int:
    bin_path = _bin()
    cases = os.environ.get("VC_FRAME_ONBOARD_PTY_CASE", "all")
    if cases in ("all", "cancel"):
        print("pty: cancel", flush=True)
        test_cancel(bin_path)
    if cases in ("all", "finish"):
        print("pty: finish", flush=True)
        test_finish(bin_path)
    if cases in ("all", "second"):
        print("pty: second-run", flush=True)
        test_second_run(bin_path)
    if cases in ("all", "first_skip"):
        print("pty: first-launch skip", flush=True)
        test_first_launch_offer(bin_path)
    if cases in ("all", "first_finish"):
        print("pty: first-launch finish", flush=True)
        test_first_launch_finish_starts_workspace(bin_path)
    print("onboard PTY: cancel, finish, second-run, first-launch offer+finish ok")
    return 0


if __name__ == "__main__":
    sys.exit(main())
