#!/usr/bin/env python3
"""Dump packet log frames as `C->S <json>` or `S->C <json>` lines.

Usage: python3 tools/dump_frames.py logs/join.log [more.log ...]
"""
import json
import sys
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))

from parse_log import load

DIR_SHORT = {
    "CLIENT -> SERVER": "C->S",
    "SERVER -> CLIENT": "S->C",
}


def short_dir(direction: str) -> str:
    return DIR_SHORT.get(direction, direction)


def main():
    args = [a for a in sys.argv[1:] if not a.startswith("--")]
    if not args:
        print(__doc__)
        return
    for path in args:
        print(f"== {path} ==")
        for r in load(path):
            if "json" in r:
                print(f"{short_dir(r['dir'])} {json.dumps(r['json'], separators=(', ', ': '))}")
            else:
                print(f"{short_dir(r['dir'])} RAW {r.get('raw_hex', r.get('incomplete_hex', ''))}")


if __name__ == "__main__":
    main()
