#!/usr/bin/env python3
"""Generate the block texture array strip for pebble_client.

The texture is a vertical strip of 16x16 RGBA tiles. `bevy_voxel_world`
reinterprets it as a 2D texture array whose layers are the block tiles.

Run from the repository root:

    python3 tools/gen_voxel_texture.py
"""

from __future__ import annotations

import math
import struct
import zlib
from pathlib import Path

TILE = 16
OUT = Path(__file__).resolve().parent.parent / "assets" / "voxel_texture.png"


def h(*values: int) -> int:
    """Deterministic integer hash."""
    x = 2166136261
    for v in values:
        x ^= v & 0xFFFFFFFF
        x = (x * 16777619) & 0xFFFFFFFF
        x ^= x >> 13
        x = (x * 1274126177) & 0xFFFFFFFF
    return x


def vary(color: tuple[int, int, int], amount: int, *key: int) -> tuple[int, int, int]:
    n = h(*key) % (amount * 2 + 1) - amount
    return tuple(max(0, min(255, c + n)) for c in color)  # type: ignore[return-value]


def rgba(rgb: tuple[int, int, int], a: int = 255) -> tuple[int, int, int, int]:
    return (rgb[0], rgb[1], rgb[2], a)


def noise_tile(color: tuple[int, int, int], amount: int, seed: int) -> list[tuple[int, int, int, int]]:
    return [
        rgba(vary(color, amount, seed, x, y), 255)
        for y in range(TILE)
        for x in range(TILE)
    ]


def grass_side() -> list[tuple[int, int, int, int]]:
    dirt = (134, 97, 68)
    green = (96, 160, 62)
    px = []
    for y in range(TILE):
        for x in range(TILE):
            edge = 3 + (h(x, 7) % 3)
            if y < edge:
                c = vary(green, 14, 11, x, y)
            elif y == edge:
                c = vary((82, 128, 50), 16, 12, x, y)
            else:
                c = vary(dirt, 12, 13, x, y)
            px.append(rgba(c))
    return px


def log_top() -> list[tuple[int, int, int, int]]:
    base = (168, 136, 88)
    dark = (122, 94, 58)
    px = []
    for y in range(TILE):
        for x in range(TILE):
            d = max(abs(x - 7.5), abs(y - 7.5))
            ring = int(d) % 3
            c = dark if ring == 0 else base
            px.append(rgba(vary(c, 8, 14, x, y)))
    return px


