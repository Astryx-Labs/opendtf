#!/usr/bin/env python3
"""Structured extraction of the maintenance operations (start-up cap, load ink, cleans) in captures
005 and 006: pump intervals, tray moves with height bookkeeping, X moves with encoder before/after,
410B=DE blocks, idle-motor (4A0F/4078) writes, and the distinct values of every status register read.

python3 cleans.py            -> summary of every operation (006 and the 005 clean)
python3 cleans.py --polls    -> also the distinct read values per register in each operation
Used by verify006.py (import: OPERATIONS, extract())."""
import sys, os, struct, collections
sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from ops import all_ops, ops005, T, clk
from motor_cmds import triggers

# (name, capture, start, end). Windows from the tap-21005 log / panel text (006) and MAINT_SPEC (005).
OPERATIONS = [
    ('startup-006', '006', '18:52:09.000', '18:52:23.000'),
    ('loadink-006', '006', '18:52:29.500', '18:52:36.500'),
    ('clean1-006',  '006', '18:52:50.300', '18:53:29.000'),
    ('clean2-006',  '006', '18:53:31.700', '18:54:10.100'),
    ('clean3-006',  '006', '18:54:10.200', '18:54:50.000'),
    ('startup-005', '005', '13:17:31.000', '13:17:46.000'),
    ('clean-005',   '005', '13:35:46.700', '13:36:25.000'),
]

def ops_of(cap):
    return all_ops() if cap == '006' else ops005()

def extract(name):
    nm, cap, lo, hi = next(o for o in OPERATIONS if o[0] == name)
    lo, hi = T(lo), T(hi)
    allops = ops_of(cap)
    ops = [o for o in allops if lo <= o[0] <= hi]
    # motor triggers: run the tracker over a little context before the window so profile regs are known
    ctx = [o for o in allops if lo - 30 <= o[0] <= hi + 3]
    mv = [m for m in triggers(ctx) if lo <= m['t'] <= hi]
    pumps, on = [], None
    de, de_on = [], None
    idle = []
    regs = collections.defaultdict(collections.Counter)
    posr, acc = [], {}
    for t, k, a, v in ops:
        if k == 'W' and a == 0x401e:
            if v & 2 and on is None: on = t
            elif not v & 2 and on is not None: pumps.append((on, t)); on = None
        if k == 'W' and a == 0x410b:
            if v == 0xde and de_on is None: de_on = t
            elif v != 0xde and de_on is not None: de.append((de_on, t)); de_on = None
        if k == 'W' and (a == 0x4a0f or 0x4078 <= a <= 0x407b): idle.append((t, a, v))
        if k == 'R':
            if 0x417c <= a <= 0x417f:
                acc[a - 0x417c] = v
                if a == 0x417f: posr.append((t, struct.unpack('<i', bytes(acc.get(i, 0) for i in range(4)))[0]))
            elif not (0x41c0 <= a <= 0x41c3 or a >= 0x5000 or 0x4a04 <= a <= 0x4a07 or 0x40d0 <= a <= 0x40d6):
                regs[a][v] += 1
    if on is not None: pumps.append((on, None))
    # tray bookkeeping: height in steps above the sensor
    h = None; trays = []; xs = []
    for m in mv:
        if m['cmd'] & 0x80:
            up = m['c0'] == 0x3a
            if up: h = (h if h is not None else 0) + m['len'] if h is not None else None
            else: h = 0 if m['st'] == 0x13 else (h - m['len'] if h is not None else None)
            trays.append(dict(t=m['t'], dir='UP' if up else 'DOWN', len=m['len'], end=m['st'], done=m['done'],
                              sts=m['sts'], h=h))
        else:
            before = [p for t, p in posr if t <= m['t']]
            after = [p for t, p in posr if m['done'] and t >= m['t'] + m['done']]
            xs.append(dict(t=m['t'], dir='AWAY' if m['cmd'] == 0x43 else 'HOME', len=m['len'], tab=m['tab'],
                           div=m['div'], pos0=before[-1] if before else None, pos1=after[0] if after else None,
                           pos_settled=after[1] if len(after) > 1 else None, done=m['done'], c0=m['c0']))
    return dict(name=nm, cap=cap, lo=lo, hi=hi, pumps=pumps, trays=trays, xs=xs, de=de, idle=idle,
                regs=regs, pos=posr, motors=mv, ops=ops)

def show(name, polls=False):
    e = extract(name)
    print(f"== {name} ({e['cap']}) {clk(e['lo'])} .. {clk(e['hi'])}")
    ev = []
    for a, b in e['pumps']:
        ev.append((a, f"PUMP on {b - a:.3f} s (off {clk(b)})" if b else 'PUMP on (no off in window!)'))
    for d in e['trays']:
        ev.append((d['t'], f"TRAY {d['dir']:4s} len={d['len']} 400f={'/'.join('%02x' % s for s in d['sts'])} "
                           f"done {d['done']:.2f}s -> height {d['h']}"))
    for x in e['xs']:
        ev.append((x['t'], f"X {x['dir']:4s} len={x['len']} tab={x['tab']} div={x['div']} 40c0={x['c0']:#x} "
                           f"pos {x['pos0']} -> {x['pos1']} (settled {x['pos_settled']}) done {x['done']:.2f}s"))
    for a, b in e['de']:
        ev.append((a, f"410B=DE for {b - a:.3f} s"))
    i = 0; idl = e['idle']
    while i < len(idl):
        t, a, v = idl[i]
        if a == 0x4a0f:
            ev.append((t, f"IDLE-MOTOR {'stop' if v == 0 else 'restore'} (4a0f={v:02x})"))
        i += 1
    for t, s in sorted(ev): print(' ', clk(t), s)
    if polls:
        for a in sorted(e['regs']):
            print(f'    R {a:04x}:', ' '.join(f'{v:02x}x{c}' for v, c in sorted(e['regs'][a].items())))
    return e

if __name__ == '__main__':
    names = [a for a in sys.argv[1:] if not a.startswith('--')] or [o[0] for o in OPERATIONS]
    for n in names: show(n, '--polls' in sys.argv)
