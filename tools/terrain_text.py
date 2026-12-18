#!/usr/bin/env python3
"""terrain_text.py — text-first terrain observation store for Pebble.

Ground truth for terrain work comes from humans reading the official client
(screenshots) and from exact wire samples (player poses, bed claims). That
data must stay editable in any text editor, which makes the CSV files here the
*source of truth*; `compile` turns them into compact binary records for agent
scoring and Rust fixtures.

Layout (gitignored except the small `worlds/` text):

    terrain_data/
      worlds/<world>/
        world.toml          provenance and conventions (hand-editable)
        columns.csv         x,z,height,surface_state,conf,note
        cells.csv           x,y,z,state,conf,note
        shots/              screenshots + per-shot calibration sidecars
      compiled/<world>/     binary records + checksums (derived, ignore in git)
      experiments/          score reports written by agents

`conf` is one of exact | approx | guess; `note` is free text (shot name).
Coordinates are wire coordinates: x,z are u16 (wrap), y is u8. Unknown values
are simply empty fields. `state` is the raw wire state
`(index << 6) | (sub << 4) | var`.

Subcommands: validate, compile, score, render-topdown, selftest.
"""

import argparse
import csv
import hashlib
import io
import json
import os
import struct
import sys
import tempfile
import zlib

HERE = os.path.dirname(os.path.abspath(__file__))
ROOT = os.path.join(os.path.dirname(HERE), "terrain_data")
WORLDS = os.path.join(ROOT, "worlds")
COMPILED = os.path.join(ROOT, "compiled")
EXPERIMENTS = os.path.join(ROOT, "experiments")

COLUMN_HEADER = "#x,z,height,surface_state,conf,note"
CELL_HEADER = "#x,y,z,state,conf,note"
CONFS = ("exact", "approx", "guess")

# Capture-verified wire states (src/blocks.rs tests, PROTOCOL.md "Block ids").
# "verified" ids were emitted by the official client while placing known
# blocks; the rest are doc-derived (pebble-re/docs/BLOCKS.md, build 1207
# reconstruction) and marked as such in the GUI palette.
PALETTE = {
    # capture-verified placements (official client, 2026-12-14)
    "stone": (64, True),
    "cobblestone": (128, True),
    "dirt": (192, True),
    "grass": (256, True),
    "sand": (320, True),
    "planks": (384, True),
    "log": (448, True),
    "glass": (512, True),
    "torch": (640, True),
    "mossy_stone": (3072, True),
    "sandstone": (3648, True),
    "snow": (5440, True),
    "cactus": (6208, True),
    "bricks": (6720, True),
    "obsidian": (13184, True),
    "flower": (13604, True),
    "door": (3200, True),
    # doc-derived (BLOCKS.md reconstruction, not capture-verified)
    "bedrock": (576, False),
    "water": (3392, False),
    "lava": (3456, False),
    "hardened_clay": (3520, False),
    "clay": (3584, False),
    "gravel": (3712, False),
    "mud": (3904, False),
    "iron_ore": (4032, False),
    "gold_ore": (4096, False),
    "copper_ore": (4160, False),
    "coal_ore": (4480, False),
    "leaves": (5056, False),
    "tall_grass": (5184, False),
    "maple_leaves": (5248, False),
    "pine_leaves": (5568, False),
    "redwood_leaves": (5760, False),
    "ice": (6400, False),
    "snow_block": (6528, False),
    "polished_stone": (6848, False),
    "clay_bricks": (6912, False),
    "sandstone_bricks": (6784, False),
    "wool": (6144, False),
    "red_wool": (7104, False),
    "blue_wool": (7168, False),
    "yellow_wool": (7232, False),
    "green_wool": (7296, False),
    "basalt": (11584, False),
    "chalkstone": (7616, False),
    "cinderstone": (7680, False),
    "bone_block": (11840, False),
    "sulfur": (11520, False),
}

WORLD_TOML_TEMPLATE = """\
# Pebble terrain observations. Edit freely; the annotator merges into this.
seed = {seed}
terrain = {terrain}
# Wire coordinates: x,z = u16 with wrap, y = u8. Records store (x, z, y);
# JSON positions are [x, y, z]. States are (index << 6) | (sub << 4) | var.
coords = "wire"
sources = []
"""


