#!/usr/bin/env python3
"""Relate every X move to latched position reads.
For each move: issue time, position read just before issue (p0), steps, direction, and the
turn-around position (extreme POS reached before the carriage reverses), plus the
position read right after the move's start.  Prints per-group least-squares fits."""
import sys, struct, json
from ops import all_ops, clk
from passes import WIN
from sem import events
from ops import window

def moves(k):
    ev = list(events(window(*WIN[k])))
    pos = [(t, int(s.split('=')[1])) for t, s in ev if s.startswith('R POS')]
    mv = []
    for t, s in ev:
        if s.startswith('XMOVE'):
            p = dict(x.split('=') for x in s.split()[2:])
            before = [q for q in pos if q[0] <= t]
            mv.append(dict(t=t, dir=s.split()[1], steps=int(p['len']), tab=int(p['tab']), div=int(p['div']),
                           p0=before[-1][1] if before else None, p0_age=(t - before[-1][0]) if before else None,
                           p_prev=before[-2][1] if len(before) > 1 else None))
    for i, m in enumerate(mv):
        t_end = mv[i + 1]['t'] + 0.4 if i + 1 < len(mv) else m['t'] + 3
        seg = [p for tt, p in pos if m['t'] <= tt <= t_end]
        if not seg: m['turn'] = None; continue
        if m['dir'] == 'AWAY': m['turn'] = max(seg)
        else: m['turn'] = min(seg)
    return mv

if __name__ == '__main__':
    out = {}
    for k in WIN:
        mv = moves(k); out[k] = mv
        print('==', k)
        for m in mv:
            if m['steps'] > 10**8: print(f"  {clk(m['t'])} {m['dir']:9s} SEEK p0={m['p0']} turn={m['turn']}"); continue
            sg = 1 if m['dir'] == 'AWAY' else -1
            pred = m['p0'] + sg * m['steps'] / 1.8829 if m['p0'] is not None else None
            print(f"  {clk(m['t'])} {m['dir']:9s} steps={m['steps']:5d} tab={m['tab']:4d} div={m['div']:10d} p0={m['p0']} (age {m['p0_age']*1000:.0f}ms) "
                  f"p0+steps/1.8829={pred:.0f} turn={m['turn']} err={(m['turn']-pred) if m['turn'] is not None else None:.0f}")
    json.dump({k: [{**m, 't': clk(m['t'])} for m in v] for k, v in out.items()}, open('moves.json', 'w'), indent=1)
