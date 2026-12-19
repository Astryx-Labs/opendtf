#!/usr/bin/env python3
"""Check every claim marked *proven* in CAPTURE009.md against the capture-009 pcap.

    PYTHONDONTWRITEBYTECODE=1 python3 verify009.py          (about 1-2 min; parsed ops cached, see cap009.py)

Ends with ALL PASS, or lists the failing checks. Analysis only: reads the pcap and the 9100 job file, nothing else.
"""
import sys, os, re, math, struct, mmap, collections, hashlib
HERE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, HERE); sys.path.insert(0, os.path.join(HERE, '..')); sys.path.insert(0, os.path.join(HERE, '..', 'pass_analysis'))
import raster_model as rm
import sem
from cap009 import all_ops, ops_sem, window, clk, T, PCAP, DEV, buffers
from passtab9 import passes, jobs
from dirfit import print_target, far
import feather9
from feather9 import collect, shares, model_w, job
from geometry import base, GEOM
from decode import dots

K = 1.8829
CY = 286.65 * 25.4 / 1440
YC = 1135807.599     # YDIV constant: 1135807.6 is 1 too high for YTAB 50 and 800 (2*YTAB a perfect square)
res = collections.OrderedDict()


def chk(name, ok, detail=''):
    r = res.setdefault(name, [0, 0, ''])
    r[0] += 1; r[1] += bool(ok)
    if not ok and not r[2]:
        r[2] = str(detail)[:200]


O = all_ops()
J = jobs()
ARMS = {i: passes(i) for i in range(6)}
MODE = {0: 'double', 1: 'double', 2: 'normal', 3: 'normal', 4: 'normal', 5: 'normal'}   # by weave STEP (16 / 40)

# ------------------------------------------------------------------ 0. jobs, raster bursts, the 81-byte blip
chk('six jobs (4008=51 start pair ... 4008=51 end)', len(J) == 6, J)
START = ['07:15:19.197', '07:16:51.427', '07:18:07.277', '07:18:58.549', '07:20:43.124', '07:22:05.831']
END = ['07:16:21.504', '07:17:53.577', '07:18:37.944', '07:19:45.323', '07:21:49.303', '07:22:53.242']
for i in range(6):
    chk('job windows match the timeline', clk(J[i][0]) == START[i] and clk(J[i][1]) == END[i], (clk(J[i][0]), clk(J[i][1])))

PAY = [259241760, 259195680, 103775040, 103775040, 103775040, 103775040]
BUF = {}
for i in range(6):
    b = buffers(J[i][0] - 0.2, J[i][1] + 0.2)
    BUF[i] = b
    chk('EP 0x01 payload per burst', sum(len(x) for _, x in b) == PAY[i], (i, sum(len(x) for _, x in b)))
    arms = ARMS[i][0]
    chk('one buffer per arm, buffer = W*720 bytes', len(b) == len(arms) and all(len(x) == p['W'] * 720 for p, (_, x) in zip(arms, b)), i)


def ep1_frames():
    f = open(PCAP, 'rb'); d = mmap.mmap(f.fileno(), 0, access=mmap.ACCESS_READ)
    off = 24; out = []
    while off + 16 <= len(d):
        sec, usec, incl, orig = struct.unpack_from('<IIII', d, off); s = off + 16; off = s + incl
        if incl < 27: continue
        hl = struct.unpack_from('<H', d, s)[0]
        if struct.unpack_from('<H', d, s + 19)[0] != DEV or d[s + 21] != 0x01: continue
        if d[s + 16] & 1: continue                     # count submissions only (the Windows log's convention)
        out.append((sec + usec / 1e6, incl - hl, hl))
    return out


FR = ep1_frames()
groups = []
for fr in FR:
    if groups and fr[0] - groups[-1][-1][0] < 8: groups[-1].append(fr)
    else: groups.append([fr])