# --------------------------------------------------------------------------
# paths and world files


def world_dir(name):
    safe = "".join(c for c in name if c.isalnum() or c in "-_")
    if not safe or safe != name:
        raise ValueError(f"bad world name: {name!r}")
    return os.path.join(WORLDS, safe)


def ensure_world(name, seed=None, terrain=None):
    d = world_dir(name)
    os.makedirs(os.path.join(d, "shots"), exist_ok=True)
    toml_path = os.path.join(d, "world.toml")
    if not os.path.exists(toml_path):
        write_text(toml_path, WORLD_TOML_TEMPLATE.format(
            seed="null" if seed is None else seed,
            terrain="null" if terrain is None else terrain,
        ))
    for fname, header in ((os.path.join(d, "columns.csv"), COLUMN_HEADER),
                          (os.path.join(d, "cells.csv"), CELL_HEADER)):
        if not os.path.exists(fname):
            write_text(fname, header + "\n")
    return d


def read_world_toml(path):
    try:
        import tomllib
        with open(path, "rb") as fh:
            return tomllib.load(fh)
    except FileNotFoundError:
        return {}
    except Exception as err:  # malformed toml must not kill the tool
        print(f"warning: {path}: {err}", file=sys.stderr)
        return {}


def write_world_toml(path, meta):
    lines = [
        "# Pebble terrain observations. Edit freely; the annotator merges into this.\n",
        f"seed = {meta.get('seed') if meta.get('seed') is not None else 'null'}\n",
        f"terrain = {meta.get('terrain') if meta.get('terrain') is not None else 'null'}\n",
        '# Wire coordinates: x,z = u16 with wrap, y = u8. Records store (x, z, y);\n',
        '# JSON positions are [x, y, z]. States are (index << 6) | (sub << 4) | var.\n',
        'coords = "wire"\n',
        "sources = " + json.dumps(meta.get("sources") or []) + "\n",
    ]
    write_text(path, "".join(lines))


def write_text(path, text):
    os.makedirs(os.path.dirname(path) or ".", exist_ok=True)
    fd, tmp = tempfile.mkstemp(dir=os.path.dirname(path) or ".", prefix=".tmp-")
    try:
        with os.fdopen(fd, "w", encoding="utf-8", newline="") as fh:
            fh.write(text)
        os.replace(tmp, path)
    except BaseException:
        try:
            os.unlink(tmp)
        except OSError:
            pass
        raise


# --------------------------------------------------------------------------
# CSV rows


def _parse_int(text):
    text = (text or "").strip()
    return int(text) if text else None


def _parse_conf(text):
    text = (text or "").strip() or "approx"
    return text if text in CONFS else "approx"


def read_columns(path):
    rows = {}
    try:
        fh = open(path, newline="", encoding="utf-8")
    except FileNotFoundError:
        return rows
    with fh:
        for lineno, line in enumerate(fh, 1):
            if not line.strip() or line.lstrip().startswith("#"):
                continue
            fields = next(csv.reader([line]))
            if len(fields) < 2:
                print(f"warning: {path}:{lineno}: short row", file=sys.stderr)
                continue
            try:
                x, z = int(fields[0]), int(fields[1])
                height = _parse_int(fields[2]) if len(fields) > 2 else None
                state = _parse_int(fields[3]) if len(fields) > 3 else None
            except ValueError:
                print(f"warning: {path}:{lineno}: bad number", file=sys.stderr)
                continue
            rows[(x, z)] = {
                "x": x, "z": z,
                "height": height, "state": state,
                "conf": _parse_conf(fields[4] if len(fields) > 4 else ""),
                "note": fields[5] if len(fields) > 5 else "",
            }
    return rows


