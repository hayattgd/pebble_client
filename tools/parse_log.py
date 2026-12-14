#!/usr/bin/env python3
"""Parse proxy.py hex-dump logs into framed JSON messages.

Usage: python3 tools/parse_log.py logs/join.log [--json] [--summary]
"""
import binascii
import json
import re
import sys
from pathlib import Path

HDR = re.compile(r"^\[(?P<ts>[^\]]+)\] (?P<dir>CLIENT -> SERVER|SERVER -> CLIENT) \((?P<len>\d+) bytes\)$")
HEX = re.compile(r"^([0-9A-F]{8})  ((?:[0-9A-F]{2} ?){1,16})\s{2}(.*)$")


def parse_file(path):
    """Yield (direction, timestamp, payload_bytes) per frame."""
    text = Path(path).read_text(errors="replace").splitlines()
    i = 0
    while i < len(text):
        m = HDR.match(text[i])
        if not m:
            i += 1
            continue
        direction, ts, length = m.group("dir"), m.group("ts"), int(m.group("len"))
        i += 1
        raw = bytearray()
        while i < len(text):
            h = HEX.match(text[i])
            if not h:
                break
            raw += binascii.unhexlify(h.group(2).replace(" ", ""))
            i += 1
        if len(raw) != length:
            print(f"WARN {path}: header says {length}, got {len(raw)}", file=sys.stderr)
        yield direction, ts, bytes(raw)


def frames(raw):
    """Split a direction's concatenated stream into (length, payload) frames.

    Returns (list_of_payloads, bytes_consumed). Bytes past the last complete
    frame stay in the caller's buffer so TCP fragmentation is handled.
    """
    out, off = [], 0
    while off + 4 <= len(raw):
        n = int.from_bytes(raw[off:off + 4], "big")
        if off + 4 + n > len(raw):
            break
        out.append(raw[off + 4:off + 4 + n])
        off += 4 + n
    return out, off


def load(path):
    """Return list of dicts: {dir, ts, json|raw_hex}."""
    out = []
    pending = {"CLIENT -> SERVER": bytearray(), "SERVER -> CLIENT": bytearray()}
    for direction, ts, raw in parse_file(path):
        pending[direction] += raw
        payloads, consumed = frames(pending[direction])
        del pending[direction][:consumed]
        for payload in payloads:
            rec = {"dir": direction, "ts": ts, "len": len(payload)}
            try:
                rec["json"] = json.loads(payload)
            except (UnicodeDecodeError, json.JSONDecodeError):
                rec["raw_hex"] = payload.hex()
            out.append(rec)
    # keep any tail (incomplete frame)
    for direction, buf in pending.items():
        if buf:
            out.append({"dir": direction, "ts": "-", "len": len(buf),
                        "incomplete_hex": bytes(buf).hex()})
    return out


def schema(obj, key=""):
    """Describe a JSON value's shape compactly."""
    if isinstance(obj, dict):
        return {k: schema(v, k) for k, v in obj.items()}
    if isinstance(obj, list):
        return [schema(obj[0])] if obj else []
    if isinstance(obj, bool):
        return "bool"
    if isinstance(obj, int):
        return "int"
    if isinstance(obj, float):
        return "float"
    if isinstance(obj, str):
        return "str"
    if obj is None:
        return "null"
    return type(obj).__name__


def main():
    args = [a for a in sys.argv[1:] if not a.startswith("--")]
    flags = {a for a in sys.argv[1:] if a.startswith("--")}
    if not args:
        print(__doc__)
        return
    for path in args:
        recs = load(path)
        if "--json" in flags:
            print(json.dumps(recs, indent=2))
            continue
        print(f"== {path}: {len(recs)} frames ==")
        seen = {}
        for r in recs:
            if "json" not in r:
                key = ("RAW", r.get("raw_hex", r.get("incomplete_hex", ""))[:16])
                seen.setdefault(key, []).append(r)
                continue
            j = r["json"]
            t = j.get("type", "?") if isinstance(j, dict) else "?"
            key = (r["dir"].split(" -> ")[0], t)
            seen.setdefault(key, []).append(r)
        for (d, t), rs in sorted(seen.items()):
            print(f"  {d:>6} {t:<28} x{len(rs)}")
        if "--schema" in flags:
            print("\n-- schemas --")
            for (d, t), rs in sorted(seen.items()):
                if not isinstance(rs[0].get("json"), dict):
                    continue
                print(f"{d} {t}:")
                print("   ", json.dumps(schema(rs[0]["json"])))


if __name__ == "__main__":
    main()
