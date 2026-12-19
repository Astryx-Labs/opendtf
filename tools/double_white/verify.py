#!/usr/bin/env python3
"""Verify the normal/double weave model (DOUBLE_WHITE.md) against capture 008, jobs A (normal) and B (double).

python3 verify.py            (reads the pcaps on the NAS; parsed ops are cached, see cap008.py)

Checks, per job:
  geometry   every captured dot, placed with base(n) = Y0 - LEAD + STEP*n + D[n%8] (n = printed-pass index),
             lands on an inked layer-A pixel of the right plane; nozzle ranges colour 90..179 / white 0..89
  coverage   colour: every inked pixel printed exactly once (per head row, per plane)
             white:  A: exactly once by Wa and once by Wb;  B: 1..3 times by each of Wa, Wb, mean 2
  shares     fraction of a row's pixels printed by the covering nozzle q  ==  m*w(q)/(91-STEP)
             w(q) = min(q-89, STEP, 180-q) colour (m=1),  min(q+1, STEP, 90-q) white (m = 1 normal, 2 double)
  registers  direction (n even = AWAY), 0x4130/0x4134, R4138 = W-1, X0 = floor16(min x), constants,
             R4144 = cumulative sum W*360 (proves no pass is missing across the capture gap)
  feeds      FEED_k = 2*(floor(c*R_{k+1}/2) - floor(c*R_k/2)), R_k = base(n_k)-base(n_0); YTAB/YDIV; last = 0
  moves      print-move STEPS = floor(1.8829*|T - p|), T = max/min(far +- 850, next near +- 850), p = a POS latched after the arm
"""
import sys, os, math, collections
sys.path.insert(0, os.path.join(os.path.dirname(__file__), '..'))
import raster_model as rm
from cap008 import JOB, buffers
from passtab import passes
from decode import dots, window, place, VOFF
from geometry import GEOM, base, covering
import coverage, shares

CY = 286.65 * 25.4 / 1440
K = 1.8829
score = collections.Counter(); tot = collections.Counter()


def chk(job, name, ok):
    tot[(job, name)] += 1; score[(job, name)] += bool(ok)


