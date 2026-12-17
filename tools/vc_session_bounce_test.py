#!/usr/bin/env python3
"""Unit tests for tools/vc-session-bounce.py."""

from __future__ import annotations

import importlib.util
import json
import os
from pathlib import Path
import stat
import tempfile
import unittest
from unittest import mock


def _load_module():
    script_path = Path(__file__).resolve().parent / "vc-session-bounce.py"
    spec = importlib.util.spec_from_file_location("vc_session_bounce", script_path)
    assert spec and spec.loader
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module


bounce = _load_module()


SAMPLE_LIST_SESSIONS = """\
x9bus [Created 5days 8h 58m 40s ago] (current)
vc-frame [Created 12h 10m 02s ago] 
dead-repo [Created 2days 1h 00m 00s ago] (EXITED - attach to resurrect)
"""

SAMPLE_KDL = """\
name "x9bus"
tabs {
    tab {
        position 0
        name "Launchpad"
    }
    tab {
        position 1
        name "2 · Agent A · agy · x9bus"
    }
    tab {
        position 2
        name "1 · Agent B · claude · x9bus"
    }
}
panes {
    pane {
        id 0
        is_plugin false
        title "Launchpad"
        exited false
        terminal_command "bash -lc exec vc-agent-workshop.py launcher"
        tab_position 0
    }
    pane {
        id 1
        is_plugin false
        title "2 · Agent A · agy · x9bus"
        exited false
        terminal_command "/usr/bin/env x9run resume agy --root /workspace/project-a --session 00000000-0000-4000-8000-0000000000a1"
        tab_position 1
    }
    pane {
        id 2
        is_plugin false
        title "1 · Agent B · claude · x9bus"
        exited true
        terminal_command "/usr/bin/env vibecrafted resume claude --repo /workspace/project-a --session 00000000-0000-4000-8000-0000000000b2"
        tab_position 2
    }
    pane {
        id 5
        is_plugin true
        title "compact-bar"
        exited false
        plugin_url "compact-bar"
        tab_position 1
    }
}
connected_clients 1
web_client_count 0
"""