def read_cells(path):
    rows = {}
    try:
        fh = open(path, newline="", encoding="utf-8")
    except FileNotFoundError:
        return rows
    with fh:
        for lineno, line in enumerate(fh, 1):
            if not line.strip() or line.lstrip().startswith("#"):
                continue
            fields = next(csv.reader([line]))
            if len(fields) < 4:
                print(f"warning: {path}:{lineno}: short row", file=sys.stderr)
                continue
            try:
                x, y, z, state = (int(fields[0]), int(fields[1]),
                                  int(fields[2]), int(fields[3]))
            except ValueError:
                print(f"warning: {path}:{lineno}: bad number", file=sys.stderr)
                continue
            rows[(x, y, z)] = {
                "x": x, "y": y, "z": z, "state": state,
                "conf": _parse_conf(fields[4] if len(fields) > 4 else ""),
                "note": fields[5] if len(fields) > 5 else "",
            }
    return rows


def _csv_line(values):
    buf = io.StringIO()
    csv.writer(buf, lineterminator="\n").writerow(values)
    return buf.getvalue()


def columns_text(rows):
    out = [COLUMN_HEADER + "\n"]
    for key in sorted(rows):
        r = rows[key]
        out.append(_csv_line([
            r["x"], r["z"],
            "" if r["height"] is None else r["height"],
            "" if r["state"] is None else r["state"],
            r.get("conf") or "approx",
            r.get("note") or "",
        ]))
    return "".join(out)


def cells_text(rows):
    out = [CELL_HEADER + "\n"]
    for key in sorted(rows):
        r = rows[key]
        out.append(_csv_line([
            r["x"], r["y"], r["z"], r["state"],
            r.get("conf") or "approx",
            r.get("note") or "",
        ]))
    return "".join(out)


def merge_columns(existing, incoming):
    merged = dict(existing)
    for key, row in incoming.items():
        merged[(row["x"], row["z"])] = row
    return merged


def merge_cells(existing, incoming):
    merged = dict(existing)
    for key, row in incoming.items():
        merged[(row["x"], row["y"], row["z"])] = row
    return merged


def save_world(name, meta=None, columns=None, cells=None):
    """Merge rows into the world's CSVs (new rows win) and write atomically."""
    d = ensure_world(name)
    if meta is not None:
        write_world_toml(os.path.join(d, "world.toml"), meta)
    if columns is not None:
        merged = merge_columns(read_columns(os.path.join(d, "columns.csv")), columns)
        write_text(os.path.join(d, "columns.csv"), columns_text(merged))
    if cells is not None:
        merged = merge_cells(read_cells(os.path.join(d, "cells.csv")), cells)
        write_text(os.path.join(d, "cells.csv"), cells_text(merged))
    return d


# --------------------------------------------------------------------------
# validation


def validate(world):
    """Return a list of human-readable problems; empty means clean."""
    d = ensure_world(world)
    problems = []
    for key, row in read_columns(os.path.join(d, "columns.csv")).items():
        x, z = row["x"], row["z"]
        if not (0 <= x <= 0xFFFF and 0 <= z <= 0xFFFF):
            problems.append(f"columns ({x},{z}): coordinate out of u16 range")
        h = row["height"]
        if h is not None and not (0 <= h <= 0xFF):
            problems.append(f"columns ({x},{z}): height {h} out of u8 range")
        elif h is not None and h > 140:
            problems.append(f"columns ({x},{z}): height {h} above MAX_HEIGHT 140?")
        s = row["state"]
        if s is not None and not (0 <= s <= 0xFFFF):
            problems.append(f"columns ({x},{z}): state {s} out of u16 range")
    for key, row in read_cells(os.path.join(d, "cells.csv")).items():
        x, y, z = row["x"], row["y"], row["z"]
        if not (0 <= x <= 0xFFFF and 0 <= y <= 0xFF and 0 <= z <= 0xFFFF):
            problems.append(f"cells ({x},{y},{z}): coordinate out of range")
        if not (0 <= row["state"] <= 0xFFFF):
            problems.append(f"cells ({x},{y},{z}): state out of u16 range")
    return problems


# --------------------------------------------------------------------------
# compile: text -> binary records


