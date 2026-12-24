#!/usr/bin/env python3
"""Write the web app icons (icon-180/192/512.png): a pink blob with eyes on the navy background.
Standard library only; run it again to regenerate."""
import struct, sys, zlib, math

def png(path, n):
    bg, body, ink, white = (5, 6, 15), (255, 79, 139), (20, 12, 30), (245, 245, 250)
    rows = []
    cx, cy = n / 2, n * 0.54
    r = n * 0.30
    for y in range(n):
        row = bytearray([0])
        for x in range(n):
            # Wobbly blob: a circle whose radius breathes a little with the angle.
            ang = math.atan2(y - cy, x - cx)
            rr = r * (1 + 0.05 * math.sin(3 * ang + 0.6) + 0.03 * math.sin(5 * ang))
            d = math.hypot(x - cx, y - cy)
            col = bg
            if d < rr * 1.06:
                col = ink
            if d < rr:
                col = body
            for sx in (-1, 1):
                ex, ey = cx + sx * r * 0.36, cy - r * 0.12
                if math.hypot((x - ex) / 1.0, (y - ey) / 1.25) < r * 0.2:
                    col = white
                if math.hypot((x - ex - sx * 0.02 * n) / 1.0, (y - ey) / 1.25) < r * 0.09:
                    col = ink
            row += bytes(col)
        rows.append(bytes(row))
    raw = b"".join(rows)
    def chunk(t, d):
        c = struct.pack(">I", len(d)) + t + d
        return c + struct.pack(">I", zlib.crc32(t + d) & 0xFFFFFFFF)
    data = b"\x89PNG\r\n\x1a\n" + chunk(b"IHDR", struct.pack(">IIBBBBB", n, n, 8, 2, 0, 0, 0)) + chunk(b"IDAT", zlib.compress(raw, 9)) + chunk(b"IEND", b"")
    open(path, "wb").write(data)

for n in (180, 192, 512):
    png(f"icon-{n}.png", n)
