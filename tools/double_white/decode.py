#!/usr/bin/env python3
"""Fast pass-buffer decoder + placement (same layout as raster_model.decode_bits/_place, pure Python).

dots(buf) -> list of (col, r, q') ; place(dots, dir, X0, X1, base) -> (r, x, y, q, plane)
X0/X1 come from 0x4130: AWAY X0 = 4130 - 2976 ; HOME X1 = 4130 - 3550 ; W = 0x4134 = X1 - X0 + 563.
"""
import re, sys, os
sys.path.insert(0, os.path.join(os.path.dirname(__file__), '..'))
import raster_model as rm

OFF, VOFF, SPAN = rm.OFF, rm.VOFF, rm.SPAN
_NZ = re.compile(rb'[^\x00]')
_BITS = [[b for b in range(8) if v >> b & 1] for v in range(256)]


def dots(buf):
    out = []
    for m in _NZ.finditer(buf):
        i = m.start(); v = buf[i]
        col, k = divmod(i, 720)
        g, kk = divmod(k, 16)
        if kk >= 12:
            continue
        r, b = divmod(kk, 2)
        s = g + b
        if g == 44 and b == 1 and col % 2 == 0:
            col += 1; s = 0
        for bit in _BITS[v]:
            out.append((col, r, 8 * s + bit))
    return out


def window(p):
    """(X0, X1) from the pass's register table entry."""
    W = p['W']
    if p['dir'] == 'AWAY':
        X0 = p['fire'] - 2976; X1 = X0 + W - SPAN - 1
    else:
        X1 = p['fire'] - 3550; X0 = X1 - W + SPAN + 1
    return X0, X1


def place(ds, away, X0, X1):
    """yield (r, x, q, plane); y is left to the caller (y = base + 8q + VOFF[r])."""
    for col, r, qq in ds:
        q = qq % 180
        x = col + X0 - OFF[r] if away else X1 - col + SPAN - OFF[r]
        yield r, x, q, qq // 180


def check_buffer(buf, p):
    """sanity: bytes in pad lanes (kk>=12) must be zero; returns count of non-zero pad bytes."""
    bad = 0
    for m in _NZ.finditer(buf):
        if m.start() % 16 >= 12:
            bad += 1
    return bad