def compile_world(world):
    d = ensure_world(world)
    columns = read_columns(os.path.join(d, "columns.csv"))
    cells = read_cells(os.path.join(d, "cells.csv"))
    out_dir = os.path.join(COMPILED, world)
    os.makedirs(out_dir, exist_ok=True)

    col_path = os.path.join(out_dir, "columns.bin")
    col_buf = bytearray()
    conf_code = {c: i for i, c in enumerate(CONFS)}
    for key in sorted(columns):
        r = columns[key]
        col_buf += struct.pack(
            "<HHHHB",
            r["x"], r["z"],
            0xFFFF if r["height"] is None else r["height"],
            0xFFFF if r["state"] is None else r["state"],
            conf_code.get(r.get("conf") or "approx", 1),
        )
    write_bytes(col_path, bytes(col_buf))

    cell_path = os.path.join(out_dir, "cells.bin")
    cell_buf = bytearray()
    for key in sorted(cells):
        r = cells[key]
        cell_buf += struct.pack(
            "<HHHHB", r["x"], r["y"], r["z"], r["state"],
            conf_code.get(r.get("conf") or "approx", 1),
        )
    write_bytes(cell_path, bytes(cell_buf))

    meta = {
        "world": world,
        "columns": len(columns),
        "cells": len(cells),
        "column_record": "<HHHHB x,z,height!,state!,conf (0xFFFF = unknown)",
        "cell_record": "<HHHHB x,y,z,state,conf",
        "files": {
            "columns.bin": sha256(col_path),
            "cells.bin": sha256(cell_path),
        },
    }
    write_text(os.path.join(out_dir, "meta.json"),
               json.dumps(meta, indent=2) + "\n")
    return meta


def sha256(path):
    h = hashlib.sha256()
    with open(path, "rb") as fh:
        for chunk in iter(lambda: fh.read(1 << 16), b""):
            h.update(chunk)
    return h.hexdigest()


def write_bytes(path, data):
    fd, tmp = tempfile.mkstemp(dir=os.path.dirname(path), prefix=".tmp-")
    try:
        with os.fdopen(fd, "wb") as fh:
            fh.write(data)
        os.replace(tmp, path)
    except BaseException:
        try:
            os.unlink(tmp)
        except OSError:
            pass
        raise


# --------------------------------------------------------------------------
# score: compare a candidate CSV against ground-truth observations


def score(gt_path, cand_path, align=4):
    gt = read_columns(gt_path)
    cand = read_columns(cand_path)
    if not gt:
        raise SystemExit(f"no observations in {gt_path}")
    if not cand:
        raise SystemExit(f"no observations in {cand_path}")

    # Best offset in ±align blocks: maximize exact surface-state agreement,
    # falling back to height agreement when states are absent.
    best = None
    for dz in range(-align, align + 1):
        for dx in range(-align, align + 1):
            state_hits = state_n = height_hits = height_n = 0
            for (x, z), g in gt.items():
                c = cand.get((x + dx, z + dz))
                if c is None:
                    continue
                if g["state"] is not None and c["state"] is not None:
                    state_n += 1
                    state_hits += g["state"] == c["state"]
                if g["height"] is not None and c["height"] is not None:
                    height_n += 1
                    height_hits += g["height"] == c["height"]
            if state_n == 0 and height_n == 0:
                continue
            score_key = (state_hits / state_n) if state_n else (height_hits / height_n)
            if best is None or score_key > best[0]:
                best = (score_key, dx, dz, state_hits, state_n, height_hits, height_n)
    if best is None:
        raise SystemExit("no overlapping observations to score")
    _, dx, dz, state_hits, state_n, height_hits, height_n = best

    rmse = 0.0
    sq = 0
    pairs = 0
    worst = []
    for (x, z), g in gt.items():
        c = cand.get((x + dx, z + dz))
        if c is None or g["height"] is None or c["height"] is None:
            continue
        diff = g["height"] - c["height"]
        sq += diff * diff
        pairs += 1
        if diff:
            worst.append(((x, z), diff))
    if pairs:
        rmse = (sq / pairs) ** 0.5
    worst.sort(key=lambda item: abs(item[1]), reverse=True)
    return {
        "ground_truth": os.path.abspath(gt_path),
        "candidate": os.path.abspath(cand_path),
        "overlap": {"states": state_n, "heights": height_n},
        "best_offset": {"dx": dx, "dz": dz},
        "exact_surface_pct": round(100.0 * state_hits / state_n, 2) if state_n else None,
        "exact_height_pct": round(100.0 * height_hits / height_n, 2) if height_n else None,
        "height_rmse": round(rmse, 4),
        "worst": worst[:10],
    }


