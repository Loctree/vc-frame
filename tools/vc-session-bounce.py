#!/usr/bin/env python3
"""Graceful vc-frame session status, snapshot, and dead-agent resurrection helper.

Joins physical vc-frame session/pane state with x9bus audience bindings/leases
and Vibecrafted control-plane active_runs so operators can inspect live vs dead
agents per session, snapshot fleet recovery commands before a bounce, and
resurrect dead/exited agents via `vibecrafted resume`.
"""

from __future__ import annotations

import argparse
from datetime import datetime, timezone
import json
import os
from pathlib import Path
import re
import shlex
import stat
import subprocess
import sys
import tempfile
import urllib.error
import urllib.request
from typing import Any

STATUS_SCHEMA = "vc.session-bounce.status.v1"
SNAPSHOT_SCHEMA = "vc.session-bounce.snapshot.v1"

KNOWN_PROVIDERS = (
    "agy",
    "claude",
    "claude-code",
    "codex",
    "grok",
    "junie",
    "cursor",
    "kimi",
    "copilot",
    "omp",
)

PROVIDER_NORMALIZE = {
    "claude-code": "claude",
    "antigravity": "agy",
    "gemini": "agy",
}

BUSY_PROCESS_TOKENS = ("cargo", "rustc", "git", "pytest", "npm", "pnpm", "xcodebuild")

UUID_RE = re.compile(
    r"\b[0-9a-fA-F]{8}-[0-9a-fA-F]{4}-[0-9a-fA-F]{4}-[0-9a-fA-F]{4}-[0-9a-fA-F]{12}\b"
)
CREATED_RE = re.compile(
    r"^(?P<name>\S+)\s+\[Created\s+(?P<age>.+?)\s+ago\]\s*(?P<suffix>.*)$"
)
CHANNEL_BUS_RE = re.compile(r"channel-(?P<ch>\d+)\.jsonl$")


def utc_now_iso() -> str:
    return datetime.now(timezone.utc).strftime("%Y-%m-%dT%H:%M:%SZ")


def pid_is_alive(pid: int | None) -> bool:
    if not pid or pid <= 0:
        return False
    try:
        os.kill(pid, 0)
        return True
    except PermissionError:
        return True
    except OSError:
        return False


def normalize_provider(raw: str | None) -> str | None:
    if not raw:
        return None
    lowered = raw.strip().lower()
    lowered = PROVIDER_NORMALIZE.get(lowered, lowered)
    return lowered if lowered in KNOWN_PROVIDERS else None


def default_snapshot_path(home: Path | None = None) -> Path:
    base = home or Path.home()
    return base / ".vibecrafted/control_plane/session-bounce-snapshot.json"


def default_cache_session_info_dir(home: Path | None = None) -> Path | None:
    base = home or Path.home()
    candidates: list[Path] = []
    if sys.platform == "darwin":
        candidates.append(base / "Library/Caches/io.vetcoders.vc-frame")
    xdg_cache = os.environ.get("XDG_CACHE_HOME")
    if xdg_cache:
        candidates.append(Path(xdg_cache) / "vc-frame")
    candidates.append(base / ".cache/vc-frame")

    for root in candidates:
        if not root.is_dir():
            continue
        contract_dirs = sorted(
            root.glob("contract_version_*/session_info"),
            key=lambda p: p.stat().st_mtime if p.exists() else 0.0,
            reverse=True,
        )
        if contract_dirs:
            return contract_dirs[0]
    return None


def parse_list_sessions_output(raw: str) -> list[dict[str, Any]]:
    sessions: list[dict[str, Any]] = []
    for line in raw.splitlines():
        stripped = line.strip()
        if not stripped or stripped.startswith("No active "):
            continue
        match = CREATED_RE.match(stripped)
        if match:
            name = match.group("name")
            age = match.group("age").strip()
            suffix = match.group("suffix").strip()
        else:
            parts = stripped.split(None, 1)
            name = parts[0]
            age = ""
            suffix = parts[1] if len(parts) > 1 else ""
        exited = "EXITED" in suffix
        is_current = "(current)" in suffix
        sessions.append(
            {
                "name": name,
                "age": age,
                "exited": exited,
                "current": is_current,
            }
        )
    return sessions