def log_side() -> list[tuple[int, int, int, int]]:
    px = []
    for y in range(TILE):
        for x in range(TILE):
            streak = h(x // 2, 3) % 5
            c = (104, 82, 52)
            if streak == 0:
                c = (84, 64, 40)
            elif streak == 1:
                c = (126, 100, 64)
            px.append(rgba(vary(c, 8, 15, x, y)))
    return px


def leaves() -> list[tuple[int, int, int, int]]:
    px = []
    for y in range(TILE):
        for x in range(TILE):
            if h(x, y, 21) % 100 < 28:
                px.append((0, 0, 0, 0))
                continue
            c = (62, 112, 45)
            if h(x, y, 22) % 7 == 0:
                c = (44, 88, 34)
            px.append(rgba(vary(c, 16, 23, x, y)))
    return px


def water() -> list[tuple[int, int, int, int]]:
    px = []
    for y in range(TILE):
        for x in range(TILE):
            wave = math.sin((x + y * 0.6) * 0.7) * 12
            c = (48 + int(wave), 110 + int(wave), 190 + int(wave * 0.5))
            px.append(rgba(vary(c, 6, 24, x, y), 190))
    return px


def glass() -> list[tuple[int, int, int, int]]:
    px = []
    for y in range(TILE):
        for x in range(TILE):
            border = x in (0, TILE - 1) or y in (0, TILE - 1)
            highlight = x == y or x == y + 1
            if border:
                px.append((196, 222, 232, 170))
            elif highlight:
                px.append((230, 244, 250, 90))
            else:
                px.append((200, 222, 232, 34))
    return px


def bricks() -> list[tuple[int, int, int, int]]:
    px = []
    for y in range(TILE):
        for x in range(TILE):
            row = y // 4
            offset = 4 if row % 2 else 0
            mortar = y % 4 == 0 or (x + offset) % 8 == 0
            c = (146, 146, 146) if mortar else (156, 78, 62)
            px.append(rgba(vary(c, 8, 26, x, y)))
    return px


def ore(spot: tuple[int, int, int]) -> list[tuple[int, int, int, int]]:
    stone = (126, 126, 130)
    px = []
    for y in range(TILE):
        for x in range(TILE):
            n = h(x // 2, y // 2, spot[0]) % 100
            c = spot if n < 22 else stone
            px.append(rgba(vary(c, 10, 27, x, y)))
    return px


def plant(kind: str) -> list[tuple[int, int, int, int]]:
    px = [(0, 0, 0, 0) for _ in range(TILE * TILE)]

    def put(x: int, y: int, c: tuple[int, int, int], a: int = 255) -> None:
        if 0 <= x < TILE and 0 <= y < TILE:
            px[y * TILE + x] = (c[0], c[1], c[2], a)

    if kind == "grass":
        for x in range(2, 14, 2):
            height = 4 + h(x, 31) % 7
            for y in range(TILE - height, TILE):
                put(x + (1 if y < TILE - 3 and h(x, y, 32) % 2 else 0), y, vary((72, 138, 52), 14, 33, x, y))
    elif kind == "flower":
        for y in range(8, TILE):
            put(7, y, (58, 110, 40))
            put(8, y, (66, 122, 46))
        for dy in range(-3, 4):
            for dx in range(-3, 4):
                if dx * dx + dy * dy <= 8:
                    c = (198, 58, 48) if (dx + dy) % 2 == 0 else (236, 154, 42)
                    put(8 + dx, 6 + dy, c)
    elif kind == "torch":
        for y in range(5, TILE):
            put(7, y, (116, 82, 46))
            put(8, y, (96, 68, 38))
        for dy in range(-2, 2):
            for dx in range(-2, 2):
                if dx * dx + dy * dy <= 3:
                    put(8 + dx, 4 + dy, (255, 190, 52))
    return px


def cactus() -> list[tuple[int, int, int, int]]:
    px = []
    for y in range(TILE):
        for x in range(TILE):
            c = (54, 126, 56)
            if x in (1, TILE - 2):
                c = (38, 96, 42)
            elif h(x, y, 41) % 23 == 0:
                c = (222, 226, 180)
            px.append(rgba(vary(c, 8, 42, x, y)))
    return px


def make_tiles() -> list[list[tuple[int, int, int, int]]]:
    tiles: list[list[tuple[int, int, int, int]]] = []
    # 0: air / unused
    tiles.append([(0, 0, 0, 0)] * (TILE * TILE))
    tiles.append(noise_tile((126, 126, 130), 11, 1))  # stone
    tiles.append(noise_tile((112, 110, 108), 16, 2))  # cobblestone
    tiles.append(noise_tile((134, 97, 68), 12, 3))  # dirt
    tiles.append(noise_tile((96, 160, 62), 14, 4))  # grass top
    tiles.append(grass_side())  # grass side
    tiles.append(noise_tile((220, 208, 164), 8, 6))  # sand
    tiles.append(noise_tile((128, 120, 118), 18, 7))  # gravel
    tiles.append(noise_tile((182, 144, 94), 9, 8))  # planks
    tiles.append(log_side())  # log side
    tiles.append(log_top())  # log top
    tiles.append(leaves())  # leaves
    tiles.append(water())  # water
    tiles.append(glass())  # glass
    tiles.append(noise_tile((242, 247, 252), 5, 14))  # snow
    tiles.append(noise_tile((46, 46, 50), 7, 15))  # bedrock
    tiles.append(ore((46, 46, 52)))  # coal
    tiles.append(ore((176, 148, 118)))  # iron
    tiles.append(ore((214, 180, 76)))  # gold
    tiles.append(ore((102, 210, 206)))  # diamond
    tiles.append(bricks())  # bricks
    tiles.append(noise_tile((226, 104, 32), 24, 21))  # lava
    tiles.append(noise_tile((52, 44, 62), 10, 22))  # obsidian
    tiles.append(noise_tile((219, 203, 154), 7, 23))  # sandstone
    tiles.append(plant("grass"))  # tall grass
    tiles.append(plant("flower"))  # flower
    tiles.append(plant("torch"))  # torch
    tiles.append(noise_tile((98, 118, 88), 16, 27))  # mossy stone
    tiles.append(cactus())  # cactus
    return tiles


def write_png(path: Path, width: int, height: int, rows: list[bytes]) -> None:
    def chunk(kind: bytes, data: bytes) -> bytes:
        return (
            struct.pack(">I", len(data))
            + kind
            + data
            + struct.pack(">I", zlib.crc32(kind + data) & 0xFFFFFFFF)
        )

    raw = b"".join(b"\x00" + row for row in rows)
    png = b"\x89PNG\r\n\x1a\n"
    png += chunk(b"IHDR", struct.pack(">IIBBBBB", width, height, 8, 6, 0, 0, 0))
    png += chunk(b"IDAT", zlib.compress(raw, 9))
    png += chunk(b"IEND", b"")
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_bytes(png)


def main() -> None:
    tiles = make_tiles()
    rows: list[bytes] = []
    for tile in tiles:
        for y in range(TILE):
            row = tile[y * TILE : (y + 1) * TILE]
            rows.append(bytes(channel for px in row for channel in px))
    write_png(OUT, TILE, TILE * len(tiles), rows)
    print(f"wrote {OUT} ({TILE}x{TILE * len(tiles)}, {len(tiles)} layers)")


if __name__ == "__main__":
    main()
