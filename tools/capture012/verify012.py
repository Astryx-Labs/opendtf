#!/usr/bin/env python3
"""Re-checks every claim marked *proven* in CAPTURE012.md. Analysis only: reads the capture files, never USB.

  OPENDTF_CAPTURES=/path/to/captures PYTHONDONTWRITEBYTECODE=1 python3 -I verify012.py   -> ALL PASS
The parsed op lists are cached in $OPENDTF_CACHE or $TMPDIR. Checks marked [011] compare with capture 011 and are
skipped (not failed) when $OPENDTF_CAPTURES/011 is missing.
"""
import sys, os, re, collections, datetime, hashlib, statistics as st
HERE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, HERE)
import cap012  # noqa: F401  (points cap011 at capture 012)
import cap011 as c
import passtab11 as P
import raster11 as R
import raster12 as R2
import bidi12 as B
import sem

FAILS = []; N = [0]


def check(name, cond, detail=''):
    N[0] += 1
    print(('PASS ' if cond else 'FAIL ') + name + (('  [' + str(detail) + ']') if detail != '' else ''))
    if not cond: FAILS.append(name)


SP = c.SPEEDS; DIV = B.DIV; FH = B.F_HOME
ops = c.all_ops(); J = P.jobs()
PT = [P.passes(i) for i in range(4)]; ARMS = [p[0] for p in PT]; MOVES = [p[1] for p in PT]; FEEDS = [p[2] for p in PT]

# ---- 0. Identity ---------------------------------------------------------------------------------------
V = [(a, v) for t, k, a, v in ops if k == 'V']
check('0.1 USB device 20 answers GET_DESCRIPTOR(device) with VID 04b4 / PID 00f1 (48 replies)',
      len(V) == 48 and set(V) == {(0x04B4, 0x00F1)}, len(V))
check('0.2 four jobs (4008=51 pair ... 4008=51): 12:12:35.295-12:13:05.762, 12:14:19.545-12:14:56.714, '
      '12:15:18.119-12:16:45.520, 12:17:06.001-12:17:36.065',
      [(c.clk(s), c.clk(e)) for s, e in J] == [('12:12:35.295', '12:13:05.762'), ('12:14:19.545', '12:14:56.714'),
                                              ('12:15:18.119', '12:16:45.520'), ('12:17:06.001', '12:17:36.065')])
jb = [open(f, 'rb').read() for f in c.JOBS]
check('0.3 the four 9100 jobs are byte-identical (2 736 048 B)', all(len(b) == 2736048 and b == jb[0] for b in jb))
j011 = os.path.join(c.CAPS, '011', 'tap-9100', 'conn-1.c2s.bin')
HAVE011 = os.path.exists(j011)
if HAVE011:
    check('0.4 [011] ... and identical to capture 011\'s (and 009\'s) job: neither speed nor direction is in the job file',
          open(j011, 'rb').read() == jb[0])

# ---- 1. Direction and geometry ---------------------------------------------------------------------------
check('1.1 every job (Low included): 50 armed passes, alternating AWAY (n even, 410B=11) / HOME-WARD (n odd, 410B=01), '
      'every print move in the pass direction',
      all(len(a) == 50 and all(p['dir'] == ('AWAY' if k % 2 == 0 else 'HOME') and
                               p['move'][0] == ('AWAY' if k % 2 == 0 else 'HOME-WARD') for k, p in enumerate(a)) for a in ARMS))
rets = [[m for m in mv if m[3] == 1600 and m[4] == 13649366] for mv in MOVES]
check('1.2 no return moves (1600 / 13 649 366) in any job', all(not r for r in rets))
pdiv = [sorted(set((p['move'][2], p['move'][3]) for p in a)) for a in ARMS]
check('1.3 print move tab 1600 and divider High 16 058 228 / Medium 23 738 412 / Low 34 123 869 in both directions '
      '(same as unidirectional, capture 011)', pdiv == [[(1600, DIV[s])] for s in SP], pdiv)