def parse_session_metadata_kdl(text: str) -> dict[str, Any]:
    """Lightweight parser for vc-frame session-metadata.kdl panes and client counts."""
    tabs: dict[int, str] = {}
    panes: list[dict[str, Any]] = []
    connected_clients = 0
    web_client_count = 0

    in_tabs = False
    in_tab = False
    cur_tab: dict[str, Any] = {}
    in_panes = False
    in_pane = False
    cur_pane: dict[str, Any] = {}

    for raw_line in text.splitlines():
        line = raw_line.strip()
        if not line:
            continue
        if line == "tabs {":
            in_tabs = True
            continue
        if line == "panes {":
            in_panes = True
            continue
        if in_tabs:
            if line == "tab {":
                in_tab = True
                cur_tab = {}
                continue
            if line == "}" and in_tab:
                in_tab = False
                pos = cur_tab.get("position")
                if isinstance(pos, int):
                    tabs[pos] = str(cur_tab.get("name", f"Tab #{pos + 1}"))
                continue
            if line == "}":
                in_tabs = False
                continue
            if in_tab:
                _parse_kdl_kv(line, cur_tab)
            continue

        if in_panes:
            if line == "pane {":
                in_pane = True
                cur_pane = {}
                continue
            if line == "}" and in_pane:
                in_pane = False
                panes.append(cur_pane)
                continue
            if line == "}":
                in_panes = False
                continue
            if in_pane:
                _parse_kdl_kv(line, cur_pane)
            continue

        top_kv: dict[str, Any] = {}
        _parse_kdl_kv(line, top_kv)
        if "connected_clients" in top_kv and isinstance(top_kv["connected_clients"], int):
            connected_clients = top_kv["connected_clients"]
        if "web_client_count" in top_kv and isinstance(top_kv["web_client_count"], int):
            web_client_count = top_kv["web_client_count"]

    for pane in panes:
        tab_pos = pane.get("tab_position")
        if isinstance(tab_pos, int) and tab_pos in tabs:
            pane.setdefault("tab_name", tabs[tab_pos])

    return {
        "connected_clients": connected_clients,
        "web_client_count": web_client_count,
        "tabs": tabs,
        "panes": panes,
    }


def _parse_kdl_kv(line: str, out: dict[str, Any]) -> None:
    parts = line.split(None, 1)
    if len(parts) != 2:
        return
    key, raw_val = parts[0], parts[1].strip()
    if raw_val in ("true", "false"):
        out[key] = raw_val == "true"
        return
    if raw_val.startswith('"') and raw_val.endswith('"'):
        try:
            out[key] = json.loads(raw_val)
        except json.JSONDecodeError:
            out[key] = raw_val[1:-1]
        return
    if re.fullmatch(r"-?\d+", raw_val):
        out[key] = int(raw_val)
        return
    out[key] = raw_val


def parse_agent_command(
    terminal_command: str | None,
    title: str | None = None,
) -> dict[str, str | None] | None:
    """Extract agent provider, provider_session_id, and workspace root from pane command/title."""
    cmd = (terminal_command or "").strip()
    pane_title = (title or "").strip()
    if "vc-agent-workshop.py" in cmd and "launcher" in cmd:
        return None
    if pane_title.lower() == "launchpad":
        return None

    provider: str | None = None
    provider_session_id: str | None = None
    workspace: str | None = None

    if cmd:
        try:
            tokens = shlex.split(cmd)
        except ValueError:
            tokens = cmd.split()

        # Match the executable position used by session_fleet::parse_agent_command.
        for idx, tok in enumerate(tokens):
            base = Path(tok).name.lower()
            if base in ("env", "exec", "command", "nohup", "--", "-i") or "=" in tok:
                continue
            if base in ("x9run", "vibecrafted"):
                args = tokens[idx + 1:]
                if args and args[0] in ("init", "resume", "fork", "run", "implement"):
                    args = args[1:]
                provider = normalize_provider(args[0]) if args else None
            else:
                provider = normalize_provider(base)
            break

        for idx, tok in enumerate(tokens):
            if tok in ("--session", "--resume", "-s") and idx + 1 < len(tokens):
                val = tokens[idx + 1]
                if not val.startswith("-"):
                    provider_session_id = val
            elif tok.startswith("--session="):
                provider_session_id = tok.split("=", 1)[1]
            elif tok in ("--root", "--repo", "--cwd") and idx + 1 < len(tokens):
                workspace = tokens[idx + 1]
            elif tok.startswith("--root=") or tok.startswith("--repo="):
                workspace = tok.split("=", 1)[1]

    if provider is None and pane_title:
        # Match Vibecrafted tab/pane title convention: e.g. `6 · Agent A · agy · vc-frame`
        segments = [seg.strip() for seg in pane_title.split("·")]
        for seg in segments:
            cand = normalize_provider(seg)
            if cand:
                provider = cand
                break

    if provider is None:
        return None

    if provider_session_id is None and cmd:
        uuid_match = UUID_RE.search(cmd)
        if uuid_match:
            provider_session_id = uuid_match.group(0)

    return {
        "provider": provider,
        "provider_session_id": provider_session_id,
        "workspace": workspace,
    }


