"""Draws the default tileset (11 sec 11): original pixel art made here from code, released
under CC0. Writes assets/tilesets/default/; `mpe-cli pack-tileset` turns that folder into
default.mptiles. Deterministic: same files every run. Standard library only.

    python3 -I tools/make_default_tileset.py
"""
import json
import math
import os
import struct
import zlib

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
OUT = os.path.join(ROOT, "assets", "tilesets", "default")
T = 16


def png(w, h, px):
    raw = b"".join(b"\x00" + bytes(px[y * w * 4:(y + 1) * w * 4]) for y in range(h))
    def chunk(t, d):
        c = struct.pack(">I", len(d)) + t + d
        return c + struct.pack(">I", zlib.crc32(t + d) & 0xFFFFFFFF)
    return (b"\x89PNG\r\n\x1a\n" + chunk(b"IHDR", struct.pack(">IIBBBBB", w, h, 8, 6, 0, 0, 0))
            + chunk(b"IDAT", zlib.compress(raw, 9)) + chunk(b"IEND", b""))


class Canvas:
    def __init__(self, w, h):
        self.w, self.h = w, h
        self.px = bytearray(w * h * 4)

    def put(self, x, y, c):
        if 0 <= x < self.w and 0 <= y < self.h:
            i = (y * self.w + x) * 4
            self.px[i:i + 4] = bytes(c if len(c) == 4 else (*c, 255))

    def rect(self, x, y, w, h, c):
        for yy in range(y, y + h):
            for xx in range(x, x + w):
                self.put(xx, yy, c)


def hsh(x, y, s=0):
    v = (x * 374761393 + y * 668265263 + s * 2147483647) & 0xFFFFFFFF
    v = ((v ^ (v >> 13)) * 1274126177) & 0xFFFFFFFF
    return v ^ (v >> 16)


DIRT = [(122, 78, 46), (134, 88, 52), (112, 70, 40)]
DIRT_DARK = (78, 48, 28)
GRASS = [(86, 176, 72), (104, 194, 84)]
GRASS_DARK = (52, 122, 48)


def ground(c, ox, oy, mask):
    n, e, s, w = mask & 1, mask & 2, mask & 4, mask & 8
    for y in range(T):
        for x in range(T):
            c.put(ox + x, oy + y, DIRT[hsh(x, y, 7) % 3])
    # pebbles
    for k in range(3):
        px, py = hsh(k, mask, 3) % 12 + 2, hsh(mask, k, 5) % 10 + 5
        c.put(ox + px, oy + py, DIRT_DARK)
    if not n:
        for x in range(T):
            depth = 4 + (hsh(x, 1, mask) % 2)
            for y in range(depth):
                c.put(ox + x, oy + y, GRASS[(x + y) % 2])
            c.put(ox + x, oy + depth, GRASS_DARK)
    if not e:
        for y in range(T):
            c.put(ox + T - 1, oy + y, DIRT_DARK if n or y > 4 else GRASS_DARK)
    if not w:
        for y in range(T):
            c.put(ox, oy + y, DIRT_DARK if n or y > 4 else GRASS_DARK)
    if not s:
        for x in range(T):
            c.put(ox + x, oy + T - 1, DIRT_DARK)


def spikes(c, ox, oy):
    for k in range(4):
        cx = ox + k * 4 + 2
        for y in range(8):
            half = y // 2
            for x in range(cx - half, cx + half):
                c.put(x, oy + 8 + y, (176, 182, 196) if x < cx else (126, 132, 150))
    c.rect(ox, oy + 15, T, 1, (88, 92, 108))


def plank(c, ox, oy):
    c.rect(ox, oy, T, 5, (170, 120, 64))
    c.rect(ox, oy + 5, T, 1, (110, 72, 36))
    for x in (3, 12):
        c.rect(ox + x, oy + 1, 1, 1, (90, 60, 30))
    c.rect(ox + 2, oy + 6, 2, 4, (120, 80, 40))
    c.rect(ox + 12, oy + 6, 2, 4, (120, 80, 40))


