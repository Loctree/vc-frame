#!/usr/bin/env python3
"""Regression tests for the vc-frame privacy hygiene check."""

from __future__ import annotations

import os
import pathlib
import shutil
import subprocess
import sys
import tempfile
import unittest

CHECK = pathlib.Path(__file__).with_name("check_privacy_hygiene.py")


class PrivacyHygieneTests(unittest.TestCase):
    def setUp(self) -> None:
        temp = tempfile.TemporaryDirectory()
        self.addCleanup(temp.cleanup)
        self.root = pathlib.Path(temp.name)
        self.env = {k: v for k, v in os.environ.items() if not k.startswith("GIT_")}
        subprocess.run(["git", "init", "-q"], cwd=self.root, env=self.env, check=True)
        (self.root / "tools").mkdir()
        shutil.copyfile(CHECK, self.root / "tools" / CHECK.name)

    def track(self, name: str, data: bytes) -> pathlib.Path:
        path = self.root / name
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_bytes(data)
        subprocess.run(
            ["git", "add", "-f", "--", name], cwd=self.root, env=self.env, check=True
        )
        return path

    def scan(self, expected: int) -> str:
        result = subprocess.run(
            [sys.executable, f"tools/{CHECK.name}"],
            cwd=self.root,
            env=self.env,
            text=True,
            capture_output=True,
            timeout=30,
        )
        self.assertEqual(result.returncode, expected, result.stdout + result.stderr)
        if expected:
            self.assertEqual(result.stdout, "")
        return result.stderr

    def test_synthetic_examples_and_upstream_fixtures_pass(self) -> None:
        self.track("examples.txt", (
            b"http://100.64.0.10:3025 100.64.0.255 100.63.255.255 100.128.0.0\n"
            b"/Users/tester/src /Users/me /Users/op=local C:/Users/user\n"
            b"/Volumes/Workspace/project /Volumes/w/project\n"
        ))
        for name in (
            "src/tests/fixtures/sample",
            "zellij-utils/src/snapshots/sample.snap",
            "zellij-server/src/tab/unit/snapshots/sample.snap",
        ):
            self.track(name, b"/Users/" b"fixture")
        (self.root / "untracked.pyc").touch()
        self.scan(0)

    def test_cgnat_boundaries_and_partial_staging(self) -> None:
        path = self.track("server config", b"100.64.0.10 http://100.64." b"1.0:80\n")
        path.write_bytes(b"clean\n\xff100.127." b"255.255")
        errors = self.scan(1)
        self.assertIn("server config (index):1: private CGNAT address", errors)
        self.assertIn("server config:2: private CGNAT address", errors)

    def test_private_paths_outside_exact_exclusions_fail_without_echoing_values(self) -> None:
        name = "tools/snapshots/example"
        self.track(name, (
            b"/Users/tester /Users/" b"tester-private/src\n"
            b"/Volumes/Workspace/project /Volumes/" b"Workspace-private.1/project\n"
            b"/Volumes/" b"BackupDrive\n"
        ))
        errors = self.scan(1)
        for number in (1, 2, 3):
            self.assertIn(f"{name}:{number}: private local path", errors)
        for value in ("tester-private", "Workspace-private.1", "BackupDrive"):
            self.assertNotIn(value, errors)

    def test_tracked_bytecode_fails_even_with_binary_content(self) -> None:
        for suffix in ("pyc", "pyo"):
            self.track(f"tools/cache.{suffix}", b"\x00\xff")
        errors = self.scan(1)
        for suffix in ("pyc", "pyo"):
            self.assertIn(f"tools/cache.{suffix}: tracked Python bytecode", errors)

    def test_missing_tracked_file_fails_without_exposing_checkout_path(self) -> None:
        self.track("missing.txt", b"sample").unlink()
        errors = self.scan(1)
        self.assertIn("missing.txt: cannot read tracked file", errors)
        self.assertNotIn(str(self.root), errors)


if __name__ == "__main__":
    unittest.main()