def load_x9bus_bridge(bridge_dir: Path) -> dict[str, dict[str, Any]]:
    """Return channel -> enriched binding+lease metadata."""
    bindings_file = bridge_dir / "vc.agent-audience-binding.v1.json"
    by_channel: dict[str, dict[str, Any]] = {}
    if bindings_file.is_file():
        try:
            payload = json.loads(bindings_file.read_text(encoding="utf-8"))
            raw_bindings = payload.get("bindings", {})
            if isinstance(raw_bindings, dict):
                for ch, entry in raw_bindings.items():
                    if isinstance(entry, dict):
                        by_channel[str(ch)] = {
                            "channel": str(ch),
                            "display_name": entry.get("display_name") or entry.get("audience") or f"ch{ch}",
                            "audience": entry.get("audience"),
                            "provider": normalize_provider(entry.get("provider")) or entry.get("provider"),
                            "provider_session_id": entry.get("provider_session_id"),
                            "follower_pid": None,
                            "follower_alive": False,
                            "lease_active": False,
                            "frame_session": None,
                            "frame_pane_id": None,
                            "workspace": None,
                            "model": None,
                        }
        except (OSError, json.JSONDecodeError):
            pass

    leases_dir = bridge_dir / "leases"
    if leases_dir.is_dir():
        lease_files = sorted(
            leases_dir.glob("*.json"),
            key=lambda p: p.stat().st_mtime if p.exists() else 0.0,
        )
        for lf in lease_files:
            try:
                lease = json.loads(lf.read_text(encoding="utf-8"))
            except (OSError, json.JSONDecodeError):
                continue
            if not isinstance(lease, dict) or not lease.get("active"):
                continue
            bus_path = str(lease.get("bus") or "")
            ch_match = CHANNEL_BUS_RE.search(bus_path)
            channel = ch_match.group("ch") if ch_match else None
            pid = lease.get("pid") if isinstance(lease.get("pid"), int) else None
            alive = pid_is_alive(pid)
            frame = lease.get("frame") if isinstance(lease.get("frame"), dict) else {}
            provider_sid = lease.get("provider_session_id")

            target = None
            if channel and channel in by_channel:
                existing_sid = by_channel[channel].get("provider_session_id")
                if not existing_sid or existing_sid == provider_sid or alive:
                    target = by_channel[channel]
            elif channel:
                target = {
                    "channel": channel,
                    "display_name": lease.get("display_name") or lease.get("name") or f"ch{channel}",
                    "audience": lease.get("name"),
                    "provider": normalize_provider(lease.get("provider")) or lease.get("provider"),
                    "provider_session_id": provider_sid,
                }
                by_channel[channel] = target

            if target is not None:
                # Prefer a live follower lease over a stale active=true record
                if alive or not target.get("follower_alive"):
                    target.update(
                        {
                            "provider": normalize_provider(lease.get("provider"))
                            or target.get("provider"),
                            "provider_session_id": provider_sid or target.get("provider_session_id"),
                            "follower_pid": pid,
                            "follower_alive": alive,
                            "lease_active": bool(lease.get("active")),
                            "frame_session": frame.get("session"),
                            "frame_pane_id": frame.get("pane_id"),
                            "workspace": lease.get("repository_root")
                            or lease.get("workspace")
                            or target.get("workspace"),
                            "model": lease.get("model"),
                        }
                    )
    return by_channel