# the Windows log counts frames (submission + completion, incl. zero-length packets) and bytes incl. the 27-byte header
WIN = [(967, 259267869), (967, 259221789), (394, 103785678), (394, 103785678), (391, 103785597), (3, 81), (394, 103785678)]
chk('7 EP 0x01 frame groups (6 bursts + the blip)', len(groups) == 7, len(groups))
for g, (n, b) in zip(groups, WIN):
    chk('Windows-log URB/byte counts = EP 0x01 frames, payload + 27-byte header each', len(g) == n and sum(x[1] + x[2] for x in g) == b,
        (len(g), sum(x[1] + x[2] for x in g)))
blip = groups[5]
chk('81-byte blip = 3 zero-length EP 0x01 frames within 0.03 s after job-5 end (4008=51)',
    all(x[1] == 0 for x in blip) and 0 <= blip[0][0] - J[4][1] < 0.03 and blip[-1][0] - J[4][1] < 0.03, [(clk(x[0]), x[1]) for x in blip])
last_data5 = max(t for t, k, a, v in O if k == 'D' and J[4][0] < t < J[4][1])
chk('burst-5 raster ends 07:21:24.539 (before the cut)', clk(last_data5) == '07:21:24.539', clk(last_data5))

# ------------------------------------------------------------------ 1. identity of the bursts
NARM = [125, 125, 50, 50, 50, 50]
for i in range(6):
    arms = ARMS[i][0]
    chk('arm count per burst', len(arms) == NARM[i], (i, len(arms)))
    if i < 3:
        chk('bursts 1-3 bidirectional: n even AWAY, n odd HOME-WARD (410B bit 4 and move direction)',
            all((k % 2 == 0) == (p['dir'] == 'AWAY') and p['move'][0] == ('AWAY' if p['dir'] == 'AWAY' else 'HOME-WARD') for k, p in enumerate(arms)), i)
    else:
        chk('bursts 4-6 unidirectional: every pass AWAY (410B=0x10/0x11), print move AWAY',
            all(p['dir'] == 'AWAY' and p['move'][0] == 'AWAY' for p in arms), i)
H = {i: [hashlib.sha1(x).digest() for _, x in BUF[i]] for i in range(6)}
chk('bursts 4, 5, 6 raster byte-identical (50/50 buffers each)', H[3] == H[4] == H[5])
chk('burst 3 vs 4: the 25 even (AWAY) buffers identical, the 25 odd ones differ',
    [k for k in range(50) if H[2][k] == H[3][k]] == list(range(0, 50, 2)))
regs = lambda i: [(p['fire'], p['W'], p['feed']) for p in ARMS[i][0]]
chk('bursts 4, 5, 6: identical 0x4130/0x4134/feed per pass', regs(3) == regs(4) == regs(5))

# ------------------------------------------------------------------ 2. geometry, coverage, feather
D = {}
for i in (0, 1, 2, 3):
    D[i] = collect(i, keep_pixels=True)
for i in (4, 5):
    D[i] = collect(i)
Y0 = D[0]['Y0']
for i in range(6):
    chk('geometry: every dot on an inked pixel/plane with base(n)=Y0-LEAD+STEP*n+D[n%8], q in range (STEP 16/LEAD 1428 bursts 1-2, 40/1404 bursts 3-6)',
        D[i]['bad'] == 0 and D[i]['mode'] == MODE[i], (i, D[i]['bad'], D[i]['mode']))


def counts(d, r):
    c = collections.Counter()
    for k, s in d['pix'].items():
        for p in s:
            if p[0] == r and p[3] == 0: c[(p[1], p[2])] += 1
    ink = sum(d['ink'][(r, y)] for y in range(job()['rows']))
    return c, ink


