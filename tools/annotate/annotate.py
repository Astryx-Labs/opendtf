#!/usr/bin/env python3
"""Draw numbered callouts, boxes and arrows on a screenshot for the user guide.

    tools/annotate/annotate.py tools/annotate/specs/overview.json

A spec (JSON) names the source image, the output and the marks, in the source
image's pixels:

    {"src": "docs/guide/img/overview.jpg", "out": "docs/guide/img/annotated/overview.jpg",
     "marks": [
       {"box": [x, y, w, h], "n": 1, "at": "tl"},          # a highlight box, number at a corner
       {"dot": [x, y], "n": 2},                            # a number alone
       {"arrow": [[x1, y1], [x2, y2]]},                   # an arrow
       {"label": [x, y], "text": "Drag here"}             # a short label
     ]}

The page is drawn by headless Chrome (CHROME to override the macOS path) at
the image's own size, then saved as JPEG with sips (macOS) or kept as PNG.
Paths are relative to the repo root. Numbers match the list under the figure.
"""

import html
import json
import os
import struct
import subprocess
import sys
import tempfile

ROOT = os.path.abspath(os.path.join(os.path.dirname(__file__), "..", ".."))
CHROME = os.environ.get(
    "CHROME", "/Applications/Google Chrome.app/Contents/MacOS/Google Chrome"
)
ACCENT = "#ffb020"


def image_size(path):
    with open(path, "rb") as f:
        head = f.read(26)
        if head[:8] == b"\x89PNG\r\n\x1a\n":
            return struct.unpack(">II", head[16:24])
        f.seek(2)
        while True:
            marker, = struct.unpack(">H", f.read(2))
            length, = struct.unpack(">H", f.read(2))
            if marker in (0xFFC0, 0xFFC1, 0xFFC2):
                f.read(1)
                h, w = struct.unpack(">HH", f.read(4))
                return w, h
            f.seek(length - 2, 1)


def badge(x, y, n):
    return (
        f'<g><circle cx="{x}" cy="{y}" r="13" fill="{ACCENT}" stroke="#111" stroke-width="2"/>'
        f'<text x="{x}" y="{y + 5}" text-anchor="middle" font-family="Inter, Helvetica, Arial, sans-serif" '
        f'font-size="15" font-weight="700" fill="#111">{n}</text></g>'
    )


def corner(box, at):
    x, y, w, h = box
    return {
        "tl": (x, y),
        "tr": (x + w, y),
        "bl": (x, y + h),
        "br": (x + w, y + h),
        "l": (x, y + h / 2),
        "r": (x + w, y + h / 2),
        "t": (x + w / 2, y),
        "b": (x + w / 2, y + h),
    }[at]


def svg(marks, w, h):
    out = [
        f'<svg xmlns="http://www.w3.org/2000/svg" width="{w}" height="{h}" viewBox="0 0 {w} {h}">',
        f'<defs><marker id="a" markerWidth="10" markerHeight="10" refX="8" refY="5" orient="auto">'
        f'<path d="M0,0 L10,5 L0,10 z" fill="{ACCENT}"/></marker></defs>',
    ]
    for m in marks:
        if "box" in m:
            x, y, bw, bh = m["box"]
            out.append(
                f'<rect x="{x}" y="{y}" width="{bw}" height="{bh}" rx="6" fill="{ACCENT}" fill-opacity="0.08" '
                f'stroke="{ACCENT}" stroke-width="2.5"/>'
            )
            if "n" in m:
                cx, cy = corner(m["box"], m.get("at", "tl"))
                out.append(badge(cx, cy, m["n"]))
        elif "dot" in m:
            out.append(badge(m["dot"][0], m["dot"][1], m["n"]))
        elif "arrow" in m:
            (x1, y1), (x2, y2) = m["arrow"]
            out.append(
                f'<line x1="{x1}" y1="{y1}" x2="{x2}" y2="{y2}" stroke="{ACCENT}" stroke-width="3" marker-end="url(#a)"/>'
            )
        elif "label" in m:
            x, y = m["label"]
            t = html.escape(m["text"])
            out.append(
                f'<g><rect x="{x - 6}" y="{y - 17}" width="{len(m["text"]) * 8 + 12}" height="24" rx="5" fill="#111" '
                f'fill-opacity="0.85" stroke="{ACCENT}"/><text x="{x}" y="{y}" font-family="Inter, Helvetica, Arial, sans-serif" '
                f'font-size="14" font-weight="600" fill="#fff">{t}</text></g>'
            )
    out.append("</svg>")
    return "".join(out)


def main(spec_path):
    spec = json.load(open(spec_path))
    src = os.path.join(ROOT, spec["src"])
    out = os.path.join(ROOT, spec["out"])
    w, h = image_size(src)
    page = (
        "<!doctype html><meta charset='utf-8'><style>html,body{margin:0;background:#000}"
        f"div{{position:relative;width:{w}px;height:{h}px}}img,svg{{position:absolute;left:0;top:0}}</style>"
        f"<div><img src='file://{src}' width='{w}' height='{h}'>{svg(spec['marks'], w, h)}</div>"
    )
    os.makedirs(os.path.dirname(out), exist_ok=True)
    with tempfile.TemporaryDirectory() as tmp:
        page_path = os.path.join(tmp, "page.html")
        open(page_path, "w").write(page)
        png = os.path.join(tmp, "shot.png")
        subprocess.run(
            [
                CHROME,
                "--headless=new",
                "--disable-gpu",
                "--hide-scrollbars",
                "--allow-file-access-from-files",
                f"--window-size={w},{h}",
                "--force-device-scale-factor=1",
                f"--screenshot={png}",
                f"file://{page_path}",
            ],
            check=True,
            stdout=subprocess.DEVNULL,
            stderr=subprocess.DEVNULL,
        )
        if out.lower().endswith((".jpg", ".jpeg")):
            subprocess.run(
                ["sips", "-s", "format", "jpeg", "-s", "formatOptions", "85", png, "--out", out],
                check=True,
                stdout=subprocess.DEVNULL,
            )
        else:
            os.replace(png, out)
    print(spec["out"])


if __name__ == "__main__":
    for p in sys.argv[1:]:
        main(p)