# --------------------------------------------------------------------------
# render: observed columns -> top-down PNG (pure stdlib)


def _png(width, height, rgba_rows):
    raw = b"".join(b"\x00" + bytes(row) for row in rgba_rows)

    def chunk(kind, data):
        return (struct.pack(">I", len(data)) + kind + data +
                struct.pack(">I", zlib.crc32(kind + data) & 0xFFFFFFFF))

    ihdr = struct.pack(">IIBBBBB", width, height, 8, 6, 0, 0, 0)
    return (b"\x89PNG\r\n\x1a\n" + chunk(b"IHDR", ihdr) +
            chunk(b"IDAT", zlib.compress(raw, 9)) + chunk(b"IEND", b""))


STATE_COLORS = {
    256: (106, 170, 64),    # grass
    320: (216, 203, 155),   # sand
    5440: (238, 242, 247),  # snow
    3392: (58, 99, 150),    # water
    64: (120, 120, 124),    # stone
    576: (40, 40, 44),      # bedrock
    192: (120, 85, 60),     # dirt
}


def render_topdown(columns_path, out_path, px=8, overlay_path=None):
    obs = read_columns(columns_path)
    if not obs:
        raise SystemExit(f"no observations in {columns_path}")
    extra = read_columns(overlay_path) if overlay_path else {}
    xs = [r["x"] for r in list(obs.values()) + list(extra.values())]
    zs = [r["z"] for r in list(obs.values()) + list(extra.values())]
    x0, x1 = min(xs) - 1, max(xs) + 1
    z0, z1 = min(zs) - 1, max(zs) + 1
    width = (x1 - x0 + 1) * px
    height = (z1 - z0 + 1) * px

    def color(r):
        if r["state"] in STATE_COLORS:
            return STATE_COLORS[r["state"]]
        h = r["height"] if r["height"] is not None else 0
        t = max(0.0, min(1.0, h / 140.0))
        if t < 0.34:
            return (90, 130, 180)          # low: blue-ish
        if t < 0.66:
            return (120, 170, 90)          # mid: green
        return (225, 228, 232)             # high: near white

    # height ramp backdrop from observed columns (nearest fill)
    rows = []
    grid = {}
    for (x, z), r in obs.items():
        grid[(x, z)] = color(r)
    for zz in range(z0, z1 + 1):
        line = bytearray()
        for z in [zz]:
            for xx in range(x0, x1 + 1):
                base = grid.get((xx, z)) or (30, 30, 34)
                line += bytes(base) * px
        rows.extend([line] * px)

    # overlay: crosshair dots at candidate positions
    for r in extra.values():
        cx = (r["x"] - x0) * px
        cz = (r["z"] - z0) * px
        for dy in range(px):
            for dx in range(px):
                yy, xx = cz + dy, cx + dx
                if 0 <= yy < height and 0 <= xx < width:
                    rows[yy][4 * xx:4 * xx + 4] = bytes((255, 90, 90, 255))

    data = _png(width, height, rows)
    os.makedirs(os.path.dirname(out_path) or ".", exist_ok=True)
    with open(out_path, "wb") as fh:
        fh.write(data)
    return out_path


# --------------------------------------------------------------------------
# CLI


