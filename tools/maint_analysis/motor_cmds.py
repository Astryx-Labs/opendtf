#!/usr/bin/env python3
"""Every motor trigger in the capture (0x400B strobe with bit 0), with the profile registers,
0x40C0 at trigger time, latched POS before/after, how long until 0x400F bit 0 came back,
the final 0x400F value and 0x4A0C before/after.  python3 motor_cmds.py [START END]"""
import sys, os, struct
sys.path.insert(0, os.path.join(os.path.dirname(os.path.abspath(__file__)), '..', 'pass_analysis'))
from ops import all_ops, clk, T

def triggers(ops):
    regs = {}; c0 = None; pos = None; acc = {}; a4a0c = None
    out = []; cur = None
    for t, k, a, v in ops:
        if k == 'W':
            if 0x4050 <= a <= 0x405f: regs[a] = v
            if a == 0x40c0: c0 = v
            if a == 0x400b and v & 1:
                g = lambda b, n: sum(regs.get(b + i, 0) << 8 * i for i in range(n))
                cur = dict(t=t, cmd=v, c0=c0, len=g(0x4054, 4), tab=g(0x4050, 2), div=g(0x405c, 4),
                           pos0=pos, c_before=a4a0c, done=None, st=None, pos1=None, c_after=None, sts=[])
                out.append(cur)
        elif k == 'R':
            if a == 0x40c0: c0 = v
            if 0x417c <= a <= 0x417f:
                acc[a - 0x417c] = v
                if a == 0x417f:
                    pos = struct.unpack('<i', bytes(acc.get(i, 0) for i in range(4)))[0]
                    if cur and cur['done'] and cur['pos1'] is None: cur['pos1'] = pos
            if a == 0x4a0c:
                a4a0c = v
                if cur and cur['done'] and cur['c_after'] is None: cur['c_after'] = v
            if a == 0x400f and cur and cur['done'] is None:
                if not cur['sts'] or cur['sts'][-1] != v: cur['sts'].append(v)
                if v & 1 and t > cur['t'] + 0.01:
                    cur['done'] = t - cur['t']; cur['st'] = v
    return out

def fmt(m):
    kind = {0x41: 'X-HOME', 0x43: 'X-AWAY', 0xc1: 'C4-seq', 0xc3: 'C6-seq'}.get(m['cmd'], hex(m['cmd']))
    return (f"{clk(m['t'])} {kind:7s} 40c0={m['c0'] and hex(m['c0'])} len={m['len']:>10d} tab={m['tab']:4d} div={m['div']:>10d} "
            f"pos {m['pos0']}->{m['pos1']} done={m['done'] and round(m['done'],2)}s 400f={'/'.join('%02x'%s for s in m['sts'])} "
            f"4a0c {m['c_before']}->{m['c_after']}")

if __name__ == '__main__':
    ops = all_ops()
    if len(sys.argv) > 2:
        lo, hi = T(sys.argv[1]), T(sys.argv[2]); ops = [o for o in ops if lo <= o[0] <= hi]
    ms = triggers(ops)
    only_c = '--c' in sys.argv
    for m in ms:
        if only_c and not m['cmd'] & 0x80: continue
        print(fmt(m))
