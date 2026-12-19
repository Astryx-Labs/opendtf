#!/usr/bin/env python3
"""What the vendor's flash bookkeeping changes (capture 006, and the capture-005 start-up).
For every 0x40D0=0x1D (program) it compares the 4096 bytes written to the 0x5000 window just before
with the image read from the same slot (0x40D0=0x01) just before that, and prints the changed offsets
as little-endian u32 words.  READ-ONLY ANALYSIS. OpenDTF must never issue 0x40D0=0x1D or write 0x5000+.
python3 flash_diff.py [005]"""
import sys, os, struct
sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from ops import all_ops, ops005, clk

def blocks(ops):
    """Yield (t, cmd, slot, image_dict) for each 40D0 command, image = 5000-window traffic after it."""
    p = {}; cur = None; out = []
    for t, k, a, v in ops:
        if k == 'W' and 0x40d1 <= a <= 0x40d5: p[a] = v
        elif k == 'W' and a == 0x40d0:
            cur = dict(t=t, cmd=v, slot=p.get(0x40d4), R={}, W={}); out.append(cur)
        elif cur and a >= 0x5000 and a <= 0x5fff and k in 'RW':
            cur[k][a - 0x5000] = v
    return out

def run(ops, label):
    bl = blocks(ops); last_read = {}; pending_w = None; n = 0
    for b in bl:
        if b['cmd'] == 0x01 and b['R']: last_read[b['slot']] = b['R']
        if b['cmd'] == 0x01 and b['W']: pending_w = b['W']
        if b['cmd'] == 0x1d:
            n += 1
            img = pending_w or {}
            old = last_read.get(b['slot'], {})
            words = sorted({o & ~3 for o in img if img.get(o) != old.get(o)})
            desc = []
            for w in words:
                ov = struct.unpack('<I', bytes(old.get(w + i, 0) for i in range(4)))[0]
                nv = struct.unpack('<I', bytes(img.get(w + i, 0) for i in range(4)))[0]
                desc.append(f'+{w:#05x}: {ov} -> {nv} ({nv - ov:+d})')
            print(f'{label} {clk(b["t"])} PROGRAM slot {b["slot"]:#04x}: {len(img)} bytes written, '
                  f'{len(words)} words changed: ' + '; '.join(desc[:12]))
            pending_w = b['W'] or None
    return n

if __name__ == '__main__':
    if '005' in sys.argv:
        o5 = ops005(); o = [x for x in o5 if x[0] < o5[0][0] + 20]; run(o, '005-startup')
    else:
        run(all_ops(), '006')
