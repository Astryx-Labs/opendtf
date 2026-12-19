#!/usr/bin/env python3
"""Raw timeline for maintenance analysis: every write (multi-byte X/Y registers merged), every
read whose value changed for that register (status regs), latched POS, and motor triggers
annotated with the current 0x40C0 value.  python3 trace.py START END [--allreads]"""
import sys, os, struct
sys.path.insert(0, os.path.join(os.path.dirname(os.path.abspath(__file__)), '..', 'pass_analysis'))
from ops import window, clk

M32 = {0x4054: 'XLEN', 0x405c: 'XDIV', 0x4084: 'YLEN', 0x408c: 'YDIV', 0x4130: '4130', 0x4134: '4134',
       0x412c: '412C', 0x4128: '4128', 0x4078: '4078', 0x4060: '4060', 0x4064: '4064', 0x4068: '4068', 0x406c: '406C'}
M16 = {0x4050: 'XTAB', 0x4080: 'YTAB', 0x4120: '4120', 0x4124: '4124', 0x4126: '4126', 0x4160: '4160'}
R32 = {0x417c: 'POS', 0x413c: '413C', 0x4138: '4138', 0x4144: '4144', 0x4040: '4040', 0x4044: '4044', 0x4a04: '4A04'}
IDLE_W = {0x4008: {0x11}, 0x4108: {0x00, 0x08}}

def run(lo, hi, allreads=False, out=print):
    ops = window(lo, hi)
    wmap = {}
    for tab, n in ((M32, 4), (M16, 2)):
        for b, nm in tab.items():
            for i in range(n): wmap[b + i] = (b, nm, i, n)
    for i in range(12): wmap[0x4150 + i] = (0x4150, '4150..B', i, 12)
    rmap = {b + i: (b, nm, i) for b, nm in R32.items() for i in range(4)}
    acc, racc, last, regs = {}, {}, {}, {}
    c0 = None
    for t, k, a, v in ops:
        if k in ('Q',): continue
        if k == 'D': out(f'{clk(t)} DATA {a} bytes'); continue
        if a >= 0x5000 or 0x41c0 <= a <= 0x41c2: continue
        if k == 'W':
            if a in IDLE_W and v in IDLE_W[a]: continue
            if a in wmap:
                b, nm, i, n = wmap[a]; acc.setdefault(b, {})[i] = v
                if len(acc[b]) == n:
                    val = sum(acc[b][j] << 8 * j for j in range(n)); del acc[b]; regs[nm] = val
                    out(f'{clk(t)} W {nm} = {val} ({val:#x})' if n < 12 else f'{clk(t)} W {nm} = {val.to_bytes(12,"little").hex()}')
                continue
            if a == 0x40c0: c0 = v
            note = ''
            if a == 0x400b and v & 1:
                note = f'   <-- TRIGGER 400b={v:02x} 40c0={c0 and hex(c0)} XLEN={regs.get("XLEN")} XTAB={regs.get("XTAB")} XDIV={regs.get("XDIV")}'
            if a == 0x40a4 and v == 1:
                note = f'   <-- YFEED YLEN={regs.get("YLEN")} YTAB={regs.get("YTAB")}'
            out(f'{clk(t)} W {a:04x}={v:02x}{note}')
        else:
            if a in rmap:
                b, nm, i = rmap[a]; racc.setdefault(b, {})[i] = v
                if i == 3:
                    val = struct.unpack('<i', bytes(racc[b].get(j, 0) for j in range(4)))[0]; racc[b] = {}
                    if allreads or last.get(nm) != val: out(f'{clk(t)} R {nm} = {val}')
                    last[nm] = val
                continue
            if a == 0x40c0: c0 = v
            if allreads or last.get(a) != v:
                out(f'{clk(t)} R {a:04x}={v:02x}')
            last[a] = v

if __name__ == '__main__':
    a = [x for x in sys.argv[1:] if not x.startswith('--')]
    run(a[0], a[1], '--allreads' in sys.argv)