class VcSessionBounceTests(unittest.TestCase):
    def test_provider_must_occupy_a_launch_position(self):
        for cmd in ("tail -f codex", "cat /tmp/claude", "echo x9run resume agy",
                    "env MODE=test git show codex", "vibecrafted status codex"):
            self.assertIsNone(bounce.parse_agent_command(cmd), cmd)
        for cmd in ("/bin/codex resume", "/usr/bin/env PATH=/bin exec /opt/x9run init codex",
                    "vibecrafted resume codex --repo /tmp/agy"):
            self.assertEqual(bounce.parse_agent_command(cmd)["provider"], "codex", cmd)
        self.assertEqual(bounce.parse_agent_command(None, "5 · Test · agy · repo")["provider"], "agy")

    def test_parse_list_sessions_output(self) -> None:
        parsed = bounce.parse_list_sessions_output(SAMPLE_LIST_SESSIONS)
        self.assertEqual(len(parsed), 3)
        self.assertEqual(parsed[0]["name"], "x9bus")
        self.assertTrue(parsed[0]["current"])
        self.assertFalse(parsed[0]["exited"])
        self.assertEqual(parsed[2]["name"], "dead-repo")
        self.assertTrue(parsed[2]["exited"])

    def test_parse_session_metadata_kdl_extracts_agent_panes_and_skips_launchpad(self) -> None:
        meta = bounce.parse_session_metadata_kdl(SAMPLE_KDL)
        self.assertEqual(meta["connected_clients"], 1)
        self.assertEqual(len(meta["panes"]), 4)

        launchpad = bounce.parse_agent_command(
            meta["panes"][0]["terminal_command"],
            meta["panes"][0]["title"],
        )
        self.assertIsNone(launchpad)

        agent_a = bounce.parse_agent_command(
            meta["panes"][1]["terminal_command"],
            meta["panes"][1]["title"],
        )
        self.assertEqual(
            agent_a,
            {
                "provider": "agy",
                "provider_session_id": "00000000-0000-4000-8000-0000000000a1",
                "workspace": "/workspace/project-a",
            },
        )

    def test_collect_fleet_status_joins_kdl_and_x9bus_bindings_and_identifies_dead_targets(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            bridge = root / "bridge"
            (bridge / "leases").mkdir(parents=True)
            info_dir = root / "session_info"
            (info_dir / "x9bus").mkdir(parents=True)
            (info_dir / "x9bus/session-metadata.kdl").write_text(SAMPLE_KDL, encoding="utf-8")

            bindings = {
                "schema": "vc.agent-audience-binding.v1",
                "bindings": {
                    "2": {
                        "audience": "agent-a",
                        "display_name": "Agent A",
                        "provider": "agy",
                        "provider_session_id": "00000000-0000-4000-8000-0000000000a1",
                    },
                    "7": {
                        "audience": "agent-c",
                        "display_name": "Agent C",
                        "provider": "agy",
                        "provider_session_id": "00000000-0000-4000-8000-0000000000c3",
                    },
                },
            }
            (bridge / "vc.agent-audience-binding.v1.json").write_text(
                json.dumps(bindings), encoding="utf-8"
            )
            # Active live lease for Agent A (using current PID so pid_is_alive == True)
            (bridge / "leases/agent-a.json").write_text(
                json.dumps(
                    {
                        "active": True,
                        "bus": "/tmp/channel-2.jsonl",
                        "pid": os.getpid(),
                        "provider": "agy",
                        "provider_session_id": "00000000-0000-4000-8000-0000000000a1",
                        "display_name": "Agent A",
                        "frame": {"session": "x9bus", "pane_id": 1},
                        "repository_root": "/workspace/project-a",
                    }
                ),
                encoding="utf-8",
            )
            # Dead lease tied to exited session `dead-repo` for Agent C
            (bridge / "leases/agent-c.json").write_text(
                json.dumps(
                    {
                        "active": True,
                        "bus": "/tmp/channel-7.jsonl",
                        "pid": 999999,
                        "provider": "agy",
                        "provider_session_id": "00000000-0000-4000-8000-0000000000c3",
                        "display_name": "Agent C",
                        "frame": {"session": "dead-repo", "pane_id": 1},
                        "repository_root": "/workspace/project-b",
                    }
                ),
                encoding="utf-8",
            )

            with (
                mock.patch.object(bounce, "fetch_control_plane_runs", return_value=[]),
                mock.patch.object(bounce.subprocess, "run", side_effect=OSError("hermetic test")),
            ):
                report = bounce.collect_fleet_status(
                    bridge_dir=bridge,
                    session_info_dir=info_dir,
                    sessions_raw_override=SAMPLE_LIST_SESSIONS,
                )

            self.assertEqual(report["totals"]["sessions_live"], 2)
            self.assertEqual(report["totals"]["sessions_exited"], 1)
            # x9bus has 2 agent panes (1 alive Agent A, 1 dead Agent B); dead-repo has 1 dead Agent C
            self.assertEqual(report["totals"]["agents_total"], 3)
            self.assertEqual(report["totals"]["agents_alive"], 1)
            self.assertEqual(report["totals"]["agents_dead"], 2)

            dead_targets = bounce.collect_dead_targets(report)
            self.assertEqual(len(dead_targets), 2)
            resumed_sessions = {t["provider_session_id"] for t in dead_targets}
            self.assertIn("00000000-0000-4000-8000-0000000000b2", resumed_sessions)
            self.assertIn("00000000-0000-4000-8000-0000000000c3", resumed_sessions)
            # Live Agent A is NEVER in dead_targets
            self.assertNotIn("00000000-0000-4000-8000-0000000000a1", resumed_sessions)

            snap_file = root / "snap.json"
            bounce.write_snapshot_atomic(snap_file, report)
            mode = stat.S_IMODE(snap_file.stat().st_mode)
            self.assertEqual(mode, 0o600)


if __name__ == "__main__":
    unittest.main()