def fetch_control_plane_runs(server_url: str, timeout_sec: float = 0.8) -> list[dict[str, Any]]:
    url = server_url.rstrip("/") + "/api/control/state"
    req = urllib.request.Request(url, headers={"Accept": "application/json"})
    try:
        with urllib.request.urlopen(req, timeout=timeout_sec) as resp:
            if resp.status != 200:
                return []
            data = json.loads(resp.read().decode("utf-8"))
    except (OSError, urllib.error.URLError, json.JSONDecodeError):
        return []
    runs: list[dict[str, Any]] = []
    for bucket in ("active_runs", "stalled_runs"):
        items = data.get(bucket, [])
        if isinstance(items, list):
            for item in items:
                if isinstance(item, dict):
                    copied = dict(item)
                    copied["_bucket"] = bucket
                    runs.append(copied)
    return runs


def list_panes_for_live_session(
    vc_frame_bin: str,
    session_name: str,
    session_info_dir: Path | None,
) -> tuple[list[dict[str, Any]], int, int]:
    """Read panes + client counts from session-metadata.kdl first, CLI fallback second."""
    if session_info_dir is not None:
        meta_file = session_info_dir / session_name / "session-metadata.kdl"
        if meta_file.is_file():
            try:
                parsed = parse_session_metadata_kdl(meta_file.read_text(encoding="utf-8"))
                return (
                    parsed["panes"],
                    int(parsed["connected_clients"]),
                    int(parsed["web_client_count"]),
                )
            except OSError:
                pass

    try:
        proc = subprocess.run(
            [vc_frame_bin, "--session", session_name, "action", "list-panes", "--json", "--all"],
            capture_output=True,
            text=True,
            timeout=1.5,
            check=False,
        )
        if proc.returncode == 0 and proc.stdout.strip():
            data = json.loads(proc.stdout)
            if isinstance(data, list):
                return data, 0, 0
    except (OSError, subprocess.SubprocessError, json.JSONDecodeError):
        pass
    return [], 0, 0


def detect_live_agent_session_ids() -> set[str]:
    """Return UUIDs referenced by live non-x9bus agent worker processes."""
    try:
        proc = subprocess.run(
            ["ps", "-Ao", "command"],
            capture_output=True,
            text=True,
            timeout=1.5,
            check=False,
        )
    except (OSError, subprocess.SubprocessError):
        return set()
    if proc.returncode != 0:
        return set()
    live_uuids: set[str] = set()
    for line in proc.stdout.splitlines():
        stripped = line.strip()
        if not stripped or "x9bus" in stripped or "vc-session-bounce.py" in stripped:
            continue
        for match in UUID_RE.finditer(stripped):
            live_uuids.add(match.group(0))
    return live_uuids


def detect_busy_workspaces() -> list[str]:
    """Return command lines of active build/vcs processes so resurrect-dead stays safe."""
    try:
        proc = subprocess.run(
            ["ps", "-Ao", "command"],
            capture_output=True,
            text=True,
            timeout=1.5,
            check=False,
        )
    except (OSError, subprocess.SubprocessError):
        return []
    if proc.returncode != 0:
        return []
    hits: list[str] = []
    for line in proc.stdout.splitlines():
        stripped = line.strip()
        if not stripped or "vc-session-bounce.py" in stripped:
            continue
        first = Path(stripped.split()[0]).name.lower()
        if first in BUSY_PROCESS_TOKENS:
            hits.append(stripped)
    return hits


def build_resume_command(
    provider: str | None,
    workspace: str | None,
    provider_session_id: str | None,
) -> list[str] | None:
    norm = normalize_provider(provider)
    if not norm:
        return None
    cmd = ["vibecrafted", "resume", norm]
    if workspace:
        cmd.extend(["--repo", workspace])
    if provider_session_id:
        cmd.extend(["--session", provider_session_id])
    return cmd