def player(c, ox, oy, frame):
    body = (240, 116, 92)
    dark = (176, 72, 60)
    bob = frame
    for y in range(18):
        for x in range(12):
            dx, dy = x - 5.5, y - 9
            if (dx * dx) / 36 + (dy * dy) / 81 <= 1:
                c.put(ox + 2 + x, oy + 2 + y + bob, body if dx < 2 else dark)
    c.rect(ox + 9, oy + 7 + bob, 2, 3, (255, 255, 255))
    c.rect(ox + 10, oy + 8 + bob, 1, 2, (30, 30, 40))
    leg = 2 if frame else 0
    c.rect(ox + 4, oy + 20, 3, 4 - leg, dark)
    c.rect(ox + 9, oy + 20, 3, 4 - (2 - leg), dark)


def flag(c, ox, oy, h, color, wave):
    c.rect(ox + 3, oy, 2, h, (210, 210, 220))
    for y in range(6):
        for x in range(8):
            yy = y + (1 if (x + wave) % 4 < 2 else 0)
            c.put(ox + 5 + x, oy + 1 + yy, color)


def note(c, ox, oy, frame):
    gold = (255, 210, 64) if frame == 0 else (255, 236, 140)
    c.rect(ox + 9, oy + 2, 2, 9, gold)
    c.rect(ox + 11, oy + 2, 3, 2, gold)
    for y in range(4):
        for x in range(5):
            if (x - 2) ** 2 + (y - 1.5) ** 2 <= 5:
                c.put(ox + 5 + x, oy + 9 + y, gold)


def tuft(c, ox, oy):
    for k, hgt in enumerate((4, 6, 5, 3, 6)):
        x = ox + 3 + k * 2
        c.rect(x, oy + T - hgt, 1, hgt, GRASS[k % 2])


def flower(c, ox, oy, petal):
    c.rect(ox + 7, oy + 9, 1, 7, GRASS_DARK)
    for dx, dy in ((0, -2), (2, 0), (0, 2), (-2, 0)):
        c.rect(ox + 6 + dx, oy + 6 + dy, 2, 2, petal)
    c.rect(ox + 6, oy + 6, 2, 2, (255, 230, 90))


def rock(c, ox, oy):
    for y in range(6):
        for x in range(10):
            if ((x - 4.5) / 5) ** 2 + ((y - 5) / 6) ** 2 <= 1:
                c.put(ox + 3 + x, oy + 10 + y, (140, 140, 150) if x < 5 else (110, 110, 122))


def cloud(c, ox, oy):
    for y in range(T):
        for x in range(T):
            d = min(((x - 5) ** 2 + (y - 9) ** 2) / 16, ((x - 10) ** 2 + (y - 8) ** 2) / 20,
                    ((x - 8) ** 2 + (y - 11) ** 2) / 30)
            if d <= 1:
                c.put(ox + x, oy + y, (250, 250, 255, 220))


