#!/usr/bin/env python3
"""Capture-012 helpers: bidirectional pass geometry, move formulas, timing, and the mid-job maintenance of job 3.

python3 -I bidi12.py            -> per-job summary (fire starts per direction, move-formula hits, timing)
python3 -I bidi12.py pause      -> the job-3 maintenance as an event list (X moves, tray moves, pump, head block)
"""
import sys, os, re, math, statistics as st
HERE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, HERE)
import cap012  # noqa: F401
import cap011 as c
import passtab11 as P
import sem

K = 1.8829
DIV = {'High': 16058228, 'Medium': 23738412, 'Low': 34123869}
F_HOME = {'High': 3550, 'Medium': 3539, 'Low': 3546}     # 0x4130 = X1 + F_HOME on a home-ward pass
P_SEEK = (400, 85667973); P_POSN = (1600, 38519772); P_PARK = (850, 28075867); P_SLOW = (50, 1817292157)
P_MPARK = (400, 45503527)                                 # the park before the mid-job maintenance
TRAY_UP, TRAY_DOWN = 0x3A, 0x38


def x1_of(arms, k):
    """X1 of home-ward pass k from an away pass with the same W (X1 = X0 + W - 563, X0 = fire - 2976), else None."""
    p = arms[k]
    x0 = [q['fire'] - 2976 for q in arms if q['dir'] == 'AWAY' and q['W'] == p['W']]
    return x0[0] + p['W'] - 563 if x0 else None


def formula_hits(i):
    """PASS_SPEC §4.1/4.2 on every X move of job i: print (bidirectional T), positioning, parks; signed step sum."""
    s, e = P.jobs()[i]; arms = P.passes(i)[0]; sp = c.SPEEDS[i]
    hit = {}; tot = {}; pos = []; pk = 0; ssum = 0; started = False; bad = []
    for t, x in sem.events(c.ops_sem(s - 0.2, e + 0.2)):
        m = re.match(r'R POS = (-?\d+)', x)
        if m: pos.append(int(m.group(1))); continue
        m = re.match(r'XMOVE (\S+) len=(\d+) tab=(\d+) div=(\d+)', x)
        if not m: continue
        d, L, tab, div = m.group(1), int(m.group(2)), int(m.group(3)), int(m.group(4)); ps = pos; pos = []
        if d == 'SEEK-HOME':           # a tray move (MAINT_SPEC §0): the X encoder does not move
            started = True; continue
        kind = None
        if (tab, div) == (1600, DIV[sp]):
            p = arms[pk]; nx = arms[pk + 1] if pk + 1 < len(arms) else None
            if p['dir'] == 'AWAY': T = max([p['fire'] + p['W'] + 850] + ([nx['fire'] + 850] if nx else []))
            else: T = min([p['fire'] - p['W'] - 850] + ([nx['fire'] - 850] if nx else []))
            kind = 'print'; pk += 1
        elif (tab, div) == P_POSN: T = arms[pk]['fire'] - 850; kind = 'positioning'
        elif (tab, div) in (P_PARK, P_MPARK): T = 142; kind = 'park'
        elif (tab, div) == P_SLOW: T = 0; kind = 'slow'
        if kind:
            tot[kind] = tot.get(kind, 0) + 1
            ok = any(math.floor(K * abs(T - q)) == L for q in ps)
            hit[kind] = hit.get(kind, 0) + ok
            if not ok: bad.append((c.clk(t), kind, L, T, ps[-3:]))
        if started: ssum += L if d == 'AWAY' else -L
    return hit, tot, ssum, bad