def collect_fleet_status(
    vc_frame_bin: str = "vc-frame",
    bridge_dir: Path | None = None,
    session_info_dir: Path | None = None,
    server_url: str | None = None,
    session_filter: str | None = None,
    sessions_raw_override: str | None = None,
) -> dict[str, Any]:
    home = Path.home()
    resolved_bridge = bridge_dir or (home / ".x9bus/agent-bridge")
    resolved_info_dir = (
        session_info_dir
        if session_info_dir is not None
        else default_cache_session_info_dir(home)
    )
    resolved_server_url = (
        server_url
        or os.environ.get("VC_SERVER_URL")
        or "http://127.0.0.1:3024"
    )

    if sessions_raw_override is not None:
        raw_sessions = sessions_raw_override
    else:
        try:
            proc = subprocess.run(
                [vc_frame_bin, "list-sessions", "--no-formatting"],
                capture_output=True,
                text=True,
                timeout=2.0,
                check=False,
            )
            raw_sessions = proc.stdout if proc.returncode == 0 else ""
        except (OSError, subprocess.SubprocessError):
            raw_sessions = ""

    sessions = parse_list_sessions_output(raw_sessions)
    if session_filter:
        sessions = [s for s in sessions if s["name"] == session_filter]

    x9_by_channel = load_x9bus_bridge(resolved_bridge)
    x9_by_sid: dict[str, dict[str, Any]] = {}
    for entry in x9_by_channel.values():
        sid = entry.get("provider_session_id")
        if isinstance(sid, str) and sid:
            x9_by_sid[sid] = entry

    cp_runs = fetch_control_plane_runs(resolved_server_url)
    cp_by_sid: dict[str, dict[str, Any]] = {}
    for run in cp_runs:
        sid = run.get("agent_session_id")
        if isinstance(sid, str) and sid:
            cp_by_sid[sid] = run

    seen_sids: set[str] = set()
    session_reports: list[dict[str, Any]] = []

    for sess in sessions:
        sname = sess["name"]
        is_exited_session = bool(sess["exited"])
        panes: list[dict[str, Any]] = []
        connected_clients = 0
        web_clients = 0
        if not is_exited_session:
            panes, connected_clients, web_clients = list_panes_for_live_session(
                vc_frame_bin, sname, resolved_info_dir
            )

        agents: list[dict[str, Any]] = []
        for pane in panes:
            if pane.get("is_plugin"):
                continue
            cmd_str = pane.get("terminal_command")
            title_str = pane.get("title")
            parsed = parse_agent_command(cmd_str, title_str)

            pane_id = pane.get("id")
            matched_x9 = None
            if parsed and parsed.get("provider_session_id"):
                matched_x9 = x9_by_sid.get(str(parsed["provider_session_id"]))
            if matched_x9 is None:
                for entry in x9_by_channel.values():
                    if (
                        entry.get("frame_session") == sname
                        and entry.get("frame_pane_id") is not None
                        and entry.get("frame_pane_id") == pane_id
                    ):
                        matched_x9 = entry
                        break

            if parsed is None and matched_x9 is None:
                continue

            provider = (
                (parsed or {}).get("provider")
                or (matched_x9 or {}).get("provider")
            )
            provider_sid = (
                (parsed or {}).get("provider_session_id")
                or (matched_x9 or {}).get("provider_session_id")
            )
            cp_run = cp_by_sid.get(str(provider_sid)) if provider_sid else None
            workspace = (
                (parsed or {}).get("workspace")
                or (matched_x9 or {}).get("workspace")
                or (cp_run or {}).get("root")
                or pane.get("pane_cwd")
            )
            pane_exited = bool(pane.get("exited")) or is_exited_session
            worker_alive = (
                bool(cp_run.get("worker_alive"))
                if isinstance(cp_run, dict) and "worker_alive" in cp_run
                else not pane_exited
            )
            alive = (not pane_exited) and worker_alive

            if provider_sid:
                seen_sids.add(str(provider_sid))

            agents.append(
                {
                    "session": sname,
                    "pane_id": pane_id,
                    "tab_position": pane.get("tab_position"),
                    "tab_name": pane.get("tab_name"),
                    "title": title_str,
                    "provider": normalize_provider(provider) or provider,
                    "provider_session_id": provider_sid,
                    "workspace": workspace,
                    "alive": alive,
                    "pane_exited": pane_exited,
                    "x9bus_channel": (matched_x9 or {}).get("channel"),
                    "x9bus_name": (matched_x9 or {}).get("display_name"),
                    "x9bus_follower_alive": bool((matched_x9 or {}).get("follower_alive")),
                    "model": (matched_x9 or {}).get("model"),
                    "resume_command": build_resume_command(provider, workspace, provider_sid),
                }
            )

        # Also attach x9bus bindings whose frame_session points to an EXITED session
        if is_exited_session:
            for entry in sorted(x9_by_channel.values(), key=lambda e: int(e["channel"]) if str(e["channel"]).isdigit() else 99):
                sid = entry.get("provider_session_id")
                if entry.get("frame_session") == sname and sid not in seen_sids:
                    if sid:
                        seen_sids.add(str(sid))
                    cp_run = cp_by_sid.get(str(sid)) if sid else None
                    workspace = entry.get("workspace") or (cp_run or {}).get("root")
                    agents.append(
                        {
                            "session": sname,
                            "pane_id": entry.get("frame_pane_id"),
                            "tab_position": None,
                            "tab_name": None,
                            "title": entry.get("display_name"),
                            "provider": entry.get("provider"),
                            "provider_session_id": sid,
                            "workspace": workspace,
                            "alive": False,
                            "pane_exited": True,
                            "x9bus_channel": entry.get("channel"),
                            "x9bus_name": entry.get("display_name"),
                            "x9bus_follower_alive": bool(entry.get("follower_alive")),
                            "model": entry.get("model"),
                            "resume_command": build_resume_command(
                                entry.get("provider"), workspace, sid
                            ),
                        }
                    )

        alive_count = sum(1 for a in agents if a["alive"])
        session_reports.append(
            {
                "name": sname,
                "age": sess["age"],
                "exited": is_exited_session,
                "current": sess["current"],
                "connected_clients": connected_clients,
                "web_clients": web_clients,
                "agents_total": len(agents),
                "agents_alive": alive_count,
                "agents_dead": len(agents) - alive_count,
                "agents": agents,
            }
        )

    unbound_channels: list[dict[str, Any]] = []
    if not session_filter:
        live_worker_sids = detect_live_agent_session_ids()
        for ch in sorted(x9_by_channel.keys(), key=lambda c: int(c) if c.isdigit() else 99):
            entry = x9_by_channel[ch]
            sid = entry.get("provider_session_id")
            if sid and str(sid) in seen_sids:
                continue
            cp_run = cp_by_sid.get(str(sid)) if sid else None
            cp_alive = bool(cp_run and cp_run.get("worker_alive"))
            ps_worker_alive = bool(sid and str(sid) in live_worker_sids)
            worker_alive = cp_alive or ps_worker_alive
            follower_alive = bool(entry.get("follower_alive"))
            workspace = entry.get("workspace") or (cp_run or {}).get("root")
            unbound_channels.append(
                {
                    "channel": ch,
                    "display_name": entry.get("display_name"),
                    "provider": entry.get("provider"),
                    "provider_session_id": sid,
                    "workspace": workspace,
                    "frame_session": entry.get("frame_session"),
                    "follower_alive": follower_alive,
                    "control_plane_alive": cp_alive,
                    "orphan_follower": bool(follower_alive and not worker_alive),
                    "alive": worker_alive,
                    "resume_command": build_resume_command(
                        entry.get("provider"), workspace, sid
                    ),
                }
            )

    total_agents = sum(s["agents_total"] for s in session_reports)
    alive_agents = sum(s["agents_alive"] for s in session_reports)

    return {
        "schema": STATUS_SCHEMA,
        "generated_at": utc_now_iso(),
        "totals": {
            "sessions_total": len(session_reports),
            "sessions_live": sum(1 for s in session_reports if not s["exited"]),
            "sessions_exited": sum(1 for s in session_reports if s["exited"]),
            "agents_total": total_agents,
            "agents_alive": alive_agents,
            "agents_dead": total_agents - alive_agents,
        },
        "sessions": session_reports,
        "x9bus_unbound_channels": unbound_channels,
    }