for i in (0, 1, 2):
    for r in range(6):
        c, ink = counts(D[i], r)
        h = collections.Counter(c.values())
        if r in (3, 5) and i == 0:
            chk('burst 1 white: every inked pixel printed 1-3x per head row, mean 2.000+-0.002',
                len(c) == ink and set(h) <= {1, 2, 3} and abs(sum(c.values()) / ink - 2) < 0.002, (r, dict(h)))
        else:
            chk('colour (all bursts) and white (bursts 2, 3): every inked pixel printed exactly once per head row',
                len(c) == ink and set(h) == {1}, (i, r, dict(h)))
spl = lambda s: ({p for p in s if p[0] not in (3, 5)}, {p for p in s if p[0] in (3, 5)})
chk('burst 1 vs 2: colour dot sets identical in 125/125 passes',
    all(spl(D[0]['pix'][k])[0] == spl(D[1]['pix'][k])[0] for k in range(125)))
chk('burst 2 white dots are a subset of burst 1 white dots, pass by pass (125/125)',
    all(spl(D[1]['pix'][k])[1] <= spl(D[0]['pix'][k])[1] for k in range(125)))
chk('burst 3 vs 4: printed dot set (r, x, y, plane) identical in 50/50 passes',
    all(D[2]['pix'][k] == D[3]['pix'][k] for k in range(50)))
for i in (0, 1, 2):
    mode = D[i]['mode']; ws = 91 - GEOM[mode]['step']
    for r in range(6):
        sh = shares(D[i], r, min_ink=100)
        m = 2 if (i == 0 and r in (3, 5)) else 1
        dev = max(abs(v - m * model_w(mode, r, q) / ws) for q, v in sh.items())
        chk('per-nozzle share = m*w(q)/(91-STEP), w = min(ramp, STEP, ramp) (max dev <= 0.03)', dev <= 0.03, (i, r, round(dev, 3)))

# ------------------------------------------------------------------ 3. registers per pass
CONSTS = {'W 4150..415B = 87f923ff0052008100530080', 'W R4120 = 25140 (0x6234)', 'W R4124 = 36 (0x24)',
          'W R4126 = 36 (0x24)', 'W R4128 = 48828 (0xbebc)', 'W R412C = 8257486 (0x7dffce)', 'W R4160 = 65535 (0xffff)'}