def tray_and_x(lo, hi):
    """[(t, kind, detail)] for every motor trigger in [lo, hi]: ('X', dir, len, tab, div) or ('TRAY', 'up'/'down', len),
    plus ('PUMP', seconds), ('MIC', seconds) (0x410B = DE block) and ('FEED', len)."""
    out = []; last40c0 = None; pon = None; de = None
    for t, x in sem.events(c.ops_sem(lo, hi)):
        if x.startswith('W 40c0='): last40c0 = int(x[7:], 16); continue
        m = re.match(r'XMOVE (\S+) len=(\d+) tab=(\d+) div=(\d+)', x)
        if m:
            if m.group(1) == 'SEEK-HOME':
                out.append((t, 'TRAY', 'up' if last40c0 == TRAY_UP else 'down', int(m.group(2))))
            else:
                out.append((t, 'X', m.group(1), int(m.group(2)), int(m.group(3)), int(m.group(4))))
            continue
        if x == 'W 401e=02': pon = t; continue
        if x == 'W 401e=00' and pon is not None: out.append((pon, 'PUMP', round(t - pon, 3))); pon = None; continue
        if x == 'W 410b=de': de = t; continue
        if de is not None and x.startswith('W 410b=5e'): out.append((de, 'MIC', round(t - de, 3))); de = None; continue
        m = re.match(r'YFEED len=(\d+)', x)
        if m: out.append((t, 'FEED', int(m.group(1))))
    # raw tray triggers c6/c3/c2 (leftover X direction bit 1) are not merged by sem: add them
    acc = []; L = None; d40 = None
    for t, k, a, v in c.window(lo, hi):
        if k == 'W' and a == 0x40c0: d40 = v
        if k == 'W' and 0x4054 <= a <= 0x4057:
            acc.append(v)
            if len(acc) == 4: L = sum(b << (8 * j) for j, b in enumerate(acc)); acc = []
        if k == 'W' and a == 0x400b and v == 0xc3:
            out.append((t, 'TRAY', 'up' if d40 == TRAY_UP else 'down', L))
    return sorted(out, key=lambda e: e[0])


def pause():
    """job 3: (t_feed35, t_arm36, events between them)."""
    arms = P.passes(2)[0]
    t0 = [f for f in P.passes(2)[2] if arms[35]['t'] < f[0] < arms[36]['t']][0][0]
    return t0, arms[36]['t'], tray_and_x(t0 + 0.001, arms[36]['t'] + 0.02)


def timing(i):
    s, e = P.jobs()[i]; arms = P.passes(i)[0]
    per = [arms[k + 1]['t'] - arms[k]['t'] for k in range(49)]
    mv = {d: [p['t_done'] - p['t_move'] for p in arms if p['dir'] == d] for d in ('AWAY', 'HOME')}
    return dict(job=e - s, first_arm=arms[0]['t'] - s, printing=arms[-1]['t_done'] - arms[0]['t'], per=per,
                mv={d: (min(v), max(v), st.mean(v)) for d, v in mv.items()})


if __name__ == '__main__':
    if sys.argv[1:] == ['pause']:
        t0, t1, ev = pause()
        print('feed of pass 35', c.clk(t0), 'arm of pass 36', c.clk(t1), '%.3f s' % (t1 - t0))
        for e in ev: print(c.clk(e[0]), *e[1:])
        sys.exit()
    for i in range(4):
        arms = P.passes(i)[0]; sp = c.SPEEDS[i]
        fh = sorted({p['fire'] - x1_of(arms, k) for k, p in enumerate(arms) if p['dir'] == 'HOME' and x1_of(arms, k) is not None})
        h, tt, ss, bad = formula_hits(i); tm = timing(i)
        print(f'job {i+1} {sp}: home fire - X1 = {fh}; move formula {h}/{tt} sum={ss} bad={bad}')
        print('   job %.3f first arm %.3f printing %.2f per-pass mean %.3f max %.3f; move AWAY %s HOME %s' % (
            tm['job'], tm['first_arm'], tm['printing'], st.mean(tm['per']), max(tm['per']),
            tuple(round(x, 3) for x in tm['mv']['AWAY']), tuple(round(x, 3) for x in tm['mv']['HOME'])))