def format_status_human(report: dict[str, Any]) -> str:
    lines: list[str] = []
    totals = report["totals"]
    lines.append(
        f"vc-frame fleet: {totals['sessions_live']} live / {totals['sessions_exited']} exited sessions · "
        f"{totals['agents_total']} pane agents ({totals['agents_alive']} alive, {totals['agents_dead']} dead)"
    )
    for sess in report["sessions"]:
        state = "EXITED" if sess["exited"] else "LIVE"
        cur = " (current)" if sess["current"] else ""
        tags = []
        for agent in sess["agents"]:
            if agent.get("x9bus_channel"):
                liveness = "up" if agent["alive"] else "DEAD"
                tags.append(f"ch{agent['x9bus_channel']}:{agent['x9bus_name']}({liveness})")
        tag_suffix = f" [{' '.join(tags)}]" if tags else ""
        clients_note = (
            f" · {sess['connected_clients']} client(s)"
            if not sess["exited"] and sess["connected_clients"]
            else ""
        )
        lines.append(
            f"  - {sess['name']}{cur} [{state}] — "
            f"{sess['agents_total']} agents ({sess['agents_alive']} alive){clients_note}{tag_suffix}"
        )
    unbound = report.get("x9bus_unbound_channels", [])
    if unbound:
        lines.append("x9bus channels outside active vc-frame panes:")
        for ch in unbound:
            if ch.get("alive"):
                state = "LIVE outside pane"
            elif ch.get("orphan_follower"):
                state = "DEAD worker (orphan follower)"
            else:
                state = "DEAD"
            sess_hint = f" · last session: {ch['frame_session']}" if ch.get("frame_session") else ""
            lines.append(
                f"  - ch{ch['channel']} {ch['display_name']} [{state}]{sess_hint} "
                f"({ch.get('provider') or '?'} · {ch.get('provider_session_id') or 'no-session'})"
            )
    return "\n".join(lines)