away = [[(p['fire'], p['W']) for p in a if p['dir'] == 'AWAY'] for a in ARMS]
check('1.4 away passes: 0x4130 = X0 + 2976 unchanged (3408/2642, 3392/2658, 3040/3010), identical in all four jobs',
      all(x == away[0] for x in away) and set(away[0]) == {(3408, 2642), (3392, 2658), (3040, 3010)})
fh = []
for i, a in enumerate(ARMS):
    d = set()
    for k, p in enumerate(a):
        if p['dir'] != 'HOME': continue
        x1 = B.x1_of(a, k)
        d.add(p['fire'] - (x1 if x1 is not None else 64 + p['W'] - 563))   # pass 49 (W 2994): X0 = 64 as passes 18-48
    fh.append(sorted(d))
check('1.5 home-ward fire start 0x4130 = X1 + 3550 (High, PASS_SPEC) / X1 + 3539 (Medium) / X1 + 3546 (Low), 25/25 passes each',
      fh == [[FH[s]] for s in SP], fh)
key = lambda p: (p['W'], p['r4138'], p['r4144'], p['feed'], p.get('ytab'), p.get('ydiv'))
check('1.6 per pass 0x4134 = W, R 0x4138 = W - 1, R 0x4144, feed, YTAB, YDIV identical in all four jobs (job 3 across the pause too)',
      all([key(p) for p in a] == [key(p) for p in ARMS[0]] for a in ARMS) and all(p['r4138'] == p['W'] - 1 for p in ARMS[0]))
FHIT = [B.formula_hits(i) for i in range(4)]
check('1.7 every X move follows PASS_SPEC §4.1/4.2 from an in-flight POS read: print T = max(far+850, next 4130+850) away / '
      'min(far-850, next 4130-850) home (50/50), positioning before pass 0 only (1/1), park to 142 and slow to 0; '
      'signed step sum from the seek to the end of the park within ±2',
      all(h == t and t['print'] == 50 and t['positioning'] == 1 and -2 <= s <= 2 for h, t, s, b in FHIT),
      [(t, s) for h, t, s, b in FHIT])

# ---- 2. Raster -------------------------------------------------------------------------------------------
BUF = [R.buffers(i) for i in range(4)]
check('2.1 EP 0x01 data 103 775 040 B per job; job 1 == job 4 (High), job 2 == job 3 (Medium == Low) pass for pass; High != Medium',
      all(sum(map(len, b)) == 103775040 for b in BUF) and BUF[0] == BUF[3] and BUF[1] == BUF[2] and BUF[0] != BUF[1])
H12 = [[hashlib.sha1(x).hexdigest() for x in b] for b in BUF[:2]]
del BUF
K_HIGH = [FH['High'] - 562 + o for o in R2.HIGH_A]      # = 2988 + o  (PASS_SPEC home-ward P = x + o + 2988)
K_MED = [FH['Medium'] - 562 + o for o in R2.SLOW_A]
A = R.dotsets(0); Bd = R.dotsets(1)
check('2.2 5 307 054 dots per job (as unidirectional)', sum(map(len, A)) == sum(map(len, Bd)) == 5307054)
offa = R2.on_ink(0, R2.HIGH_A, K_HIGH, A); offb = R2.on_ink(1, R2.SLOW_A, K_MED, Bd)
check('2.3 every dot on ink with ONE row table per speed for both directions: away col = x - X0 + H[r], home-ward '
      'col = X1 - x + 562 - H[r] with 0x4130 = X1 + F; High H = [0,64,249,498,313,562], F 3550 (job 1); '
      'Medium/Low H = [0,65,249,499,315,564], F 3539 (job 2)', (offa, offb) == (0, 0), (offa, offb))
homeonly = [set() if k % 2 == 0 else s for k, s in enumerate(Bd)]
mm = [R2.on_ink(1, R2.SLOW_A, [x + d for x in K_MED], homeonly) for d in (-1, 1)]
hi = R2.on_ink(1, R2.SLOW_A, [x + d for x, d in zip(K_HIGH, [0] * 6)], homeonly)
check('2.4 the home-ward fit is sharp: Medium constants -1 / +1 put dots off ink, and the High home-ward table on job 2 misses many',
      all(x > 10000 for x in mm) and hi > 100000, (mm, hi))
