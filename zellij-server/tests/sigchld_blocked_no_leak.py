"""Regression test: launching vc-frame with SIGCHLD/SIGINT/SIGTERM blocked
must still deliver status-bar RunCommand telemetry and must not leak zombie
children or pipe FDs.

Run with: python3 zellij-server/tests/sigchld_blocked_no_leak.py /path/to/vc-frame
"""

from pathlib import Path
import errno
import fcntl
import os
import pty
import re
import select
import shutil
import signal
import struct
import subprocess
import sys
import tempfile
import termios
import time


BLOCKED_SIGNALS = {signal.SIGCHLD, signal.SIGINT, signal.SIGTERM}
ANSI_RE = re.compile(r"\x1b(?:\[[0-?]*[ -/]*[@-~]|\][^\x07\x1b]*(?:\x07|\x1b\\)|[PX^_].*?\x1b\\|[@-Z\\-_])")
TELEMETRY_RE = re.compile(r"(?:CPU\s+\d+%|MEM\s+[\d.]+/\s*\d+G)")


def make_blocker(ignore_sigchld: bool = False):
    def _configure_signals() -> None:
        os.setsid()
        signal.pthread_sigmask(signal.SIG_BLOCK, BLOCKED_SIGNALS)
        if ignore_sigchld:
            signal.signal(signal.SIGCHLD, signal.SIG_IGN)

    return _configure_signals


def find_server_pid(session_name: str, socket_dir: Path) -> int | None:
    output = subprocess.check_output(
        ["ps", "-ax", "-o", "pid=,command="], text=True, timeout=10
    )
    matches = []
    for line in output.splitlines():
        parts = line.strip().split(None, 1)
        if len(parts) != 2:
            continue
        pid_str, command = parts
        if "--server" in command and str(socket_dir) in command and session_name in command:
            matches.append(int(pid_str))
    return matches[0] if len(matches) == 1 else None


def count_zombie_children(parent_pid: int) -> int:
    output = subprocess.check_output(
        ["ps", "-ax", "-o", "pid=,ppid=,state="], text=True, timeout=10
    )
    zombies = 0
    for line in output.splitlines():
        parts = line.split()
        if len(parts) != 3:
            continue
        _pid_str, ppid_str, state = parts
        if ppid_str == str(parent_pid) and state.startswith("Z"):
            zombies += 1
    return zombies


def count_pipe_fds(pid: int) -> int:
    proc_fd = Path(f"/proc/{pid}/fd")
    if proc_fd.is_dir():
        count = 0
        for entry in proc_fd.iterdir():
            try:
                if os.readlink(entry).startswith("pipe:"):
                    count += 1
            except OSError:
                continue
        return count

    lsof = shutil.which("lsof") or "/usr/sbin/lsof"
    result = subprocess.run(
        [lsof, "-n", "-P", "-a", "-p", str(pid)],
        capture_output=True,
        text=True,
        timeout=10,
        check=False,
    )
    return sum(1 for line in result.stdout.splitlines()[1:] if " PIPE " in line)


def check_sigblk_if_linux(pid: int) -> None:
    status_path = Path(f"/proc/{pid}/status")
    if not status_path.is_file():
        return
    for line in status_path.read_text().splitlines():
        if line.startswith("SigBlk:"):
            sigblk = int(line.split()[1], 16)
            for sig in BLOCKED_SIGNALS:
                assert (sigblk & (1 << (sig.value - 1))) == 0, (
                    f"{sig.name} remained blocked in server SigBlk={sigblk:#x}"
                )
            return
    raise AssertionError(f"SigBlk missing from {status_path}")


