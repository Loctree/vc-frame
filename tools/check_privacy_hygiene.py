#!/usr/bin/env python3
"""Check tracked vc-frame files for private host details and Python bytecode."""

from __future__ import annotations

import ipaddress
import os
import pathlib
import re
import subprocess
import sys

ROOT = pathlib.Path(__file__).resolve().parent.parent
CGNAT = ipaddress.IPv4Network("100.64.0.0/10")
SYNTHETIC = ipaddress.IPv4Network("100.64.0.0/24")
ADDRESS = re.compile(r"(?<!\d)100(?:\.[0-9]{1,3}){3}(?!\d)")
ACCOUNT = re.compile(r"/Users/([\w.-]+)")
PLACEHOLDERS = {"me", "op", "tester", "user"}
VOLUME = re.compile(r"/Volumes/([\w.-]+)")
VOLUME_PLACEHOLDERS = {"Workspace", "w"}


def upstream_fixture(path: pathlib.Path) -> bool:
    parts = path.parts
    return parts[:3] == ("src", "tests", "fixtures") or (
        parts[0].startswith("zellij-")
        and parts[1:2] == ("src",)
        and "snapshots" in parts[2:-1]
    )


def private_address(line: str) -> bool:
    for match in ADDRESS.finditer(line):
        try:
            address = ipaddress.IPv4Address(match.group())
        except ipaddress.AddressValueError:
            continue
        if address in CGNAT and address not in SYNTHETIC:
            return True
    return False


def check_contents(name: str, data: bytes) -> list[str]:
    errors = []
    for number, line in enumerate(data.decode("utf-8", errors="replace").splitlines(), 1):
        if private_address(line):
            errors.append(f"{name}:{number}: private CGNAT address")
        if any(volume not in VOLUME_PLACEHOLDERS for volume in VOLUME.findall(line)) or any(
            user not in PLACEHOLDERS for user in ACCOUNT.findall(line)
        ):
            errors.append(f"{name}:{number}: private local path")
    return errors


def git_paths(*options: str) -> list[str]:
    output = subprocess.check_output(["git", "ls-files", "-z", *options], cwd=ROOT)
    return [os.fsdecode(name) for name in output.split(b"\0") if name]


def main() -> int:
    errors = []
    modified = set(git_paths("--modified"))
    for name in git_paths():
        path = ROOT / name
        if name.endswith((".pyc", ".pyo")):
            errors.append(f"{name}: tracked Python bytecode")
            continue
        if upstream_fixture(pathlib.Path(name)):
            continue
        try:
            data = os.fsencode(os.readlink(path)) if path.is_symlink() else path.read_bytes()
        except OSError:
            errors.append(f"{name}: cannot read tracked file")
            continue
        errors.extend(check_contents(name, data))
        # An unstaged edit must not conceal a private value in the index.
        if name in modified:
            staged = subprocess.check_output(["git", "show", f":{name}"], cwd=ROOT)
            errors.extend(check_contents(f"{name} (index)", staged))

    if errors:
        print("\n".join(errors), file=sys.stderr)
        return 1
    print("Privacy hygiene check passed.")
    return 0


if __name__ == "__main__":
    try:
        raise SystemExit(main())
    except (OSError, subprocess.CalledProcessError):
        sys.exit("Privacy hygiene check failed to read the Git index.")