def write_snapshot_atomic(path: Path, payload: dict[str, Any]) -> None:
    if path.exists() and path.is_symlink():
        raise RuntimeError(f"Refusing to overwrite symlink snapshot path: {path}")
    path.parent.mkdir(parents=True, exist_ok=True)
    fd, tmp_name = tempfile.mkstemp(
        prefix=".session-bounce-",
        suffix=".json.tmp",
        dir=str(path.parent),
    )
    tmp_path = Path(tmp_name)
    try:
        os.fchmod(fd, stat.S_IRUSR | stat.S_IWUSR)
        encoded = (json.dumps(payload, indent=2, ensure_ascii=False) + "\n").encode("utf-8")
        os.write(fd, encoded)
        os.fsync(fd)
        os.close(fd)
        fd = -1
        os.replace(tmp_path, path)
    finally:
        if fd >= 0:
            os.close(fd)
        if tmp_path.exists():
            tmp_path.unlink(missing_ok=True)


def collect_dead_targets(status_report: dict[str, Any]) -> list[dict[str, Any]]:
    targets: list[dict[str, Any]] = []
    seen_keys: set[tuple[str, str]] = set()
    for sess in status_report.get("sessions", []):
        for agent in sess.get("agents", []):
            if agent.get("alive"):
                continue
            cmd = agent.get("resume_command")
            if not cmd:
                continue
            key = (str(agent.get("provider")), str(agent.get("provider_session_id") or agent.get("workspace") or ""))
            if key in seen_keys:
                continue
            seen_keys.add(key)
            targets.append(
                {
                    "source": "session_pane",
                    "session": sess["name"],
                    "x9bus_channel": agent.get("x9bus_channel"),
                    "display_name": agent.get("x9bus_name") or agent.get("title"),
                    "provider": agent.get("provider"),
                    "provider_session_id": agent.get("provider_session_id"),
                    "workspace": agent.get("workspace"),
                    "resume_command": cmd,
                }
            )
    for ch in status_report.get("x9bus_unbound_channels", []):
        if ch.get("alive"):
            continue
        cmd = ch.get("resume_command")
        if not cmd or not ch.get("workspace"):
            continue
        key = (str(ch.get("provider")), str(ch.get("provider_session_id") or ch.get("workspace") or ""))
        if key in seen_keys:
            continue
        seen_keys.add(key)
        targets.append(
            {
                "source": "x9bus_binding",
                "session": ch.get("frame_session"),
                "x9bus_channel": ch.get("channel"),
                "display_name": ch.get("display_name"),
                "provider": ch.get("provider"),
                "provider_session_id": ch.get("provider_session_id"),
                "workspace": ch.get("workspace"),
                "resume_command": cmd,
            }
        )
    return targets


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(
        description="Inspect vc-frame agent sessions, snapshot bounce recovery state, and resurrect dead agents."
    )
    parser.add_argument(
        "--vc-frame-bin",
        default=os.environ.get("VC_FRAME_BIN", "vc-frame"),
        help="Path or binary name for vc-frame (default: $VC_FRAME_BIN or vc-frame)",
    )
    sub = parser.add_subparsers(dest="command", required=True)

    p_status = sub.add_parser("status", help="Show live and dead agent counts per vc-frame session")
    p_status.add_argument("--json", action="store_true", help="Emit machine-readable JSON")
    p_status.add_argument("--session", help="Filter to a single vc-frame session")

    p_snap = sub.add_parser("snapshot", help="Write atomic JSON recovery snapshot before session bounce")
    p_snap.add_argument("--out", type=Path, help="Destination snapshot file (default: ~/.vibecrafted/control_plane/session-bounce-snapshot.json)")
    p_snap.add_argument("--session", help="Filter snapshot to a single vc-frame session")

    p_res = sub.add_parser("resurrect-dead", help="Resurrect dead/exited bound agents via vibecrafted resume")
    p_res.add_argument("--dry-run", action="store_true", help="Print resurrection plan without spawning processes")
    p_res.add_argument("--json", action="store_true", help="Emit JSON output")
    p_res.add_argument("--session", help="Restrict resurrection to a single vc-frame session")
    p_res.add_argument("--force", action="store_true", help="Proceed even if busy cargo/rustc/git/pytest jobs are running")

    args = parser.parse_args(argv)

    report = collect_fleet_status(
        vc_frame_bin=args.vc_frame_bin,
        session_filter=getattr(args, "session", None),
    )

    if args.command == "status":
        if args.json:
            print(json.dumps(report, indent=2, ensure_ascii=False))
        else:
            print(format_status_human(report))
        return 0

    if args.command == "snapshot":
        out_path = args.out or default_snapshot_path()
        dead_targets = collect_dead_targets(report)
        snap_payload = {
            "schema": SNAPSHOT_SCHEMA,
            "captured_at": utc_now_iso(),
            "status": report,
            "dead_targets": dead_targets,
        }
        write_snapshot_atomic(out_path, snap_payload)
        print(
            json.dumps(
                {
                    "kind": "snapshot_saved",
                    "path": str(out_path),
                    "sessions_total": report["totals"]["sessions_total"],
                    "agents_total": report["totals"]["agents_total"],
                    "dead_targets": len(dead_targets),
                },
                ensure_ascii=False,
            )
        )
        return 0

    if args.command == "resurrect-dead":
        targets = collect_dead_targets(report)
        busy = detect_busy_workspaces()
        if args.dry_run:
            out = {
                "kind": "resurrect_dry_run",
                "targets_count": len(targets),
                "busy_processes_count": len(busy),
                "targets": targets,
            }
            if args.json:
                print(json.dumps(out, indent=2, ensure_ascii=False))
            else:
                print(f"resurrect-dead (dry-run): {len(targets)} dead target(s) found")
                for t in targets:
                    ch_label = f"ch{t['x9bus_channel']} " if t.get("x9bus_channel") else ""
                    print(
                        f"  - {ch_label}{t.get('display_name') or t.get('provider')}: "
                        f"{' '.join(shlex.quote(x) for x in t['resume_command'])}"
                    )
            return 0

        if targets and busy and not args.force:
            err = {
                "kind": "resurrect_refused_busy",
                "reason": "Active build/VCS processes detected; re-run with --force or --dry-run",
                "busy_sample": busy[:5],
                "targets_count": len(targets),
            }
            if args.json:
                print(json.dumps(err, indent=2, ensure_ascii=False))
            else:
                print(
                    f"Refusing resurrection while {len(busy)} build/VCS process(es) are running "
                    "(use --force to override or --dry-run to preview).",
                    file=sys.stderr,
                )
            return 2

        launched: list[dict[str, Any]] = []
        for target in targets:
            cmd = target["resume_command"]
            proc = subprocess.run(
                cmd,
                capture_output=True,
                text=True,
                timeout=30.0,
                check=False,
            )
            launched.append(
                {
                    "target": target,
                    "returncode": proc.returncode,
                    "stdout": proc.stdout.strip()[-400:],
                    "stderr": proc.stderr.strip()[-400:],
                }
            )
        result = {
            "kind": "resurrect_executed",
            "launched_count": len(launched),
            "results": launched,
        }
        if args.json:
            print(json.dumps(result, indent=2, ensure_ascii=False))
        else:
            print(f"Resurrected {len(launched)} dead agent target(s).")
        return 0 if all(r["returncode"] == 0 for r in launched) else 1

    return 1


if __name__ == "__main__":
    raise SystemExit(main())