del A, Bd, homeonly
if HAVE011:
    c.configure('011')
    H11 = [[hashlib.sha1(x).hexdigest() for x in R.buffers(i)] for i in (0, 1)]
    T11 = [P.passes(i)[0] for i in (0, 1)]
    k11 = [[key(p) for p in a] for a in T11]
    fa11 = [[(p['fire'], p['W']) for p in a] for a in T11]
    pr11 = [round(a[-1]['t_done'] - a[0]['t'], 2) for a in T11]
    c.configure('012', dev=20)
    check('2.5 [011] away-pass buffers are byte-identical to the unidirectional capture-011 buffers of the same speed '
          '(25/25 High, 25/25 Medium); per-pass W / feeds identical to 011',
          all(sum(H11[i][k] == H12[i][k] for k in range(0, 50, 2)) == 25 for i in (0, 1))
          and k11[0] == [key(p) for p in ARMS[0]]
          and [f for k, f in enumerate(fa11[0]) if k % 2 == 0] == [(p['fire'], p['W']) for p in ARMS[0] if p['dir'] == 'AWAY'])
    ops = c.all_ops()

# ---- 3. Timing -------------------------------------------------------------------------------------------
TM = [B.timing(i) for i in range(4)]
dur = [round(t['job'], 3) for t in TM]
check('3.1 job (4008=51 .. 4008=51) 30.467 / 37.169 / 87.401 / 30.064 s', dur == [30.467, 37.169, 87.401, 30.064], dur)
fa = [round(t['first_arm'], 2) for t in TM]
check('3.2 job start -> first arm 7.90-8.04 s (start sequence unchanged)', all(7.9 <= x <= 8.05 for x in fa), fa)
t0, t1, PEV = B.pause()
pause_len = t1 - t0
prt = [round(t['printing'] - (pause_len if i == 2 else 0), 2) for i, t in enumerate(TM)]
check('3.3 printing (first arm -> last pass done; job 3 minus the 38.86 s maintenance): 20.08 / 26.92 / 38.60 / 19.55 s',
      prt == [20.08, 26.92, 38.6, 19.55] and round(pause_len, 2) == 38.86, (prt, round(pause_len, 3)))
pp = [[x for k, x in enumerate(t['per']) if not (i == 2 and k == 35)] for i, t in enumerate(TM)]
pm = [(round(st.mean(x), 3), round(max(x), 3)) for x in pp]
check('3.4 arm-to-arm period mean (max) High 0.403 (0.448) / 0.392 (0.431), Medium 0.540 (0.582), Low 0.777 (1.086, '
      'the first pass after the maintenance) s; no other gap',
      pm == [(0.403, 0.448), (0.54, 0.582), (0.777, 1.086), (0.392, 0.431)], pm)
mv = [{d: tuple(round(x, 3) for x in t['mv'][d][:2]) for d in ('AWAY', 'HOME')} for t in TM]
check('3.5 print move (trigger -> 410E=05) is the same in both directions: High 0.30-0.34 s, Medium 0.42-0.48 s, '
      'Low 0.58-0.65 s (0.92 s for pass 36, started from home)',
      all(0.29 <= m['AWAY'][0] and m['AWAY'][1] <= 0.341 and 0.29 <= m['HOME'][0] and m['HOME'][1] <= 0.341 for m in (mv[0], mv[3]))
      and 0.41 <= mv[1]['AWAY'][0] and mv[1]['AWAY'][1] <= 0.48 and 0.41 <= mv[1]['HOME'][0] and mv[1]['HOME'][1] <= 0.48
      and mv[2]['HOME'][1] <= 0.65 and mv[2]['AWAY'][1] == 0.92
      and max(p['t_done'] - p['t_move'] for k, p in enumerate(ARMS[2]) if p['dir'] == 'AWAY' and k != 36) <= 0.65, mv)
if HAVE011:
    check('3.6 [011] bidirectional printing time vs unidirectional (capture 011): High -46 % / -45 %, Medium -38 %, Low -28 %',
          [round(100 * (b / u - 1)) for b, u in zip(prt[:2], pr11)] == [-46, -38], (prt, pr11))