def run(jn):
    mode = 'normal' if jn == 'A' else 'double'
    g = GEOM[mode]; step = g['step']
    job = rm.parse_job(open(JOB, 'rb').read()); Y0 = rm.first_row(job)
    ps, _, consts = passes(jn); bufs = buffers(jn)
    chk(jn, 'one buffer per arm, buffer = W*720 bytes', len(ps) == len(bufs) and all(len(b[2]) == p['W'] * 720 for p, b in zip(ps, bufs)))
    chk(jn, 'head constants 4120..27/4150..5B/4128/412C/4160 = PASS_SPEC values', consts == {
        'W 4150..415B = 87f923ff0052008100530080', 'W R4120 = 25140 (0x6234)', 'W R4124 = 36 (0x24)',
        'W R4126 = 36 (0x24)', 'W R4128 = 48828 (0xbebc)', 'W R412C = 8257486 (0x7dffce)', 'W R4160 = 65535 (0xffff)'})
    cum = 0; Es = collections.Counter()
    for k, (p, (_, _, buf)) in enumerate(zip(ps, bufs)):
        away = p['dir'] == 'AWAY'
        chk(jn, 'direction: n even <-> AWAY (0x410B bit 4 + move direction)', (k % 2 == 0) == away and p['move'][0] == ('AWAY' if away else 'HOME-WARD'))
        X0, X1 = window(p)
        xs = []
        ok = True
        for r, x, q, pl in place(dots(buf), away, X0, X1):
            y = base(mode, k, Y0) + 8 * q + VOFF[r]
            row = job['px'][rm.ROW_CH[r]][y] if 0 <= y < job['rows'] else None
            if q not in rm.qrange(r) or row is None or not 0 <= x < job['w'] or not (row[x] >> (1 - pl)) & 1:
                ok = False
            xs.append(x)
        chk(jn, 'geometry: every dot of the pass on an inked pixel/plane, q in range', ok)
        chk(jn, 'X0 = floor16(min x printed)', X0 == min(xs) // 16 * 16)
        Es[X1 - min(-(-(max(xs) + 1) // 16) * 16, job['w'])] += 1
        chk(jn, 'R4138 = W - 1', p['r4138'] == p['W'] - 1)
        cum += p['W'] * 360
        chk(jn, 'R4144 = cumulative sum of W*360 (no pass missing)', p['r4144'] == cum)
        # feed
        if k + 1 < len(ps):
            R = lambda j: base(mode, j) - base(mode, 0)
            pred = 2 * (math.floor(CY * R(k + 1) / 2) - math.floor(CY * R(k) / 2))
            chk(jn, 'feed formula with this mode\'s base(n)', p['feed'] == pred)
            ytab = min(p['feed'] // 2, 600)
            chk(jn, 'YTAB = min(FEED/2,600), YDIV = floor(1135807.6*sqrt(2*YTAB))', p['ytab'] == ytab and abs(p['ydiv'] - math.floor(1135807.6 * math.sqrt(2 * ytab))) <= 1)
        else:
            chk(jn, 'feed after last pass = 0', p['feed'] == 0)
        # print move
        far = p['fire'] + p['W'] if away else p['fire'] - p['W']
        T = far + 850 if away else far - 850
        if k + 1 < len(ps):
            nxt = ps[k + 1]['fire']
            T = max(T, nxt + 850) if away else min(T, nxt - 850)
        steps = p['move'][1]
        chk(jn, 'print-move STEPS = floor(1.8829*|T-p|) for a POS latched after the arm', any(steps == math.floor(K * abs(T - q)) for q in p['pos']))
    print(f'  {jn}: right-edge pad E = X1 - min(ceil16(max x+1), width): {dict(Es)}')
    # coverage
    res, cnt, who, job, Y0 = coverage.run(jn, verbose=False)
    chk(jn, 'no dot off ink (coverage pass)', res['off_ink'] == 0 and res['qbad'] == 0)
    for (r, pl), h in res['hist'].items():
        nm = 'K C M Wa Y Wb'.split()[r]
        if r in rm.COLOUR_ROWS:
            chk(jn, 'colour: every inked pixel printed exactly once', set(h) == {1})
        elif mode == 'normal':
            chk(jn, 'white (normal): every inked pixel printed exactly once by Wa and once by Wb', set(h) == {1})
        else:
            n = sum(h.values()); mean = sum(c * v for c, v in h.items()) / n
            chk(jn, 'white (double): every inked pixel printed 1..3 times by each of Wa, Wb; mean 2 +- 0.002', set(h) <= {1, 2, 3} and abs(mean - 2) < 0.002)
            print(f'  {jn} {nm} plane {pl}: {dict(sorted(h.items()))} mean {mean:.4f}')
    # shares
    _, _, _, c, ink = shares.collect(jn)
    wsum = 91 - step
    for r in range(6):
        num = collections.Counter(); den = collections.Counter(); colour = r in rm.COLOUR_ROWS
        mult = 1 if colour or mode == 'normal' else 2
        for y in range(Y0, job['rows']):
            if not ink[(r, y)]: continue
            for n, q in covering(mode, r, y - Y0):
                num[q] += c[(r, y, n)]; den[q] += ink[(r, y)]
        dev = 0.0
        for q in den:
            w = min(q - 89, step, 180 - q) if colour else min(q + 1, step, 90 - q)
            dev = max(dev, abs(num[q] / den[q] - mult * w / wsum))
        # weights of each row's covering nozzles sum to 91 - STEP
        okw = all(sum((min(q - 89, step, 180 - q) if colour else min(q + 1, step, 90 - q)) for _, q in covering(mode, r, y - Y0)) == wsum
                  for y in range(Y0, job['rows']))
        chk(jn, f'covering-nozzle weights sum to 91-STEP for every row', okw)
        chk(jn, f'share(q) = m*w(q)/(91-STEP) within 0.03 (all nozzles)', dev < 0.03)
        print(f'  {jn} head row {"K C M Wa Y Wb".split()[r]}: max |share - model| = {dev:.4f}')


if __name__ == '__main__':
    for jn in 'AB':
        print(f'== job {jn}')
        run(jn)
    print()
    for (jn, name) in tot:
        print(f'{jn} {score[(jn, name)]:4d}/{tot[(jn, name)]:4d}  {name}')
    bad = [k for k in tot if score[k] != tot[k]]
    print('ALL OK' if not bad else f'FAILURES: {bad}')
