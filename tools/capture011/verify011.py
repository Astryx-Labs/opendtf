#!/usr/bin/env python3
"""Re-checks every claim marked *proven* in CAPTURE011.md. Analysis only: reads the capture files, never USB.

  OPENDTF_CAPTURES=/path/to/captures PYTHONDONTWRITEBYTECODE=1 python3 -I verify011.py   -> ALL PASS
(the parsed op list is cached in $OPENDTF_CACHE or $TMPDIR; first run ~10 s more)
"""
import sys, os, re, math, datetime, collections, difflib, statistics as st
HERE = os.path.dirname(os.path.abspath(__file__))
for p in (HERE, os.path.join(HERE, '..', 'pass_analysis')):
    sys.path.insert(0, p)
import sem
import cap011 as c
import passtab11 as P
import raster11 as R

FAILS = []; N = [0]


def check(name, cond, detail=''):
    N[0] += 1
    print(('PASS ' if cond else 'FAIL ') + name + (('  [' + str(detail) + ']') if detail != '' else ''))
    if not cond: FAILS.append(name)


K = 1.8829
DIV = {'High': 16058228, 'Medium': 23738412, 'Low': 34123869}
ops = c.all_ops(); J = P.jobs(); SP = c.SPEEDS
PT = [P.passes(i) for i in range(4)]
ARMS = [p[0] for p in PT]; MOVES = [p[1] for p in PT]

# ---- 0. Identity ---------------------------------------------------------------------------------------
V = [(a, v) for t, k, a, v in ops if k == 'V']
check('0.1 USB device 20 answers GET_DESCRIPTOR(device) with VID 04b4 / PID 00f1 (34 replies)',
      len(V) == 34 and set(V) == {(0x04B4, 0x00F1)}, len(V))
check('0.2 four jobs (4008=51 pair ... 4008=51): 11:37:41.395-11:38:28.995, 11:39:19.820-11:40:13.948, '
      '11:40:41.832-11:41:46.364, 11:42:16.367-11:43:02.630',
      [(c.clk(s), c.clk(e)) for s, e in J] == [('11:37:41.395', '11:38:28.995'), ('11:39:19.820', '11:40:13.948'),
                                              ('11:40:41.832', '11:41:46.364'), ('11:42:16.367', '11:43:02.630')])
jb = [open(f, 'rb').read() for f in c.JOBS]
check('0.3 the four 9100 jobs are byte-identical (2 736 048 B each)', all(len(b) == 2736048 and b == jb[0] for b in jb))
j009 = os.path.join(c.CAPS, '009', 'tap-9100', 'conn-1.c2s.bin')
check('0.4 ... and identical to capture 009\'s job (feather 70, normal white)',
      os.path.exists(j009) and open(j009, 'rb').read() == jb[0])
t9100 = []
for i in range(1, 5):
    lg = [f for f in os.listdir(os.path.join(c.CAP, 'tap-9100')) if f.startswith(f'conn-{i}-') and f.endswith('.log')][0]
    for ln in open(os.path.join(c.CAP, 'tap-9100', lg), encoding='utf-8', errors='replace'):
        if ' OPEN ' in ln:
            t9100.append(datetime.datetime.fromisoformat(ln.split()[0]).timestamp()); break
check('0.5 9100 job k opens 0.29-0.94 s before USB job k starts (each job is a fresh RIP connection)',
      all(0.25 < s - t < 0.95 for t, (s, e) in zip(t9100, J)), [round(s - t, 3) for t, (s, e) in zip(t9100, J)])

# ---- 1. Where the setting travels -----------------------------------------------------------------------
TP = c.tap(); C2S = [(t, b) for t, d, b in TP if d == 'C2S']
raw = open(os.path.join(c.CAP, 'tap-21005', 'conn-1.c2s.bin'), 'rb').read()
check('1.1 21005 conn-1 C2S: 464 frames x 309 B = conn-1.c2s.bin (143 376 B), same bytes',
      len(C2S) == 464 and all(len(b) == 309 for t, b in C2S) and b''.join(b for t, b in C2S) == raw)
ops2 = collections.Counter(b[:2].hex() for t, b in C2S)
check('1.2 C2S opcodes are only 08 00 (poll), 0D 00, 2C 00, 36 01, 36 02, and bytes 2..308 are zero in every C2S frame',
      set(ops2) == {'0800', '0d00', '2c00', '3601', '3602'} and all(not any(b[2:]) for t, b in C2S), dict(ops2))