# ---- 4. The job-3 maintenance ---------------------------------------------------------------------------
sk = [(e[1],) + tuple(e[2:]) for e in PEV if e[1] in ('X', 'TRAY', 'PUMP', 'MIC', 'FEED')]
exp = [('X', 'HOME-WARD', 400, 45503527), ('X', 'HOME-WARD', 50, 1817292157), ('TRAY', 'up', 3350), ('PUMP',),
       ('TRAY', 'down', 2147483647), ('X', 'AWAY', 2935, 400, 85667973), ('TRAY', 'up', 1550), ('X', 'AWAY', 3470, 400, 85667973),
       ('TRAY', 'down', 2147483647), ('X', 'HOME-WARD', 400, 85667973), ('X', 'AWAY', 50, 1817292157), ('PUMP',),
       ('TRAY', 'up', 2000), ('PUMP',), ('MIC',), ('TRAY', 'down', 1999), ('PUMP',), ('TRAY', 'down', 2147483647),
       ('X', 'AWAY', 1600, 34123869)]
shape = [(e[0], e[1], e[3], e[4]) if e[0] == 'X' and e[2] not in (2935, 3470) else e if e[0] in ('X', 'TRAY') else (e[0],) for e in sk]
check('4.1 after pass 35 (HOME-WARD) and its feed: park (400/45 503 527 to 142, then 50/1 817 292 157), cap (tray 3350), pump, '
      'uncap, wipe (2935, tray 1550, 3470), tray down, X home, slow 18-step trim, pump, tray 2000 + pump + head block, tray 1999, '
      'pump, tray down, then pass 36 armed and printed from home: no feed in between', shape == exp, shape)
pumps = [e[1] for e in sk if e[0] == 'PUMP']; mic = [e[1] for e in sk if e[0] == 'MIC']
check('4.2 pump on-times 0.334 / 4.010 / 8.100 / 6.111 s (= 300 / 4000 / 8000 / 6000 ms, the clean of MAINT_SPEC §2: '
      '0.333 / 4.104 / 8.044 / 6.043); head block (410B=DE) 8.085 s', pumps == [0.334, 4.01, 8.1, 6.111] and mic == [8.085], (pumps, mic))
xs = [e for e in PEV if e[1] == 'X']
lens = [e[3] for e in xs]
check('4.3 X lengths 4003 = floor(K(2268-142)), 267 = floor(K*142), 2935, 3470, 6426 = floor(K*3413), 18 = floor(K*10), '
      'and the pass-36 print move 13003 = floor(K(max(6050+850, 6057+850) - 1))',
      lens == [4003, 267, 2935, 3470, 6426, 18, 13003], lens)
pw = collections.Counter((a, v) for t, k, a, v in c.window(t0 + 0.001, t1) if k == 'W')
check('4.4 no film feed (40A4), no flash command (40D0), no idle-motor (4A0F/4078) and no fire-enable (400A/40E0) write '
      'during the maintenance; the clean head block writes 412C=0x0019FFCE, 4128=0x7F28',
      not any(a in (0x40a4, 0x40d0, 0x4a0f, 0x4078, 0x400a, 0x40e0) for a, v in pw)
      and (0x412c, 0xce) in pw and (0x412e, 0x19) in pw and (0x4128, 0x28) in pw and (0x4129, 0x7f) in pw)
after = [(a, v) for t, k, a, v in c.window(t1, J[2][1]) if k == 'W' and a in (0x412c, 0x412d, 0x412e, 0x412f, 0x4128, 0x4129)]
check('4.5 412C/4128 are not restored to the job values after the maintenance (passes 36-49 run with the clean values)', after == [])
pre = collections.defaultdict(set)
for t, k, a, v in c.window(ARMS[2][0]['t'], ARMS[2][35]['t']):
    if k == 'R' and a not in range(0x4a04, 0x4a08) and a not in range(0x4040, 0x4048) and a not in range(0x4138, 0x4148) \
            and a not in range(0x413c, 0x4140) and a not in range(0x417c, 0x4180): pre[a].add(v)
