#!/usr/bin/env python3
"""Aggregate per-type field schemas across captured logs.

Usage: python3 tools/schema_report.py logs/join.log logs/leave.log
"""
import json
import sys
from collections import defaultdict

sys.path.insert(0, str(__import__("pathlib").Path(__file__).parent))
from parse_log import load, schema  # noqa: E402


def merge(a, b):
    """Union two schema trees; conflicting types become 'a|b'."""
    if a == b:
        return a
    if isinstance(a, dict) and isinstance(b, dict):
        out = dict(a)
        for k, v in b.items():
            out[k] = merge(out[k], v) if k in out else v
        return out
    if isinstance(a, list) and isinstance(b, list):
        return [merge(a[0], b[0])] if a and b else (a or b)
    return f"{a}|{b}"


def main():
    # (dir, type) -> schema tree ; also count optionality
    types = defaultdict(list)
    for path in sys.argv[1:]:
        for rec in load(path):
            j = rec.get("json")
            if not isinstance(j, dict):
                continue
            d = "C->S" if rec["dir"].startswith("CLIENT") else "S->C"
            types[(d, j.get("type", "?"))].append(j)

    for (d, t), msgs in sorted(types.items()):
        s = schema(msgs[0])
        for m in msgs[1:]:
            s = merge(s, schema(m))
        # mark keys missing from some messages
        if isinstance(s, dict) and len(msgs) > 1:
            for k in s:
                if any(k not in m for m in msgs):
                    s[k] = f"optional {s[k]}"
        print(f"{d} {t}  (x{len(msgs)})")
        print(f"    {json.dumps(s)}")


if __name__ == "__main__":
    main()
