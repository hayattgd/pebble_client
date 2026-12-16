#!/usr/bin/env python3
"""Generate the block texture array strip for pebble_client.

The texture is a vertical strip of 16x16 RGBA tiles. `bevy_voxel_world`
reinterprets it as a 2D texture array whose layers are the block tiles.
`assets/block_icons.png` is an identical copy kept as a plain 2D image: the UI
samples it through a texture atlas, and cannot use the array texture.

Run from the repository root:

    python3 tools/gen_voxel_texture.py
"""

from __future__ import annotations

import math
import struct
import zlib
from pathlib import Path

TILE = 16
ASSETS = Path(__file__).resolve().parent.parent / "assets"
OUT = ASSETS / "voxel_texture.png"
ICONS = ASSETS / "block_icons.png"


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
            c = (146, 146, 146) if mortar else (72, 72, 72)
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


def shade(color: tuple[int, int, int], factor: float) -> tuple[int, int, int]:
    return tuple(max(0, min(255, int(c * factor))) for c in color)  # type: ignore[return-value]

def planks(color: tuple[int, int, int], seed: int) -> list[tuple[int, int, int, int]]:
    px = []
    for y in range(TILE):
        for x in range(TILE):
            row = y // 4
            seam = y % 4 == 3 or (x + row * 5) % 8 == 0
            c = shade(color, 0.82) if seam else color
            px.append(rgba(vary(c, 7, seed, x, y)))
    return px