gaps = [(J[k][1], J[k + 1][0]) for k in range(3)]
gk = [collections.Counter(b[:2].hex() for t, b in C2S if lo < t < hi) for lo, hi in gaps]
check('1.3 between jobs (where the speed was changed) Colorbox sent only 08 00, 2C 00 and 36 02 frames, all zero after byte 1',
      all(set(g) <= {'0800', '2c00', '3602'} for g in gk), [dict(g) for g in gk])
r2c = [(t, b[5:9].hex()) for t, d, b in TP if d == 'S2C' and b[:2] == b'\x2c\x00']
v_before = [[v for t, v in r2c if t < s][-1] for s, e in J]
check('1.4 the only C2S query with a changing reply (2C 00, f32 at bytes 5..8) gives the same value before job 3 (Low) and job 4 (High): not the speed',
      v_before == ['000080bf', '94ef7f47', '84ef7f47', '84ef7f47'], v_before)
bw = [collections.Counter((a, v) for t, k, a, v in ops if k == 'W' and e + 6 < t < s2) for (s, e), (s2, e2) in zip(J, J[1:])]
check('1.5 USB between jobs: only the idle writes 4008=11 and 4108=00/08 (nothing is sent when the speed changes)',
      all(set(w) == {(0x4008, 0x11), (0x4108, 0), (0x4108, 8)} for w in bw))

# ---- 2. Direction: all four jobs are unidirectional ------------------------------------------------------
check('2.1 every job: 50 armed passes, all armed 410B=0x11 (away), every print move AWAY',
      all(len(a) == 50 and all(p['dir'] == 'AWAY' and p['move'][0] == 'AWAY' for p in a) for a in ARMS))
rets = [[m for m in mv if m[1] == 'HOME-WARD' and m[3] == 1600] for mv in MOVES]
check('2.2 every job: 49 HOME-WARD return moves, table 1600, divider 13 649 366 (CAPTURE009 §2.2 Unidirection)',
      all(len(r) == 49 and all(m[4] == 13649366 for m in r) for r in rets))

# ---- 3. Register differences ----------------------------------------------------------------------------
pdiv = [sorted(set(p['move'][3] for p in a)) for a in ARMS]; ptab = [set(p['move'][2] for p in a) for a in ARMS]
check('3.1 print-move divider (0x405C..5F): High 16 058 228, Medium 23 738 412, Low 34 123 869, High 16 058 228 (50/50 passes each)',
      pdiv == [[DIV[s]] for s in SP], pdiv)
check('3.2 print-move ramp table (0x4050) 1600 in all 200 passes', all(t == {1600} for t in ptab))


def seq(i):
    s, e = J[i]; out = []
    for t, x in sem.events(c.ops_sem(s - 0.01, e + 0.002)):
        if x.startswith('XMOVE'):
            m = re.match(r'XMOVE (\S+) len=\d+ tab=(\d+) div=(\d+)', x)
            d = int(m.group(3)); out.append(f'XMOVE {m.group(1)} tab={m.group(2)} div=' + ('PRINT' if d == DIV[SP[i]] else str(d)))
        elif x.startswith('W 40d'): continue          # flash bookkeeping, timing varies
        elif x.startswith('W ') or x.startswith('YFEED'): out.append(x)
    return out


S0 = seq(0); ok = True; det = []
for i in (1, 2, 3):
    d = [l for l in difflib.unified_diff(S0, seq(i), lineterm='', n=0) if l[:1] in '+-' and l[:3] not in ('---', '+++')]
    det.append(d); ok &= sorted(d) == ['+W 410b=10', '+W 410b=10', '-W 410b=1e', '-W 410b=1e']
rb = [[v for t, k, a, v in ops if k == 'R' and a == 0x410B and s <= t <= s + 2][0] for s, e in J]
check('3.3 apart from the print divider and the move lengths, every register write, feed and move (order, profile) is the same in all '
      'four jobs; the only other difference is the job-start 410B write-back of the value read (1E after start-up, 10 after a uni job)',
      ok and rb == [0x1E, 0x10, 0x10, 0x10], det[0])
key = lambda p: (p['fire'], p['W'], p['r4138'], p['r4144'], p['feed'], p.get('ytab'), p.get('ydiv'))
check('3.4 per pass 0x4130, 0x4134, R 0x4138 (= W-1), R 0x4144, feed, YTAB, YDIV identical in all four jobs (200 passes)',
      all([key(p) for p in a] == [key(p) for p in ARMS[0]] for a in ARMS) and all(p['r4138'] == p['W'] - 1 for p in ARMS[0]))