def main(argv=None):
    parser = argparse.ArgumentParser(description=__doc__,
                                     formatter_class=argparse.RawDescriptionHelpFormatter)
    sub = parser.add_subparsers(dest="cmd", required=True)

    p = sub.add_parser("validate", help="check a world's CSVs")
    p.add_argument("world")

    p = sub.add_parser("compile", help="text -> binary records + checksums")
    p.add_argument("world")

    p = sub.add_parser("score", help="compare candidate CSV against ground truth")
    p.add_argument("ground_truth")
    p.add_argument("candidate")
    p.add_argument("--align", type=int, default=4, help="offset search radius")
    p.add_argument("--out", help="write JSON report here (default stdout)")

    p = sub.add_parser("render-topdown", help="observed columns -> PNG")
    p.add_argument("columns")
    p.add_argument("out")
    p.add_argument("--px", type=int, default=8)
    p.add_argument("--overlay", help="second columns.csv drawn as red dots")

    sub.add_parser("selftest", help="round-trip a temp world")

    args = parser.parse_args(argv)
    if args.cmd == "validate":
        problems = validate(args.world)
        if problems:
            print("\n".join(problems))
            return 1
        print(f"{args.world}: clean")
        return 0
    if args.cmd == "compile":
        meta = compile_world(args.world)
        print(json.dumps(meta, indent=2))
        return 0
    if args.cmd == "score":
        report = score(args.ground_truth, args.candidate, args.align)
        text = json.dumps(report, indent=2)
        if args.out:
            write_text(args.out, text + "\n")
            print(args.out)
        else:
            print(text)
        return 0
    if args.cmd == "render-topdown":
        print(render_topdown(args.columns, args.out, args.px, args.overlay))
        return 0
    if args.cmd == "selftest":
        return selftest()
    return 2


def selftest():
    global ROOT, WORLDS, COMPILED, EXPERIMENTS
    saved = (ROOT, WORLDS, COMPILED, EXPERIMENTS)
    tmp = tempfile.mkdtemp(prefix="terrain-selftest-")
    try:
        ROOT = tmp
        WORLDS = os.path.join(tmp, "worlds")
        COMPILED = os.path.join(tmp, "compiled")
        EXPERIMENTS = os.path.join(tmp, "experiments")
        ensure_world("w", seed=42, terrain=9)
        cols = {
            (10, 20): {"x": 10, "z": 20, "height": 60, "state": 256,
                       "conf": "approx", "note": "shot-a"},
            (11, 20): {"x": 11, "z": 20, "height": 61, "state": None,
                       "conf": "exact", "note": ""},
        }
        cells = {(10, 60, 20): {"x": 10, "y": 60, "z": 20, "state": 320,
                                "conf": "approx", "note": "side"}}
        save_world("w", columns=cols, cells=cells)
        d = ensure_world("w")
        assert read_columns(os.path.join(d, "columns.csv")).keys() == set(cols)
        assert read_cells(os.path.join(d, "cells.csv")).keys() == set(cells)
        # merge: later row wins, untouched rows survive
        save_world("w", columns={(10, 20): {"x": 10, "z": 20, "height": 65,
                                            "state": None, "conf": "exact",
                                            "note": ""}})
        merged = read_columns(os.path.join(d, "columns.csv"))
        assert merged[(10, 20)]["height"] == 65
        assert merged[(11, 20)]["height"] == 61
        assert validate("w") == []
        meta = compile_world("w")
        assert meta["columns"] == 2 and meta["cells"] == 1
        # score: identical data aligned, then shifted by 2 blocks
        merged_cols = read_columns(os.path.join(d, "columns.csv"))
        cand = os.path.join(tmp, "cand.csv")
        write_text(cand, columns_text({k: dict(v, x=v["x"] + 2)
                                       for k, v in merged_cols.items()}))
        report = score(os.path.join(d, "columns.csv"), cand, align=4)
        assert report["best_offset"] == {"dx": 2, "dz": 0}, report
        assert report["exact_height_pct"] == 100.0, report
        out_png = os.path.join(tmp, "out.png")
        render_topdown(os.path.join(d, "columns.csv"), out_png, px=4, overlay_path=cand)
        with open(out_png, "rb") as fh:
            assert fh.read(8) == b"\x89PNG\r\n\x1a\n"
        print("selftest ok")
        return 0
    finally:
        ROOT, WORLDS, COMPILED, EXPERIMENTS = saved


if __name__ == "__main__":
    sys.exit(main())