def log_side_of(color: tuple[int, int, int], seed: int) -> list[tuple[int, int, int, int]]:
    px = []
    for y in range(TILE):
        for x in range(TILE):
            streak = h(x // 2, seed, 3) % 5
            c = color
            if streak == 0:
                c = shade(color, 0.8)
            elif streak == 1:
                c = shade(color, 1.12)
            px.append(rgba(vary(c, 6, seed + 1, x, y)))
    return px

def log_top_of(color: tuple[int, int, int], seed: int) -> list[tuple[int, int, int, int]]:
    px = []
    for y in range(TILE):
        for x in range(TILE):
            d = max(abs(x - 7.5), abs(y - 7.5))
            c = shade(color, 0.82) if int(d) % 3 == 0 else color
            px.append(rgba(vary(c, 6, seed, x, y)))
    return px

def brick_tile(mortar: tuple[int, int, int], brick: tuple[int, int, int], seed: int) -> list[tuple[int, int, int, int]]:
    px = []
    for y in range(TILE):
        for x in range(TILE):
            row = y // 4
            offset = 4 if row % 2 else 0
            c = mortar if (y % 4 == 0 or (x + offset) % 8 == 0) else brick
            px.append(rgba(vary(c, 7, seed, x, y)))
    return px

def polished(color: tuple[int, int, int], seed: int) -> list[tuple[int, int, int, int]]:
    px = []
    for y in range(TILE):
        for x in range(TILE):
            c = shade(color, 0.94) if y % 5 == 0 else color
            px.append(rgba(vary(c, 3, seed, x, y)))
    return px

def ice_tile(seed: int) -> list[tuple[int, int, int, int]]:
    px = []
    for y in range(TILE):
        for x in range(TILE):
            c = (176, 218, 238)
            if h(x, y, seed) % 37 == 0:
                c = (226, 244, 252)
            elif (x + y) % 9 == 0:
                c = shade(c, 1.05)
            px.append(rgba(vary(c, 4, seed + 1, x, y), 200))
    return px

def door_tile() -> list[tuple[int, int, int, int]]:
    wood = (150, 112, 70)
    px = []
    for y in range(TILE):
        for x in range(TILE):
            c = wood
            if x in (0, TILE - 1, 7, 8):
                c = shade(wood, 0.8)
            elif y in (2, 3, 12, 13):
                c = shade(wood, 0.86)
            if x in (11, 12) and y in (7, 8):
                c = (220, 190, 90)
            px.append(rgba(vary(c, 5, 70, x, y)))
    return px

def tinted_leaves(color: tuple[int, int, int], seed: int) -> list[tuple[int, int, int, int]]:
    px = []
    for y in range(TILE):
        for x in range(TILE):
            if h(x, y, seed) % 100 < 30:
                px.append((0, 0, 0, 0))
                continue
            c = color
            if h(x, y, seed + 1) % 5 == 0:
                c = shade(color, 0.78)
            px.append(rgba(vary(c, 14, seed + 2, x, y)))
    return px

def cloth(color: tuple[int, int, int], seed: int) -> list[tuple[int, int, int, int]]:
    px = []
    for y in range(TILE):
        for x in range(TILE):
            c = shade(color, 0.94) if (x + y) % 2 else color
            px.append(rgba(vary(c, 5, seed, x, y)))
    return px

def mossy_tile(color: tuple[int, int, int], seed: int) -> list[tuple[int, int, int, int]]:
    px = []
    for y in range(TILE):
        for x in range(TILE):
            c = color
            if h(x, y, seed) % 9 == 0:
                c = shade(color, 0.75)
            elif h(x, y, seed + 1) % 11 == 0:
                c = shade(color, 1.15)
            px.append(rgba(vary(c, 10, seed + 2, x, y)))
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
    tiles.append(door_tile())  # 29 door
    tiles.append(ore((196, 118, 72)))  # 30 copper ore
    tiles.append(noise_tile((158, 164, 178), 8, 31))  # 31 clay
    tiles.append(noise_tile((162, 94, 70), 9, 32))  # 32 hardened clay
    tiles.append(noise_tile((82, 66, 50), 12, 33))  # 33 mud
    tiles.append(ice_tile(34))  # 34 ice
    tiles.append(polished((144, 144, 150), 35))  # 35 polished stone
    tiles.append(brick_tile((176, 140, 120), (162, 96, 78), 36))  # 36 clay bricks
    tiles.append(brick_tile((236, 220, 174), (212, 196, 152), 37))  # 37 sandstone bricks
    tiles.append(planks((200, 144, 84), 38))  # 38 maple planks
    tiles.append(planks((156, 92, 70), 39))  # 39 redwood planks
    tiles.append(planks((150, 108, 78), 40))  # 40 mangrove planks
    tiles.append(log_side_of((176, 124, 82), 41))  # 41 maple log side
    tiles.append(log_top_of((190, 146, 96), 42))  # 42 maple log top
    tiles.append(log_side_of((124, 72, 56), 43))  # 43 redwood log side
    tiles.append(log_top_of((150, 94, 70), 44))  # 44 redwood log top
    tiles.append(log_side_of((140, 96, 70), 45))  # 45 mangrove log side
    tiles.append(log_top_of((162, 116, 86), 46))  # 46 mangrove log top
    tiles.append(tinted_leaves((196, 132, 72), 47))  # 47 maple leaves
    tiles.append(tinted_leaves((62, 110, 68), 48))  # 48 pine leaves
    tiles.append(tinted_leaves((100, 62, 52), 49))  # 49 redwood leaves
    tiles.append(cloth((232, 232, 232), 50))  # 50 wool
    tiles.append(cloth((178, 60, 60), 51))  # 51 red wool
    tiles.append(cloth((62, 78, 170), 52))  # 52 blue wool
    tiles.append(cloth((218, 192, 66), 53))  # 53 yellow wool
    tiles.append(cloth((76, 142, 66), 54))  # 54 green wool
    tiles.append(noise_tile((104, 104, 110), 10, 55))  # 55 basalt
    tiles.append(noise_tile((224, 220, 208), 6, 56))  # 56 chalkstone
    tiles.append(noise_tile((96, 74, 68), 10, 57))  # 57 cinderstone
    tiles.append(noise_tile((228, 224, 202), 5, 58))  # 58 bone block
    tiles.append(noise_tile((216, 202, 86), 8, 59))  # 59 sulfur
    tiles.append(mossy_tile((92, 130, 70), 60))  # 60 moss block
    tiles.append(noise_tile((124, 122, 118), 12, 61))  # 61 ash block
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
    write_png(ICONS, TILE, TILE * len(tiles), rows)
    print(
        f"wrote {OUT} and {ICONS} ({TILE}x{TILE * len(tiles)}, {len(tiles)} layers)"
    )


if __name__ == "__main__":
    main()
