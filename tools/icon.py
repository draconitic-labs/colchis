#!/usr/bin/env python3
"""The Colchis icon: the golden ram's horn on a dark tile. Writes assets/icon*.svg and .png.

icon.svg serves 48 pixels and up; icon-small.svg serves 16 to 32: a thicker horn, no ridges."""

import math, pathlib, subprocess

OUT = pathlib.Path(__file__).resolve().parent.parent / "assets"


def horn(turns, r0, r1, w0, w1, start, cx, cy, n=160):
    """A tapering spiral as one filled outline, and the points along it for the ridges."""
    outer, inner = [], []
    for i in range(n + 1):
        t = i / n
        a = math.radians(start + 360 * turns * t)
        r = r0 * (r1 / r0) ** t
        w = w0 * (1 - t) ** 0.8 + w1
        outer.append((cx + (r + w / 2) * math.cos(a), cy + (r + w / 2) * math.sin(a)))
        inner.append((cx + (r - w / 2) * math.cos(a), cy + (r - w / 2) * math.sin(a)))
    d = "M" + " L".join(f"{x:.1f} {y:.1f}" for x, y in outer + inner[::-1]) + " Z"
    return d, outer, inner


def svg(small):
    turns, r0, r1, w0, w1, cx, cy = (1.25, 366, 104, 262, 34, 558, 446) if small else (1.5, 374, 96, 240, 22, 560, 446)
    d, outer, inner = horn(turns, r0, r1, w0, w1, 58, cx, cy)
    ridges = ""
    if not small:
        for i in range(12, 118, 13):
            (x1, y1), (x2, y2) = outer[i], inner[i]
            (bx, by) = outer[i + 5]
            ridges += f'<path d="M{x1:.1f} {y1:.1f} Q{(bx + x2) / 2:.1f} {(by + y2) / 2:.1f} {x2:.1f} {y2:.1f}" fill="none" stroke="#7a4a06" stroke-width="{16 * (1 - i / 170):.1f}" stroke-linecap="round" opacity=".75"/>'
    rim = "" if small else '<rect x="12" y="12" width="1000" height="1000" rx="212" fill="none" stroke="#39505f" stroke-width="24"/>'
    return f'''<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 1024 1024">
<defs><linearGradient id="t" x1="0" y1="0" x2="0" y2="1"><stop offset="0" stop-color="#1d3443"/><stop offset="1" stop-color="#0c1820"/></linearGradient>
<linearGradient id="g" x1=".15" y1="0" x2=".8" y2="1"><stop offset="0" stop-color="#ffe08a"/><stop offset=".5" stop-color="#f2b233"/><stop offset="1" stop-color="#c97d10"/></linearGradient></defs>
<rect width="1024" height="1024" rx="224" fill="{'#17303f' if small else 'url(#t)'}"/>{rim}
<path d="{d}" fill="{'#f7bd3f' if small else 'url(#g)'}" stroke="{'#f7bd3f' if small else 'url(#g)'}" stroke-width="18" stroke-linejoin="round"/>
{ridges}</svg>
'''


OUT.mkdir(exist_ok=True)
for name, small in [("icon", False), ("icon-small", True)]:
    (OUT / f"{name}.svg").write_text(svg(small))
subprocess.run(["magick", "-background", "none", "-density", "288", OUT / "icon.svg", "-resize", "512x512", OUT / "icon.png"], check=True)