check('3.5 0x4130 = X0 + 2976 layout: away passes, fire start 3040..3408, W 2642..3010',
      min(p['fire'] for p in ARMS[0]) == 3040 and max(p['fire'] for p in ARMS[0]) == 3408
      and {p['W'] for p in ARMS[0]} == {2642, 2658, 2994, 3010})
other = [sorted(set((m[1], m[3], m[4]) for m in mv if not (m[3] == 1600 and m[4] in (DIV[SP[i]], 13649366)))) for i, mv in enumerate(MOVES)]
check('3.6 the other X profiles do not change with speed: seek 400/85 667 973, positioning 1600/38 519 772, '
      'park 850/28 075 867 then 50/1 817 292 157',
      all(o == [('AWAY', 1600, 38519772), ('HOME-WARD', 50, 1817292157), ('HOME-WARD', 850, 28075867), ('SEEK-HOME', 400, 85667973)] for o in other), other[0])


def formula_hits(i):
    s, e = J[i]; fires = [p['fire'] for p in ARMS[i]]; Ws = [p['W'] for p in ARMS[i]]
    pos = []; Sc = None; hit = collections.Counter(); tot = collections.Counter(); pk = 0; sums = 0
    for t, x in sem.events(c.ops_sem(s - 0.2, e + 0.2)):
        m = re.match(r'R POS = (-?\d+)', x)
        if m: pos.append(int(m.group(1))); continue
        m = re.match(r'XMOVE (\S+) len=(\d+) tab=(\d+) div=(\d+)', x)
        if not m: continue
        d, L, tab, div = m.group(1), int(m.group(2)), int(m.group(3)), int(m.group(4)); ps = pos; pos = []
        if d == 'SEEK-HOME': Sc = 0; continue
        if div == 38519772: T, kind = fires[0] - 850, 'positioning'
        elif tab == 1600 and div == DIV[SP[i]]: T, kind = fires[pk] + Ws[pk] + 850, 'print'; pk += 1
        elif div == 13649366: T, kind = fires[pk] - 850, 'return'
        else: T, kind = None, None
        if kind:
            tot[kind] += 1; hit[kind] += any(math.floor(K * abs(T - p)) == L for p in ps)
        sums += L if d == 'AWAY' else -L
    return hit, tot, sums


fh = [formula_hits(i) for i in range(4)]
check('3.7 move lengths follow PASS_SPEC §4 / CAPTURE009 §2.2 at every speed: print T = far+850 (50/50), return T = next 0x4130-850 (49/49), '
      'positioning (1/1), floor(K x |T - p|) with p an in-flight POS read; signed sum of all X steps from the seek to the park = 0..7',
      all(h == t and t == {'print': 50, 'return': 49, 'positioning': 1} and 0 <= sm <= 7 for h, t, sm in fh),
      [(dict(h), sm) for h, t, sm in fh])
up = []
for i, (s, e) in enumerate(J):
    D_ = [t for t, k, a, v in ops if k == 'D' and s <= t <= e and a != 2097152]
    up.append([sum(1 for t in D_ if t < p['t']) for p in ARMS[i]])
check('3.8 upload schedule unchanged: 4 buffers before the first arm, then one more per pass (4-ahead), in all four jobs',
      all(u == [min(k + 4, 50) for k in range(50)] for u in up))

# ---- 4. Raster ------------------------------------------------------------------------------------------
st_ = [R.stream(i) for i in range(4)]
check('4.1 EP 0x01 data: 103 775 040 B per job; job 1 == job 4 (High) and job 2 == job 3 (Medium, Low) byte for byte; High != Medium',
      all(len(x) == 103775040 for x in st_) and st_[0] == st_[3] and st_[1] == st_[2] and st_[0] != st_[1])
del st_
A = R.dotsets(0); B = R.dotsets(1)
check('4.2 same number of dots: 5 307 054 in every job', sum(map(len, A)) == sum(map(len, B)) == 5307054)
check('4.3 Medium/Low buffers = High buffers with head rows shifted by K 0, C +1, M 0, Wa +1, Y +2, Wb +2 columns (every dot, 50/50 passes)',
      R.shift_ok(A, B, [0, 1, 0, 1, 2, 2]))
check('4.4 row offsets K C M Wa Y Wb: High [0, 64, 249, 498, 313, 562] puts all of job 1 on ink; Medium/Low [0, 65, 249, 499, 315, 564] '
      'puts all of job 2 on ink; the High table on job 2 misses 298 299 dots',
      (R.on_ink(0, R.HIGH_OFF, A), R.on_ink(1, R.SLOW_OFF, B), R.on_ink(1, R.HIGH_OFF, B)) == (0, 0, 298299))