for i in range(6):
    seen = {s for t, s in sem.events(ops_sem(J[i][0], J[i][1])) if s.startswith(('W R412', 'W 4150', 'W R416'))}
    chk('head constants identical in all six jobs (PASS_SPEC values)', seen == CONSTS, (i, seen ^ CONSTS))
    arms = ARMS[i][0]; cum = 0
    for k, (p, (_, buf)) in enumerate(zip(arms, BUF[i])):
        ds = dots(buf)
        if p['dir'] == 'AWAY':
            X0 = p['fire'] - 2976; xs_min = min(X0 + c - rm.OFF[r] for c, r, q in ds)
            chk('0x4130 = X0 + 2976 for AWAY passes (bi and uni), X0 = floor16(min x)', X0 == xs_min // 16 * 16, (i, k))
        else:
            X1 = p['fire'] - 3550; X0 = X1 - p['W'] + 563
            xs_min = min(X1 - c + rm.SPAN - rm.OFF[r] for c, r, q in ds)
            chk('0x4130 = X1 + 3550 for HOME-WARD passes, X0 = floor16(min x)', X0 == xs_min // 16 * 16, (i, k))
        chk('R 0x4138 = W - 1', p['r4138'] == p['W'] - 1, (i, k))
        cum += p['W'] * 360
        chk('R 0x4144 = cumulative sum W*360', p['r4144'] == cum, (i, k))

# ------------------------------------------------------------------ 4. feeds
for i in range(6):
    arms = ARMS[i][0]; st = GEOM[MODE[i]]['step']
    R = [base(MODE[i], k) - base(MODE[i], 0) for k in range(len(arms))]
    for k, p in enumerate(arms):
        if k + 1 < len(arms):
            f = 2 * (math.floor(CY * R[k + 1] / 2) - math.floor(CY * R[k] / 2))
            ytab = min(f // 2, 600)
            ok = p['feed'] == f and p['ytab'] == ytab and p['ydiv'] == math.floor(YC * math.sqrt(2 * ytab)) and p['f40a1'] == 0x1a
            chk(f'feed after pass k = PASS_SPEC formula with this burst\'s STEP; YTAB = min(FEED/2, 600), YDIV = floor(1135807.599*sqrt(2*YTAB)); 0x40A1=0x1A', ok, (i, k, p['feed'], f))
        else:
            chk('feed after the last pass = 0', p['feed'] == 0, (i, k))

# ------------------------------------------------------------------ 5. X moves
for i in range(6):
    arms, moves, feeds = ARMS[i]
    for k, p in enumerate(arms):
        T_ = print_target(arms, k)
        chk('print move: tab 1600, div 16 058 228, STEPS = floor(K*|T-p|), p = a POS latched after the arm',
            p['move'][2:] == (1600, 16058228) and any(math.floor(K * abs(T_ - x)) == p['move'][1] for x in p['pos']), (i, k))
    rets = [m for m in moves if m[4] == 13649366]
    if i < 3:
        chk('bidirectional bursts: no return moves', not rets and all(p['ret'] is None for p in arms), i)
    else:
        chk('uni: 49 return moves, HOME-WARD, tab 1600, div 13 649 366', len(rets) == 49 and all(m[1] == 'HOME-WARD' and m[3] == 1600 for m in rets), i)
        for k, p in enumerate(arms[:-1]):
            Tr = arms[k + 1]['fire'] - 850
            chk('uni return: STEPS = floor(K*(p - (0x4130_next - 850))), p = a POS latched after the pass',
                p['ret'] is not None and any(math.floor(K * (x - Tr)) == p['ret'][1] for x in p['pos_ret']), (i, k))
        chk('uni: no return after the last pass', arms[-1]['ret'] is None, i)
    pos = [m for m in moves if (m[3], m[4]) == (1600, 38519772)]
    chk('one positioning move (tab 1600, div 38 519 772) AWAY to 0x4130(first) - 850, before the first arm',
        len(pos) == 1 and pos[0][1] == 'AWAY' and pos[0][0] < arms[0]['t'], (i, pos))

# uni per-pass order: pass complete (R4138) < return move < 400F == 0x19 < next arm
for i in (3, 4, 5):
    s, e = J[i]
    ev = [(t, k, a, v) for t, k, a, v in O if s <= t <= e]
    arms, moves, _ = ARMS[i]
    rets = [m[0] for m in moves if m[4] == 13649366]
    done = [t for t, k, a, v in ev if k == 'R' and a == 0x410e and v == 0x05]
    for k in range(49):
        a_next = arms[k + 1]['t']
        last400f = [v for t, kk, a, v in ev if kk == 'R' and a == 0x400f and rets[k] < t < a_next][-1:]
        chk('uni order: pass k complete (410E=05) < return move < 400F=0x19 < arm k+1',
            done[k] < rets[k] < a_next and last400f == [0x19], (i, k))
TM = {}
for i in range(6):
    a = ARMS[i][0]
    TM[i] = (a[-1]['t'] - a[0]['t']) / (len(a) - 1)
chk('arm-to-arm period: bi 0.40-0.43 s (burst 3), uni 0.71-0.75 s (bursts 4-6)',
    0.40 <= TM[2] <= 0.43 and all(0.71 <= TM[i] <= 0.75 for i in (3, 4, 5)), TM)

# parking
PARK = {0: (850, 28075867), 1: (850, 28075867), 2: (850, 28075867), 3: (850, 28075867), 4: (400, 45503527), 5: (850, 28075867)}
for i in range(6):
    arms, moves, _ = ARMS[i]
    after = [m for m in moves if m[0] > arms[-1]['t'] and m[1] == 'HOME-WARD' and m[4] != 13649366 and m[4] != 16058228]
    chk('park: fast profile (850/28 075 867; burst 5 before the cut: 400/45 503 527), then slow tab 50',
        (after[0][3], after[0][4]) == PARK[i] and (after[1][3], after[1][4]) == (50, 1817292157), (i, after[:2]))

# ------------------------------------------------------------------ 6. the cut (burst 5)
s5, e5 = J[4]
ev5 = [(t, s) for t, s in sem.events(ops_sem(T('07:21:27.5'), e5)) if not s.startswith(('R 401e=00', 'DATA'))]
seq = [s for t, s in ev5 if s.startswith(('XMOVE', 'YFEED', 'W 401e', 'W 40a1'))]
EXPECT = ['XMOVE HOME-WARD len=12525 tab=400 div=45503527', 'XMOVE HOME-WARD len=246 tab=50 div=1817292157',
          'W 40a1=1a', 'YFEED len=28665 tab=800 div=45432303',
          'XMOVE AWAY len=26 tab=850 div=77743178', 'W 401e=10', 'XMOVE AWAY len=22417 tab=850 div=77743178',
          'W 401e=00', 'XMOVE HOME-WARD len=22478 tab=850 div=77743178', 'XMOVE AWAY len=30 tab=50 div=1817292157',
          'W 40a1=18', 'YFEED len=17199 tab=800 div=45432303']
chk('burst 5 after the last pass: park, feed +28665, cutter moves, 401E=0x10 on/off, feed -17199 (exact order and values)', seq == EXPECT, seq)
chk('forward cutter feed = 100.00 mm and reverse = 60.00 mm at 286.65 steps/mm', round(28665 / 286.65, 2) == 100.0 and round(17199 / 286.65, 2) == 60.0)
chk('cutter feeds: YDIV = floor(YC*sqrt(2*800)) with YTAB 800 (above the 600 print cap)', math.floor(YC * math.sqrt(1600)) == 45432303)


def tof(s):
    return [t for t, x in ev5 if x == s][0]


pos = [(t, int(x.split('= ')[1])) for t, x in ev5 if x.startswith('R POS')]
pos_before = lambda t0: [p for t, p in pos if t < t0][-1]
t_home = tof('XMOVE HOME-WARD len=22478 tab=850 div=77743178')
chk('cut return = floor(K*POS) to count 0 (POS latched just before: 11938)', pos_before(t_home) == 11938 and math.floor(K * 11938) == 22478)
t_corr = tof('XMOVE AWAY len=30 tab=50 div=1817292157')
chk('correction after the cut return: POS -16 -> AWAY floor(K*16) = 30, slow park profile', pos_before(t_corr) == -16 and math.floor(K * 16) == 30)
t_on, t_off = tof('W 401e=10'), tof('W 401e=00')
chk('401E=0x10 on for 5.0-5.3 s, only while the carriage travels AWAY; off before the return',
    5.0 <= t_off - t_on <= 5.3 and tof('XMOVE AWAY len=22417 tab=850 div=77743178') > t_on and t_off < t_home, t_off - t_on)
chk('max carriage count during the cut 11 900-12 000 (POS at 401E off = 11951)', max(p for t, p in pos) == 11951 and pos_before(t_off + 0.01) == 11951)
reads_before = lambda t0, w: [x for t, x in ev5 if t0 - w < t < t0 and x[:6] in ('R 4a0c', 'R 4a0e', 'R 40c0')]
chk('before the first cutter move and before the return: R 4A0C=00, 4A0E=00, 40C0=38 (tray down, uncapped)',
    {'R 4a0c=00', 'R 4a0e=00', 'R 40c0=38'} <= set(reads_before(tof('XMOVE AWAY len=26 tab=850 div=77743178'), 0.2))
    and {'R 4a0c=00', 'R 4a0e=00', 'R 40c0=38'} <= set(reads_before(t_home, 0.2)))
chk('before 401E=0x10: R 401F; before 401E=00: R 401E (=10), R 401F', [x for t, x in ev5 if t_on - 0.01 < t < t_on][-1:] == ['R 401f=00']
    and 'R 401e=10' in [x for t, x in ev5 if t_off - 0.01 < t < t_off])
W401E = [(t, v) for t, k, a, v in O if k == 'W' and a == 0x401e]
chk('401E is only ever written 0x00, 0x02 (pump, job start) and 0x10 (once, the cut)', sorted({v for t, v in W401E}) == [0, 2, 16] and sum(v == 16 for t, v in W401E) == 1)
W40A1 = [(t, v) for t, k, a, v in O if k == 'W' and a == 0x40a1]
chk('0x40A1 written 0x1A before every feed except the reverse feed (0x18, once)', sum(v == 0x18 for t, v in W40A1) == 1 and all(v in (0x1a, 0x18) for t, v in W40A1))
r40a1 = [(t, v) for t, k, a, v in O if k == 'R' and a == 0x40a1 and t > t_off]
chk('0x40A1 keeps 0x18 until the next feed: job 6 reads 0x18, writes 0x1A', r40a1[1][1] == 0x18 and min(t for t, v in W40A1 if t > r40a1[1][0]) - r40a1[1][0] < 0.01, r40a1[:3])
chk('job end (4008=51) 2.0-3.5 s after the reverse feed is issued (feed time)', 2.0 < e5 - tof('YFEED len=17199 tab=800 div=45432303') < 3.5)
ev6 = [s for t, s in sem.events(ops_sem(J[5][0], T('07:23:54.5')))]
chk('burst 6 and the 61 s after it: no 401E=0x10, no 0x40A1=0x18, no feed with YTAB > 600, no cutter-profile move',
    not any(x in ('W 401e=10', 'W 40a1=18') or 'div=77743178' in x or re.match(r'YFEED len=\d+ tab=(\d{4}|[7-9]\d\d)', x) for x in ev6))
chk('no other job has a cutter feed or cutter-profile move',
    all(not any(x[4] != 0x1a or x[2] > 600 for x in ARMS[i][2]) and not any(m[4] == 77743178 for m in ARMS[i][1]) for i in (0, 1, 2, 3, 5)))

# ------------------------------------------------------------------ 7. between jobs: settings changes send nothing
IDLE_W = {(0x4108, 0), (0x4108, 8), (0x4008, 0x11)}
for i in range(5):
    w = {(a, v) for t, k, a, v in O if k == 'W' and J[i][1] + 6 < t < J[i + 1][0]}
    chk('between jobs only the idle heartbeat/latch writes (4008=11, 4108=00/08): setting changes do not reach USB', w <= IDLE_W, (i, w - IDLE_W))

# ------------------------------------------------------------------ 8. flash counters (observation; never replicate)
imgs = []; cur = {}
for t, k, a, v in O:
    if k == 'W' and 0x5000 <= a < 0x6000: cur[a - 0x5000] = v
    if k == 'W' and a == 0x40d0 and v == 0x1d:
        imgs.append(bytes(cur.get(j, 0) for j in range(4096))); cur = {}
c4 = [imgs[j][4] for j in range(0, 12, 2)]
chk('flash word +0x004 per job end: +1 each, +2 at the cut job (16,17,18,19,21,22)', c4 == [16, 17, 18, 19, 21, 22], c4)

# ------------------------------------------------------------------ report
bad = 0
for name, (n, ok, det) in res.items():
    st = 'PASS' if n == ok else 'FAIL'
    bad += n != ok
    print(f'{st} {ok}/{n}  {name}' + (f'   first failure: {det}' if n != ok else ''))
print('ALL PASS' if not bad else f'{bad} FAILED')
sys.exit(1 if bad else 0)
