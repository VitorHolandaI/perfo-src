#!/usr/bin/env python3
"""Prove a published plugin tree is exactly what its bundle.json claims.

    python3 scripts/verify_bundle.py /path/to/runtime/tree

Checked in both directions: every receipt entry matches the file on disk, and
every published file has an entry. release.yml runs this before it commits and
tags, verify-release.yml runs it again on the tag that was published.
"""

from __future__ import annotations

import hashlib
import json
import os
import stat
import sys

# bundle.json cannot carry a digest of itself, and .git belongs to the clone
# rather than to the published tree.
UNRECEIPTED = frozenset({"bundle.json"})


def published_files(root: str) -> set[str]:
    found: set[str] = set()
    for dirpath, dirnames, filenames in os.walk(root):
        dirnames[:] = [name for name in dirnames if name != ".git"]
        for name in filenames:
            found.add(os.path.relpath(os.path.join(dirpath, name), root))
    return found - set(UNRECEIPTED)


def entry_faults(root: str, entry: dict[str, object]) -> list[str]:
    path = str(entry["path"])
    full = os.path.join(root, path)
    if not os.path.isfile(full):
        return [f"{path}: listed in bundle.json but not a regular file"]

    with open(full, "rb") as handle:
        digest = hashlib.sha256(handle.read()).hexdigest()
    info = os.lstat(full)
    mode = f"{stat.S_IMODE(info.st_mode):04o}"

    faults = []
    if digest != entry["sha256"]:
        faults.append(f"{path}: sha256 is {digest}, entry says {entry['sha256']}")
    if info.st_size != entry["size"]:
        faults.append(f"{path}: size is {info.st_size}, entry says {entry['size']}")
    if mode != entry["mode"]:
        faults.append(f"{path}: mode is {mode}, entry says {entry['mode']}")
    return faults


def verify(root: str) -> list[str]:
    receipt_path = os.path.join(root, "bundle.json")
    if not os.path.isfile(receipt_path):
        return [f"no bundle.json in {root}"]
    with open(receipt_path, encoding="utf-8") as handle:
        receipt = json.load(handle)

    faults: list[str] = []
    for entry in receipt["files"]:
        faults.extend(entry_faults(root, entry))

    listed = {str(entry["path"]) for entry in receipt["files"]}
    for path in sorted(published_files(root) - listed):
        faults.append(f"{path}: published but absent from bundle.json")
    return faults


def main(argv: list[str]) -> int:
    if len(argv) != 2:
        raise SystemExit(f"usage: {argv[0]} <runtime-tree>")
    root = argv[1]
    faults = verify(root)
    if faults:
        raise SystemExit("\n".join(faults))
    with open(os.path.join(root, "bundle.json"), encoding="utf-8") as handle:
        count = len(json.load(handle)["files"])
    print(f"{count} bundle.json entries match the tree at {root}")
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv))
