#!/usr/bin/env python3
"""The exact set of files a release publishes, and where each comes from.

    python3 scripts/published_files.py        # "<published>\t<source>" per line

One definition, three consumers, because every time this set was written down
twice the two copies drifted: `release.yml` builds `bundle.json` from it and
copies it, `verify-release.yml` compares the published tree against the source
commit with it, and `tests/published_readme.rs` checks the README only points
at files that ship.

`bundle.json` is published but is not in this list: it is written after the
digests and cannot carry its own.
"""

from __future__ import annotations

import glob
import os
import sys

# Published name -> path in this repository. README.md ships from dist/
# because the one at the root documents a remote-script install path.
FIXED_PAIRS: tuple[tuple[str, str], ...] = (
    ("manifest.json", "manifest.json"),
    ("THIRD_PARTY_NOTICES.md", "THIRD_PARTY_NOTICES.md"),
    ("preview.png", "preview.png"),
    ("README.md", "dist/README.md"),
    ("LICENSE", "LICENSE"),
)


def tracked_pairs(root: str = ".") -> list[tuple[str, str]]:
    """Every published file as (published name, source path).

    The .qml half is the glob the publish step copies with, so a new widget
    file cannot ship without a digest.
    """
    here = os.getcwd()
    os.chdir(root)
    try:
        qml = sorted(glob.glob("*.qml"))
    finally:
        os.chdir(here)
    if len(qml) < 5:
        raise SystemExit(f"found {len(qml)} .qml files in {root!r}; the glob is wrong")
    return [(name, name) for name in qml] + list(FIXED_PAIRS)


def main(argv: list[str]) -> int:
    root = argv[1] if len(argv) > 1 else "."
    for published, source in tracked_pairs(root):
        print(f"{published}\t{source}")
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv))