def drain_pty(master_fd: int, buf: bytearray, timeout: float = 0.1) -> None:
    deadline = time.monotonic() + timeout
    while True:
        remaining = deadline - time.monotonic()
        if remaining <= 0:
            break
        readable, _, _ = select.select([master_fd], [], [], remaining)
        if not readable:
            break
        try:
            chunk = os.read(master_fd, 65536)
        except OSError as exc:
            if exc.errno in (errno.EIO, errno.EBADF):
                break
            raise
        if not chunk:
            break
        if b"\x1b[?6n" in chunk:
            try:
                os.write(master_fd, b"\x1b[?1;1R")
            except OSError:
                pass
        if b"\x1b[6n" in chunk:
            try:
                os.write(master_fd, b"\x1b[1;1R")
            except OSError:
                pass
        buf.extend(chunk)
        # Keep a rolling 256 KiB window of raw terminal bytes.
        if len(buf) > 262144:
            del buf[:-262144]


def run_case(binary: Path, *, label: str, ignore_sigchld: bool) -> None:
    with tempfile.TemporaryDirectory(
        dir="/tmp", prefix="sigchld-", ignore_cleanup_errors=True
    ) as tmp:
        root = Path(tmp)
        env = dict(
            PATH="/usr/bin:/bin:/usr/sbin:/sbin",
            SHELL="/bin/sh",
            TERM="xterm-256color",
        )
        for key in (
            "HOME",
            "TMPDIR",
            "XDG_CONFIG_HOME",
            "XDG_CACHE_HOME",
            "XDG_DATA_HOME",
            "XDG_RUNTIME_DIR",
            "XDG_STATE_HOME",
            "VIBECRAFTED_HOME",
            "VIBECRAFTED_CONTROL_PLANE",
            "VC_FRAME_SOCKET_DIR",
            "VC_FRAME_CONFIG_DIR",
        ):
            path = root / key.lower()
            path.mkdir()
            env[key] = str(path)
        env["ZELLIJ_SOCKET_DIR"] = env["VC_FRAME_SOCKET_DIR"]
        socket_dir = Path(env["VC_FRAME_SOCKET_DIR"])

        config = root / "config.kdl"
        config.write_text(
            'default_shell "/bin/sh"\n'
            'default_mode "locked"\n'
            "show_startup_tips false\n"
            "show_release_notes false\n"
            "session_serialization false\n"
            "auto_lock_after_seconds 0\n"
        )
        sleep = shutil.which("sleep", path=env["PATH"])
        layout = root / "test.kdl"
        layout.write_text(
            f"""layout {{
    pane command="{sleep}" {{
        args "120"
    }}
    pane size=1 borderless=true {{
        plugin location="status-bar"
    }}
}}
"""
        )
        name = root.name
        master_fd, slave_fd = pty.openpty()
        fcntl.ioctl(master_fd, termios.TIOCSWINSZ, struct.pack("HHHH", 40, 120, 0, 0))
        client_proc = None
        server_pid = None
        raw_buf = bytearray()
        try:
            client_proc = subprocess.Popen(
                [
                    str(binary),
                    "--config",
                    str(config),
                    "--new-session-with-layout",
                    str(layout),
                    "--session",
                    name,
                ],
                cwd=root,
                env=env,
                stdin=slave_fd,
                stdout=slave_fd,
                stderr=slave_fd,
                close_fds=True,
                preexec_fn=make_blocker(ignore_sigchld=ignore_sigchld),
            )
            os.close(slave_fd)
            slave_fd = -1

            deadline = time.monotonic() + 30.0
            last_poke = 0.0
            poke_toggle = False
            telemetry_match = None
            while time.monotonic() < deadline:
                drain_pty(master_fd, raw_buf, timeout=0.2)
                if server_pid is None:
                    server_pid = find_server_pid(name, socket_dir)
                now = time.monotonic()
                if server_pid is not None and now - last_poke >= 2.0:
                    last_poke = now
                    poke_toggle = not poke_toggle
                    rows, cols = (41, 121) if poke_toggle else (40, 120)
                    fcntl.ioctl(
                        master_fd,
                        termios.TIOCSWINSZ,
                        struct.pack("HHHH", rows, cols, 0, 0),
                    )
                    if client_proc.poll() is None:
                        os.kill(client_proc.pid, signal.SIGWINCH)
                plain = ANSI_RE.sub("", raw_buf.decode("utf-8", errors="replace"))
                telemetry_match = TELEMETRY_RE.search(plain)
                if telemetry_match and server_pid is not None:
                    break
                if client_proc.poll() is not None:
                    raise AssertionError(
                        f"PTY client exited early with rc={client_proc.returncode}; "
                        f"tail={plain[-400:]!r}"
                    )

            if server_pid is None:
                plain = ANSI_RE.sub("", raw_buf.decode("utf-8", errors="replace"))
                raise AssertionError(
                    f"server process did not appear for session {name!r} under {socket_dir}; "
                    f"tail={plain[-400:]!r}"
                )

            if not telemetry_match:
                zombies = count_zombie_children(server_pid)
                pipes = count_pipe_fds(server_pid)
                plain = ANSI_RE.sub("", raw_buf.decode("utf-8", errors="replace"))
                raise AssertionError(
                    f"[{label}] status-bar RunCommand telemetry (CPU/MEM) did not arrive within 30s "
                    f"(server_pid={server_pid} zombies={zombies} pipes={pipes}); "
                    f"tail={plain[-400:]!r}"
                )

            check_sigblk_if_linux(server_pid)
            zombies_first = count_zombie_children(server_pid)
            pipes_first = count_pipe_fds(server_pid)
            assert zombies_first == 0, (
                f"expected 0 zombies after first telemetry sample, got {zombies_first}"
            )

            # Wait through at least one additional 5s status-bar telemetry tick.
            tick_deadline = time.monotonic() + 6.0
            while time.monotonic() < tick_deadline:
                drain_pty(master_fd, raw_buf, timeout=0.25)

            zombies_second = count_zombie_children(server_pid)
            pipes_second = count_pipe_fds(server_pid)
            assert zombies_second == 0, (
                f"expected 0 zombies after second telemetry tick, got {zombies_second}"
            )
            assert pipes_second < 32, (
                f"excessive PIPE FDs held by server: {pipes_second}"
            )
            assert pipes_second <= pipes_first + 2, (
                f"PIPE FD leak detected: initial={pipes_first}, later={pipes_second}"
            )
            print(
                f"OK [{label}] server_pid={server_pid} telemetry={telemetry_match.group(0)!r} "
                f"zombies={zombies_first}->{zombies_second} "
                f"pipes={pipes_first}->{pipes_second}"
            )
        finally:
            if slave_fd != -1:
                try:
                    os.close(slave_fd)
                except OSError:
                    pass
            if client_proc is not None and client_proc.poll() is None:
                client_proc.terminate()
                try:
                    client_proc.wait(timeout=3)
                except subprocess.TimeoutExpired:
                    client_proc.kill()
                    client_proc.wait(timeout=3)
            try:
                os.close(master_fd)
            except OSError:
                pass
            subprocess.run(
                [str(binary), "delete-session", "--force", name],
                cwd=root,
                env=env,
                timeout=15,
                check=False,
                stdout=subprocess.DEVNULL,
                stderr=subprocess.DEVNULL,
            )
            if server_pid is not None:
                wait_deadline = time.monotonic() + 5.0
                while time.monotonic() < wait_deadline:
                    try:
                        os.kill(server_pid, 0)
                    except ProcessLookupError:
                        break
                    time.sleep(0.1)
                else:
                    try:
                        os.kill(server_pid, signal.SIGKILL)
                    except ProcessLookupError:
                        pass


def main(binary: Path) -> None:
    run_case(binary, label="sig_block", ignore_sigchld=False)
    run_case(binary, label="sig_block+sig_ign", ignore_sigchld=True)


if __name__ == "__main__":
    main(Path(sys.argv[1]).resolve())