def vine(c, ox, oy):
    for y in range(12):
        x = 7 + (1 if (y // 3) % 2 else 0)
        c.put(ox + x, oy + y, GRASS_DARK)
        if y % 4 == 2:
            c.put(ox + x + 1, oy + y, GRASS[0])
            c.put(ox + x - 1, oy + y + 1, GRASS[1])


def sky(c, ox, oy, top, bottom):
    # A flat colour, so the tile repeats without seams; `top` is the colour, `bottom` sets a few
    # lighter specks.
    for y in range(T):
        for x in range(T):
            c.put(ox + x, oy + y, bottom if hsh(x, y, ox) % 97 == 0 else top)


def wav(freqs, ms, decay):
    sr = 22050
    n = sr * ms // 1000
    out = bytearray()
    for i in range(n):
        t = i / sr
        f = freqs[0] + (freqs[1] - freqs[0]) * i / n
        env = math.exp(-decay * t)
        v = int(9000 * env * (1 if math.sin(2 * math.pi * f * t) >= 0 else -1) * 0.5
                + 9000 * env * math.sin(2 * math.pi * f * t) * 0.5)
        out += struct.pack("<h", v)
    hdr = b"RIFF" + struct.pack("<I", 36 + len(out)) + b"WAVEfmt " + struct.pack(
        "<IHHIIHH", 16, 1, 1, sr, sr * 2, 2, 16) + b"data" + struct.pack("<I", len(out))
    return hdr + bytes(out)


def main():
    os.makedirs(os.path.join(OUT, "sfx"), exist_ok=True)
    W, H = 256, 96
    c = Canvas(W, H)
    tiles = []
    gmap = {}
    for m in range(16):
        x, y = (m % 16) * T, 0
        ground(c, x, y, m)
        key = "ground_%d" % m
        gmap[str(m)] = key
        t = {"key": key, "role": "solid", "atlas": 0, "rect": [x, y, T, T], "autotile": "ground"}
        if m == 15:
            t["key"] = "ground"
            gmap[str(m)] = "ground"
        tiles.append(t)
    tiles.insert(0, tiles.pop())  # the plain block first: it is the base tile of the role
    row = 16
    spikes(c, 0, row)
    tiles.append({"key": "spikes", "role": "hazard", "atlas": 0, "rect": [0, row, T, T]})
    plank(c, 16, row)
    tiles.append({"key": "plank", "role": "oneway", "atlas": 0, "rect": [16, row, T, T]})
    note(c, 32, row, 0)
    note(c, 48, row, 1)
    tiles.append({"key": "note", "role": "collectible", "atlas": 0, "frames": [[32, row, T, T], [48, row, T, T]],
                  "anim": "beat"})
    flag(c, 64, row, 16, (90, 200, 255), 0)
    flag(c, 80, row, 16, (90, 200, 255), 2)
    tiles.append({"key": "checkpoint", "role": "checkpoint", "atlas": 0,
                  "frames": [[64, row, T, T], [80, row, T, T]], "anim": "beat"})
    tuft(c, 96, row)
    flower(c, 112, row, (240, 90, 140))
    flower(c, 128, row, (150, 110, 255))
    rock(c, 144, row)
    cloud(c, 160, row)
    vine(c, 176, row)
    tiles += [
        {"key": "tuft", "role": "decor", "atlas": 0, "rect": [96, row, T, T], "anchor": "on_ground", "weight": 120},
        {"key": "flower_pink", "role": "decor", "atlas": 0, "rect": [112, row, T, T], "anchor": "on_ground",
         "weight": 60},
        {"key": "flower_violet", "role": "decor", "atlas": 0, "rect": [128, row, T, T], "anchor": "on_ground",
         "weight": 60, "zone": "night"},
        {"key": "rock", "role": "decor", "atlas": 0, "rect": [144, row, T, T], "anchor": "on_ground", "weight": 40},
        {"key": "cloud", "role": "decor", "atlas": 0, "rect": [160, row, T, T], "anchor": "background", "weight": 4},
        {"key": "vine", "role": "decor", "atlas": 0, "rect": [176, row, T, T], "anchor": "under_ceiling",
         "weight": 80},
    ]
    sky(c, 192, row, (120, 190, 255), (200, 230, 255))
    sky(c, 208, row, (24, 28, 72), (70, 60, 130))
    sky(c, 224, row, (255, 150, 110), (255, 214, 150))
    tiles += [
        {"key": "sky_day", "role": "background", "atlas": 0, "rect": [192, row, T, T]},
        {"key": "sky_night", "role": "background", "atlas": 0, "rect": [208, row, T, T]},
        {"key": "sky_dusk", "role": "background", "atlas": 0, "rect": [224, row, T, T]},
    ]
    row = 32
    player(c, 0, row, 0)
    player(c, 16, row, 1)
    tiles.append({"key": "player", "role": "player", "atlas": 0, "frames": [[0, row, T, 24], [16, row, T, 24]],
                  "anim": "beat"})
    flag(c, 32, row, 32, (255, 214, 64), 0)
    flag(c, 48, row, 32, (255, 214, 64), 2)
    tiles.append({"key": "goal", "role": "goal", "atlas": 0, "frames": [[32, row, T, 32], [48, row, T, 32]],
                  "anim": "half_beat"})
    atlas = png(W, H, c.px)

    hw, hh = 256, 64
    hills = Canvas(hw, hh)
    for x in range(hw):
        top = int(36 + 10 * math.sin(x * 2 * math.pi / hw) + 6 * math.sin(x * 6 * math.pi / hw + 1))
        for y in range(top, hh):
            hills.put(x, y, (120, 170, 150, 255) if y < top + 2 else (96, 150, 132, 255))

    ex_rows = [  # bottom row first
        ["ground", "ground", "ground", "ground", "ground", "ground", "ground", "ground"],
        ["tuft", "", "flower_pink", "tuft", "rock", "", "flower_violet", "tuft"],
        ["", "", "", "", "", "", "", ""],
        ["", "cloud", "cloud", "", "", "", "cloud", ""],
        ["", "", "", "", "vine", "", "", ""],
        ["ground", "ground", "ground", "ground", "ground", "ground", "ground", "ground"],
    ]
    manifest = {
        "schema": "mpe.tileset/1",
        "id": "default",
        "name": "Meadow",
        "version": "1.0.0",
        "authors": ["beatstep contributors"],
        "license": "CC0-1.0",
        "description": "The default tileset: grass and dirt, spikes, planks, notes to collect, and three skies "
                       "that follow the song's sections.",
        "tile_px": T,
        "atlases": [{"file": "atlas.png"}],
        "tiles": tiles,
        "autotile": {"ground": {"mode": "bitmask4", "map": gmap}},
        "zones": {
            "default": {"labels": [], "background": "sky_day"},
            "night": {"labels": ["B", "verse"], "background": "sky_night", "tint": "#8c96ff"},
            "dusk": {"labels": ["C", "chorus"], "min_intensity": 500, "background": "sky_dusk", "tint": "#ffd08a"},
        },
        "parallax": [{"file": "hills.png", "factor_permille": 300, "beat_pulse": True}],
        "decor_example": {"width": 8, "height": len(ex_rows), "cells": [k for r in ex_rows for k in r]},
        "sfx": {"jump": "sfx/jump.wav", "land": "sfx/land.wav", "collect": "sfx/collect.wav",
                "checkpoint": "sfx/checkpoint.wav", "death": "sfx/death.wav", "goal": "sfx/goal.wav"},
    }
    files = {
        "tileset.json": (json.dumps(manifest, indent=1) + "\n").encode(),
        "atlas.png": atlas,
        "hills.png": png(hw, hh, hills.px),
        "sfx/jump.wav": wav((440, 880), 120, 18),
        "sfx/land.wav": wav((160, 90), 80, 40),
        "sfx/collect.wav": wav((1320, 1760), 140, 14),
        "sfx/checkpoint.wav": wav((660, 990), 260, 8),
        "sfx/death.wav": wav((300, 70), 400, 5),
        "sfx/goal.wav": wav((523, 1046), 600, 3),
        "LICENSE": b"CC0 1.0 Universal. The art and sounds in this tileset were drawn by code in\n"
                   b"tools/make_default_tileset.py and are dedicated to the public domain:\n"
                   b"https://creativecommons.org/publicdomain/zero/1.0/\n",
        "README.md": b"# Meadow\n\nThe default tileset. Regenerate with `python3 -I tools/make_default_tileset.py`\n"
                     b"and pack with `mpe-cli pack-tileset assets/tilesets/default assets/tilesets/default.mptiles`.\n",
    }
    for name, data in files.items():
        p = os.path.join(OUT, name)
        os.makedirs(os.path.dirname(p), exist_ok=True)
        with open(p, "wb") as f:
            f.write(data)
    print("wrote", len(files), "files to", os.path.relpath(OUT, ROOT))


if __name__ == "__main__":
    main()
