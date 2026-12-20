#!/usr/bin/env python3
"""Fit OpenDTF's built-in M1630 color model (tools/color/BUILTIN_PROFILE.md).

Needs numpy and the owner's own files (read at run time, never committed):

    export OPENDTF_PMM=…/printer.pmm OPENDTF_REFERENCE=…/ISOcoated_v2_eci.icc
    cargo build --release -p opendtf-rip --example builtin_color_sample
    EX=target/release/examples/builtin_color_sample
    $EX sample samples.csv 17       # r g b K C M Y L a b through the reference route
    $EX sample check.csv 13         # a separate check grid
    python3 tools/color/builtin_fit/fit.py samples.csv check.csv > lattice.txt

Prints the 125 lattice rows for `LATTICE` in crates/opendtf-rip/src/builtin_m1630.rs
and, on stderr, ΔE2000 on both grids (Lab through the printer profile, via the
example's `lab` mode).
"""
import os, subprocess, sys, tempfile
import numpy as np

KNOTS = np.array([0.0, 0.2, 0.4, 0.65, 1.0])   # sRGB levels of the lattice nodes
N = len(KNOTS)
POWER = 0.8                                     # fit ink^POWER; the model applies ^(1/POWER)
MAX_INK = np.array([0.847, 1.0, 1.0, 1.0])     # K C M Y clips
LIMIT = 1.8                                     # total ink
EX = os.environ.get('EX', 'target/release/examples/builtin_color_sample')


def cells(x):
    """Lattice coordinate (0..N-1) of sRGB levels through the knots."""
    return np.interp(x, KNOTS, np.arange(N, dtype=float))


def design(rgb):
    """Tetrahedral interpolation weights: (samples, N^3)."""
    t = cells(rgb)
    i0 = np.minimum(np.floor(t).astype(int), N - 2)
    f = t - i0
    A = np.zeros((len(rgb), N ** 3))
    rows = np.arange(len(rgb))
    order = np.argsort(-f, axis=1)
    fs = np.take_along_axis(f, order, 1)
    lin = lambda i: (i[:, 0] * N + i[:, 1]) * N + i[:, 2]
    cur = i0.copy()
    np.add.at(A, (rows, lin(cur)), 1 - fs[:, 0])
    for k in range(3):
        cur = cur.copy()
        cur[rows, order[:, k]] += 1
        np.add.at(A, (rows, lin(cur)), fs[:, k] - (fs[:, k + 1] if k < 2 else 0))
    return A


def model(rgb, th):
    p = np.clip(design(rgb) @ th, 0, None) ** (1 / POWER)
    p = np.minimum(np.clip(p, 0, 1), MAX_INK)
    tot = p.sum(1, keepdims=True)
    return np.where(tot > LIMIT, p * LIMIT / np.maximum(tot, 1e-9), p)


def de2000(l1, l2):
    L1, a1, b1 = l1.T; L2, a2, b2 = l2.T
    Cb = (np.hypot(a1, b1) + np.hypot(a2, b2)) / 2
    G = 0.5 * (1 - np.sqrt(Cb ** 7 / (Cb ** 7 + 25 ** 7)))
    a1p, a2p = (1 + G) * a1, (1 + G) * a2
    C1p, C2p = np.hypot(a1p, b1), np.hypot(a2p, b2)
    h1p = np.degrees(np.arctan2(b1, a1p)) % 360; h2p = np.degrees(np.arctan2(b2, a2p)) % 360
    dh = h2p - h1p
    dh = np.where(C1p * C2p == 0, 0, np.where(dh > 180, dh - 360, np.where(dh < -180, dh + 360, dh)))
    dHp = 2 * np.sqrt(C1p * C2p) * np.sin(np.radians(dh / 2))
    Lbp = (L1 + L2) / 2; Cbp = (C1p + C2p) / 2; hs = h1p + h2p
    hbp = np.where(C1p * C2p == 0, hs, np.where(np.abs(h1p - h2p) > 180,
                   np.where(hs < 360, (hs + 360) / 2, (hs - 360) / 2), hs / 2))
    T = (1 - 0.17 * np.cos(np.radians(hbp - 30)) + 0.24 * np.cos(np.radians(2 * hbp))
         + 0.32 * np.cos(np.radians(3 * hbp + 6)) - 0.20 * np.cos(np.radians(4 * hbp - 63)))
    Rc = 2 * np.sqrt(Cbp ** 7 / (Cbp ** 7 + 25 ** 7))
    Sl = 1 + 0.015 * (Lbp - 50) ** 2 / np.sqrt(20 + (Lbp - 50) ** 2)
    Sc = 1 + 0.045 * Cbp; Sh = 1 + 0.015 * Cbp * T
    Rt = -np.sin(np.radians(60 * np.exp(-((hbp - 275) / 25) ** 2))) * Rc
    dCp = C2p - C1p
    return np.sqrt(((L2 - L1) / Sl) ** 2 + (dCp / Sc) ** 2 + (dHp / Sh) ** 2 + Rt * (dCp / Sc) * (dHp / Sh))


def lab_of(inks):
    with tempfile.TemporaryDirectory() as d:
        i, o = os.path.join(d, 'in.txt'), os.path.join(d, 'out.txt')
        np.savetxt(i, inks, fmt='%.6f')
        subprocess.run([EX, 'lab', i, o], check=True)
        return np.loadtxt(o)


def main():
    train = np.loadtxt(sys.argv[1])
    rgb, ink = train[:, :3] / 255, train[:, 3:7]
    A = design(rgb)
    white = N ** 3 - 1                       # paper white prints no ink
    keep = [j for j in range(N ** 3) if j != white]
    th = np.zeros((N ** 3, 4))
    for ch in range(4):
        th[keep, ch] = np.linalg.lstsq(A[:, keep], ink[:, ch] ** POWER, rcond=None)[0]
    th = np.round(th, 4)
    th[white] = 0
    for name, path in (('fit grid', sys.argv[1]),) + ((('check grid', sys.argv[2]),) if len(sys.argv) > 2 else ()):
        d = np.loadtxt(path)
        de = de2000(d[:, 7:10], lab_of(model(d[:, :3] / 255, th)))
        print(f'{name}: ΔE00 mean {de.mean():.2f} p95 {np.percentile(de, 95):.2f} max {de.max():.2f}', file=sys.stderr)
    for r in th:
        print('    [' + ', '.join(f'{x:.4f}' for x in r) + '],')


if __name__ == '__main__':
    main()