del A, B

# ---- 5. Timing ------------------------------------------------------------------------------------------
dur = [round(e - s, 3) for s, e in J]
check('5.1 job (4008=51 .. 4008=51) 47.600 / 54.128 / 64.532 / 46.263 s', dur == [47.6, 54.128, 64.532, 46.263], dur)
a0 = [round(ARMS[i][0]['t'] - J[i][0], 3) for i in range(4)]
check('5.2 job start -> first arm 8.00-8.18 s at every speed (start sequence and 5 s pause unchanged)', all(8.0 <= x <= 8.18 for x in a0), a0)
mv = [[p['t_done'] - p['t_move'] for p in a] for a in ARMS]
rng = [(round(min(x), 3), round(max(x), 3), round(st.mean(x), 3)) for x in mv]
check('5.3 print move (trigger -> 410E=05): High 0.297-0.339 s, Medium 0.419-0.468, Low 0.581-0.645 (ranges disjoint)',
      rng[0][1] < rng[1][0] and rng[1][1] < rng[2][0] and rng[3][1] < rng[1][0]
      and rng[0][:2] == (0.300, 0.338) and rng[1][:2] == (0.419, 0.468) and rng[2][:2] == (0.581, 0.645) and rng[3][:2] == (0.297, 0.339), rng)
prt = [round(a[-1]['t_done'] - a[0]['t'], 2) for a in ARMS]
check('5.4 printing (first arm -> last pass done): 37.03 / 43.26 / 53.83 / 35.51 s', prt == [37.03, 43.26, 53.83, 35.51], prt)
per = [[a[k + 1]['t'] - a[k]['t'] for k in range(49)] for a in ARMS]
pm = [(round(st.mean(x), 3), round(max(x), 3)) for x in per]
check('5.5 arm-to-arm period mean High 0.748/0.718, Medium 0.873, Low 1.085 s; max 0.806/0.793, 0.935, 1.151 (no extra waits)',
      pm == [(0.748, 0.806), (0.873, 0.935), (1.085, 1.151), (0.718, 0.793)], pm)
rt = []
for i in range(4):
    ts = [m[0] for m in rets[i]]
    rt.append(round(st.mean(min(p['t'] for p in ARMS[i] if p['t'] > t) - t for t in ts), 3))
check('5.6 return move start -> next arm: 0.306-0.310 s at every speed (same return profile)', all(0.30 <= x <= 0.311 for x in rt), rt)


def fire_rate(i):
    """columns/s while firing: W / time between the last 410E=04 / first 00 poll and the 05 poll (two brackets)."""
    out = []
    r410e = [(t, v) for t, k, a, v in ops if k == 'R' and a == 0x410E and J[i][0] <= t <= J[i][1]]
    for p in ARMS[i]:
        r = [(t, v) for t, v in r410e if p['t_move'] <= t <= p['t_done'] + 1e-4]
        f0 = next((t for t, v in r if v & 7 == 0), None)
        l4 = max((t for t, v in r if v & 7 == 4 and f0 is not None and t < f0), default=None)
        if f0 is None or l4 is None: continue
        out.append(p['W'] / ((p['t_done'] - f0 + p['t_done'] - l4) / 2))
    assert len(out) >= 45, len(out)
    return st.mean(out)


fr = [round(fire_rate(i)) for i in range(4)]
check('5.7 firing rate (columns = encoder counts per s, from 410E polls): High ~17.6-17.9 k, Medium ~12.7 k, Low ~9.1 k',
      17000 < fr[0] < 18500 and 17000 < fr[3] < 18500 and 12300 < fr[1] < 13100 and 8800 < fr[2] < 9500, fr)

# ---- 6. Driver status on 21005 --------------------------------------------------------------------------
done = [t for t, d, b in TP if d == 'S2C' and b[:2] == b'\x14\x04']
check('6.1 S2C 14 04 (job done) once per job, 0.2-0.5 s before the job-end 4008=51',
      len(done) == 4 and all(0.15 < e - t < 0.5 for t, (s, e) in zip(done, J)), [round(e - t, 3) for t, (s, e) in zip(done, J)])

print('\n%d checks, %d failed' % (N[0], len(FAILS)))
print('ALL PASS' if not FAILS else 'FAILED: ' + ', '.join(FAILS))
sys.exit(1 if FAILS else 0)
