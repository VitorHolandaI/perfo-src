#!/usr/bin/env python3
"""Prove every published file is byte-identical to the source commit.

    python3 scripts/published_matches_source.py <source-tree> <published-tree>

`bin/perfo` is not checked here: it is a build output, and the release is
verified by rebuilding it and by its provenance attestation. Everything else a
release publishes is a file that exists verbatim in the repository, so it can
be compared directly.

Without this, the .qml half of the plugin is only checked against the
`bundle.json` that travels in the same tree. Anyone able to change the
published tree could change a widget file and its digest together and every
check would still pass. The QML is the half that spawns the binary and parses
its output.
"""

from __future__ import annotations

import hashlib
import os
import sys

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from published_files import tracked_pairs


def digest(path: str) -> str:
    with open(path, "rb") as handle:
        return hashlib.sha256(handle.read()).hexdigest()


def compare(source_root: str, published_root: str) -> list[str]:
    faults: list[str] = []
    for published, source in tracked_pairs(source_root):
        source_path = os.path.join(source_root, source)
        published_path = os.path.join(published_root, published)
        if not os.path.isfile(source_path):
            faults.append(f"{published}: no {source} in the source commit")
            continue
        if not os.path.isfile(published_path):
            faults.append(f"{published}: listed by the source commit but not published")
            continue
        want, got = digest(source_path), digest(published_path)
        if want != got:
            faults.append(
                f"{published}: published sha256 {got} does not match {source} at "
                f"the source commit ({want})"
            )
    return faults


def main(argv: list[str]) -> int:
    if len(argv) != 3:
        raise SystemExit(f"usage: {argv[0]} <source-tree> <published-tree>")
    faults = compare(argv[1], argv[2])
    if faults:
        raise SystemExit("\n".join(faults))
    print(f"{len(tracked_pairs(argv[1]))} published files match the source commit")
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv))
