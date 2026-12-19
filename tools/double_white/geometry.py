#!/usr/bin/env python3
"""Weave geometry for normal and double white volume (capture 008).

    base(n) = Y0 - LEAD + STEP*n + D[n % 8]          D = [0,4,7,1,3,5,2,6]
    normal: STEP 40, LEAD 1404     double: STEP 16, LEAD 1428      (both: LEAD = 1444 - STEP)
    nozzle q of head row r prints image row y = base(n) + 8q + VOFF[r]
    colour rows q 90..179, white rows q 0..89 (unchanged)
"""
import sys, os
sys.path.insert(0, os.path.join(os.path.dirname(__file__), '..'))
import raster_model as rm

D = [0, 4, 7, 1, 3, 5, 2, 6]
GEOM = {'normal': dict(step=40, lead=1404), 'double': dict(step=16, lead=1428)}


def base(mode, n, Y0=0):
    g = GEOM[mode]
    return Y0 - g['lead'] + g['step'] * n + D[n % 8]


def covering(mode, r, yrel):
    """[(n, q)] of all passes whose head row r nozzle lands on relative row yrel."""
    lo, hi = rm.qrange(r)[0], rm.qrange(r)[-1]
    out = []
    n = 0
    while True:
        b = base(mode, n) + rm.VOFF[r]
        if b + 8 * lo > yrel:
            break
        d = yrel - b
        if d % 8 == 0 and lo <= d // 8 <= hi:
            out.append((n, d // 8))
        n += 1
    return out
