#!/usr/bin/env python3
"""Bake a TTF/WOFF into the game's signed-distance font atlas.

    pip install pillow numpy scipy
    python3 tools/font/gen_atlas.py FONT.woff engine/render/assets

Writes font_sdf.png (16 x 8 cells, ASCII 0..128) and font_advance.txt (one advance
per glyph, in the 8-unit em the HUD layout uses). Every advance is at most 8 units,
so text is never wider than the fixed 8-unit grid the layout code allows for.
"""
import sys
import numpy as np
from PIL import Image, ImageDraw, ImageFont
from scipy.ndimage import distance_transform_edt as edt

CELL = 64      # atlas texels per cell
UNITS = 12.0   # text units covered by a cell
PAD = 2.0      # units left/above the glyph origin
EM = 9.8       # font size in units
BASE = 7.2     # baseline, units below the text's top edge
SPREAD = 1.2   # distance range, units each side of the edge
SS = 8         # supersampling

font_path, out = sys.argv[1], sys.argv[2]
k = CELL / UNITS * SS
font = ImageFont.truetype(font_path, round(EM * k))
atlas = np.zeros((8 * CELL, 16 * CELL), np.uint8)
adv = []
for g in range(128):
    ch = chr(g)
    if g < 32 or g == 127:
        adv.append(0.0)
        continue
    a = font.getlength(ch) / k
    # Digits share one width so counters and timers don't jitter.
    slot = font.getlength("0") / k if ch.isdigit() else a
    squeeze = min(1.0, 7.9 / slot)
    adv.append(slot * squeeze)
    n = CELL * SS
    im = Image.new("L", (n, n), 0)
    ImageDraw.Draw(im).text(((PAD + (slot - a) / 2) * k, (PAD + BASE) * k), ch, font=font, fill=255, anchor="ls")
    if squeeze < 1.0:
        x0 = PAD * k
        im = im.transform((n, n), Image.AFFINE, (1 / squeeze, 0, x0 - x0 / squeeze, 0, 1, 0), Image.BILINEAR)
    m = np.asarray(im) > 127
    d = (edt(m) - edt(~m)) / k
    d = d.reshape(CELL, SS, CELL, SS).mean(axis=(1, 3))
    y, x = g // 16 * CELL, g % 16 * CELL
    atlas[y:y + CELL, x:x + CELL] = np.clip((d / SPREAD * 0.5 + 0.5) * 255, 0, 255) if m.any() else 0
Image.fromarray(atlas).save(f"{out}/font_sdf.png")
with open(f"{out}/font_advance.txt", "w") as f:
    f.write("\n".join(f"{a:.3f}" for a in adv) + "\n")
print("widest", max(adv))