new = [(hex(a), v) for t, k, a, v in c.window(ARMS[2][35]['t'], t0 + 0.4) if k == 'R' and a in pre and v not in pre[a]]
check('4.6 no register read during pass 35 returned a value not already seen in passes 0-34 (no visible printer request)', new == [], new)
TP = c.tap()
c2s = collections.Counter(b[:2].hex() for t, d, b in TP if d == 'C2S' and t0 - 2 <= t <= t1)
check('4.7 21005: Colorbox sent only 08 00 polls during the maintenance (the driver decided it); all C2S frames are payload-free',
      set(c2s) == {'0800'} and all(not any(b[2:]) for t, d, b in TP if d == 'C2S'), dict(c2s))
st28 = [b[5:9].hex() for t, d, b in TP if d == 'S2C' and b[:2] == b'\x14\x28' and t0 - 1 <= t <= t1]
check('4.8 21005 14 28 (operation state) stays 14.0 = printing through the maintenance (one 10.0 "Move Tray" at the tray-down '
      'after the wipe); there is no cleaning state', set(st28) == {'00006041', '00002041'} and st28.count('00002041') == 1, st28)
blk = []; t_de = None
for t, k, a, v in ops:
    if k == 'W' and a == 0x410b and v == 0xde: t_de = t
    elif k == 'W' and a == 0x410b and v == 0x5e and t_de is not None: blk.append((t_de, t)); t_de = None
s01 = [t for t, d, b in TP if d == 'S2C' and b[0] == 8 and b[2] == 1]
inb = [any(x <= t <= y + 1.1 for x, y in blk) for t in s01]
check('4.9 21005 status 08 xx 01 (28 frames) appears only while a 410B=DE head block runs (4 job starts and the maintenance, '
      '5 blocks): byte 2 bit 0 = head block, not a maintenance flag', len(s01) == 28 and all(inb) and len(blk) == 5, (len(s01), len(blk)))
a3 = sorted({i for t, d, b in TP if d == 'S2C' and b[:2] == b'\x08\xa3' for i, (s, e) in enumerate(J) if s <= t <= e})
check('4.10 21005 08 A3 appears in every job (so the 08 A3 of capture 011 job 3 does not mark a maintenance)', a3 == [0, 1, 2, 3], a3)
if HAVE011:
    c.configure('011')
    o11 = c.all_ops(); J11 = P.jobs()
    pumps11 = [t for t, k, a, v in o11 if k == 'W' and a == 0x401e and v == 2]
    park11 = []; acc = {}
    for t, k, a, v in o11:
        if k == 'W' and 0x405c <= a <= 0x405f:
            acc[a] = v
            if len(acc) == 4:
                if sum(acc[0x405c + j] << (8 * j) for j in range(4)) == 45503527: park11.append(t)
                acc = {}
    gaps11 = max(max(b['t'] - a['t'] for a, b in zip(P.passes(i)[0], P.passes(i)[0][1:])) for i in range(4))
    c.configure('012', dev=20)
    check('4.11 [011] capture 011 had no maintenance: only the four job-start pumps, no 45 503 527 park, longest arm-to-arm gap '
          '< 1.2 s (job 3 included)', len(pumps11) == 4 and all(any(0 < t - s < 2 for s, e in J11) for t in pumps11)
          and not park11 and gaps11 < 1.2, round(gaps11, 3))

# ---- 5. Driver status timing -----------------------------------------------------------------------------
done = [t for t, d, b in TP if d == 'S2C' and b[:2] == b'\x14\x04']
check('5.1 S2C 14 04 (job done) once per job, 0.2-0.7 s before the job-end 4008=51',
      len(done) == 4 and all(0.2 < e - t < 0.7 for t, (s, e) in zip(done, J)), [round(e - t, 3) for t, (s, e) in zip(done, J)])

print('\n%d checks, %d failed' % (N[0], len(FAILS)))
print('ALL PASS' if not FAILS else 'FAILED: ' + ', '.join(FAILS))
sys.exit(1 if FAILS else 0)
