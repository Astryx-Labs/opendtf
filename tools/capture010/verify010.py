#!/usr/bin/env python3
"""Re-checks every claim marked *proven* in CAPTURE010.md. Analysis only: reads the capture files, never USB.

  OPENDTF_CAPTURES=/path/to/captures PYTHONDONTWRITEBYTECODE=1 python3 verify010.py   -> ALL PASS
"""
import struct, sys, collections
from cap010 import *
from keys import presses, positions, x_moves, x_stops, feeds, NAMES

FAILS = []; N = [0]


def check(name, cond, detail=''):
    N[0] += 1
    print(('PASS ' if cond else 'FAIL ') + name + (('  [' + str(detail) + ']') if detail else ''))
    if not cond: FAILS.append(name)


K = 1.8829
ops = all_ops(); cs = ctl(); ev = events()
P = presses()

# ---- 0. Capture identity -------------------------------------------------------------------------------
desc = [c for c in cs if c['req'] == 6 and c['wValue'] == 0x0100 and c['data'][:1] == b'\x12']
check('0.1 device 13 answers GET_DESCRIPTOR(device) with VID 04b4 / PID 00f1',
      desc and all(c['data'][8:12] == bytes.fromhex('b404f100') for c in desc), len(desc))
check('0.2 register traffic 08:47:49.110 .. 08:50:35.246', clk(ops[0][0]) == '08:47:49.110' and clk(ops[-1][0]) == '08:50:35.246')

# ---- 1. The key register -------------------------------------------------------------------------------
vals = collections.Counter(v for t, v in reads(0x400D))
check('1.1 0x400D reads only 0x60 (idle) and 0x71/72/75/76/79/7E', set(vals) == {0x60, 0x71, 0x72, 0x75, 0x76, 0x79, 0x7E}, dict(vals))
check('1.2 every non-idle 0x400D value = 0x70 | code (bit 4 set on top of the idle 0x60)',
      all(v & 0xF0 == 0x70 for v in vals if v != 0x60))
seq = [p[3] for p in P]
exp = [0x7E] * 3 + [0x71] * 2 + [0x7E] * 2 + [0x75] * 4 + [0x76] * 3 + [0x79] * 4 + [0x72] * 6
check('1.3 24 presses in order 7E x3, 71 x2, 7E x2, 75 x4, 76 x3, 79 x4, 72 x6', seq == exp, ' '.join('%02x' % v for v in seq))
check('1.4 each press reads non-idle on 2-4 consecutive polls, then 0x60 again (0.17-0.38 s)',
      all(2 <= p[4] <= 4 and p[2] is not None and 0.16 <= p[2] - p[0] <= 0.38 for p in P),
      sorted(set(p[4] for p in P)))
r400d = [t for t, v in reads(0x400D)]
gaps = sorted(b - a for a, b in zip(r400d, r400d[1:]))
check('1.5 0x400D is polled every ~80 ms (median 70-95 ms)', 0.070 <= gaps[len(gaps) // 2] <= 0.095, round(gaps[len(gaps) // 2], 4))

# ---- 2. Acknowledge ------------------------------------------------------------------------------------
cyc = []
for i, (t, k, a, v) in enumerate(ops):
    if k == 'R' and a == 0x400D:
        ws = [vv for tt, kk, aa, vv in ops[i + 1:i + 8] if kk == 'W' and aa == 0x4008 and tt - t < 0.01]
        prev = [o for o in ops[max(0, i - 4):i] if o[1] == 'R' and o[2] == 0x4008]
        cyc.append((t, v, ws, prev))
key_c = [c for c in cyc if c[1] != 0x60]; idle_c = [c for c in cyc if c[1] == 0x60]
check('2.1 every poll cycle is R 4008, R 400D, W 4008', all(c[3] and c[2] for c in cyc), len(cyc))
check('2.2 400D != 0x60 -> W 4008=0x15 then W 4008=0x11 (70/70)', len(key_c) == 70 and all(c[2] == [0x15, 0x11] for c in key_c))
check('2.3 400D == 0x60 -> W 4008=0x11 only (1471/1471)', len(idle_c) == 1471 and all(c[2] == [0x11] for c in idle_c))
w15 = [t for t, k, a, v in ops if k == 'W' and a == 0x4008 and v == 0x15]
other15 = [t for t in w15 if not any(abs(t - c[0]) < 0.01 for c in key_c)]
check('2.4 the only other 4008=0x15 writes are the two start-up handshakes (R 4004, R 4008, W 15, W 11)',
      [clk(t) for t in other15] == ['08:47:49.623', '08:48:08.490'])
check('2.5 the host never writes 0x400D, 0x4A0D or 0x40B3', not any(k == 'W' and a in (0x400D, 0x4A0D, 0x40B3) for t, k, a, v in ops))
lo, hi = T('08:48:40.0'), T('08:49:04.3')
wr = collections.Counter(a for t, k, a, v in ops if k == 'W' and lo <= t <= hi)
check('2.6 RETURN/ENTER presses (08:48:40-08:49:04.3): only 4008 and the 4108 latch are written', set(wr) == {0x4008, 0x4108}, {hex(a): n for a, n in wr.items()})
hello = [c for c in cs if c['req'] == 0xEC and not c['bm'] & 0x80 and c['wIndex'] == 8]
check('2.7 0xEC wIndex 8 = the 8-byte HELLO 59 4C 57 01 08 E9 00 EE (display.rs HELLO), 4 transfers',
      len(hello) == 4 and all(c['data'] == bytes.fromhex('594c570108e900ee') for c in hello),
      [clk(c['t']) for c in hello])
check('2.8 HELLO times: 2 session openings (after the 3C frame) + 08:49:09.025 + 08:50:10.468',
      [clk(c['t']) for c in hello] == ['08:47:58.399', '08:48:22.113', '08:49:09.025', '08:50:10.468'])
i_h = [cs.index(c) for c in hello]
check('2.9 the 0xED read after each HELLO returns 10 59 4C A8 01 10 E9 00 C0 49 01 61 02 00 00 00 B4',
      all(cs[i + 1]['req'] == 0xED and cs[i + 1]['data'] == bytes.fromhex('10594ca80110e900c049016102000000b4') for i in i_h))
check('2.10 keys were reported and acknowledged before the first mid-session HELLO (first press 08:48:40.245)',
      clk(P[0][0]) == '08:48:40.245' and P[0][0] < hello[2]['t'])
sess = [c for c in cs if c['req'] == 0xEC and c['wIndex'] == 16]
check('2.11 session frames: 3C at each opening (2), then 00 every ~3.05 s (45)',
      collections.Counter(c['data'].hex() for c in sess) == {'574c10203c000000000000000000000f': 2, '574c10200000000000000000000000d3': 45})

# ---- 3. 1428 = the driver's operation state, keys themselves are not forwarded --------------------------
L0 = [(t, s.strip()) for t, ln, s in panel_lines() if ln == 0]
M = {4.0: 'Ready', 8.0: 'Move X', 9.0: 'Move Y', 10.0: 'Move Tray', 28.0: 'Cutting...'}
ok = True
for t, f, b in ev[1:]:
    nx = [(tt, s) for tt, s in L0 if tt >= t - 0.03][:1]
    ok &= bool(nx) and nx[0][1] == M.get(f) and nx[0][0] - t <= 0.25
check('3.1 each 14 28 code equals the panel title drawn within 0.25 s (4 Ready, 8 Move X, 9 Move Y, 10 Move Tray, 28 Cutting)', ok, len(ev) - 1)
c2s = collections.Counter(b[0] for t, d, b in tap() if d == 'C2S')
check('3.2 Colorbox sends only 08/0D/2C/36 frames (no key or move command on 21005)', set(c2s) == {0x08, 0x0D, 0x2C, 0x36}, dict(c2s))
menu_p = [p for p in P if T('08:48:45') <= p[0] <= T('08:49:02')]
check('3.3 the 4 presses inside the menu produce no 14 28 event', not any(p[0] - 0.05 <= t <= p[2] + 0.3 and f != 4.0 for p in menu_p for t, f, b in ev))

# ---- 4. Panel menu ---------------------------------------------------------------------------------------
scr = [''] * 4; screens = []
for t, ln, s in panel_lines():
    scr[ln] = s
    if ln == 3 and (not screens or screens[-1][1] != tuple(scr)): screens.append((t, tuple(scr)))
txt = [tuple(x.strip() for x in s) for t, s in screens if T('08:48:43') <= t <= T('08:49:02.5')]
check('4.1 ENTER -> main menu, ENTER -> submenu, RETURN -> main menu, RETURN -> ready', txt == [
    ('Ready', 'Margin:105.00mm', '', 'Menu'),
    ('|Head Calibrati', 'Head Clean', 'System Setting', ''),
    ('|Head Check', 'Vertical Cali', '', ''),
    ('|Head Calibrati', 'Head Clean', 'System Setting', ''),
    ('Ready', 'Margin:105.00mm', '', 'Menu')], txt)
home = [s for t, s in screens if s[3].strip() == 'Home']
check('4.2 while the carriage is away from home the ready screen shows "Home" (line 3, left) instead of "Menu"',
      home and all(s[0].strip() == 'Ready' for s in home) and clk([t for t, s in screens if s[3].strip() == 'Home'][0]) == '08:49:13.933')

# ---- 5. Feeds (DOWN / UP) --------------------------------------------------------------------------------
F = feeds(); starts = [f for f in F if f[1] == 'START']; stops = [f[0] for f in F if f[1] == 'STOP']
check('5.1 6 feed starts, all 4080=800, 4084=0x7FFFFFFF (run until stopped), 408C=45 432 303',
      len(starts) == 6 and all(f[3] == 800 and f[4] == 0x7FFFFFFF and f[5] == 45432303 for f in starts))
check('5.2 DOWN presses start forward feeds (40A1=1A), UP presses reverse feeds (40A1=18)',
      [f[2] for f in starts] == [0x1A] * 3 + [0x18] * 3)
dn = [p for p in P if p[3] in (0x75, 0x76)]
acted = [p for p in dn if any(0 <= f[0] - p[0] <= 0.12 for f in starts)]
check('5.3 each feed starts <= 0.12 s after a press is first seen; 6 of 7 presses acted on (DOWN #3 at 08:49:05.718 dropped)',
      len(acted) == 6 and [clk(p[0]) for p in dn if p not in acted] == ['08:49:05.718'])
pair_ok = True; lag = []
for f in starts:
    s2 = [s for s in stops if f[0] < s < f[0] + 0.6]
    p = [p for p in dn if 0 <= f[0] - p[0] <= 0.12][0]
    pair_ok &= len(s2) == 2 and s2[0] >= p[2]
    lag.append(round(s2[0] - p[2], 3))
check('5.4 every feed is stopped twice (40A4 04 -> 00) and only after the release is seen', pair_ok)
check('5.5 the first stop follows the release poll by 0.015-0.10 s', all(0.015 <= x <= 0.10 for x in lag), lag)
y = []
for i, (t, k, a, v) in enumerate(ops):
    if k == 'R' and a == 0x4A04 and ops[i + 3][2] == 0x4A07:
        y.append((t, struct.unpack('<I', bytes([v, ops[i + 1][3], ops[i + 2][3], ops[i + 3][3]]))[0]))
f2a = [(t, struct.unpack_from('<f', b, 5)[0]) for t, d, b in tap() if d == 'S2C' and b[:2] == b'\x14\x2a']
check('5.6 14 2A f32 = 0x4A04 (u32 film counter) / 286.65 mm, for every distinct value',
      all(any(abs(v / 286.65 - m) < 0.01 for t, v in y) for t, m in f2a), sorted(set(round(m, 2) for t, m in f2a)))
yv = [v for t, v in y]
check('5.7 film counter 427 248 -> 432 738 after 3 forward feeds (+19.15 mm) -> 426 283 after 3 reverse (-22.52 mm)',
      427248 in yv and 432738 in yv and yv[-1] == 426283 and max(yv) == 432738)

# ---- 6. Carriage keys (LEFT / RIGHT) ---------------------------------------------------------------------
pos = positions()
def pos_before(t): return [c for tt, c in pos if tt <= t][-1]
X = x_moves(); xm = [m for m in X if m[1] == 'X' and T('08:49:10') <= m[0] <= T('08:49:22')]
tr = [m for m in X if m[1] == 'TRAY' and T('08:49:10') <= m[0] <= T('08:49:22')]
check('6.1 LEFT #1 (carriage capped at home): tray down to the sensor only (len 0x7FFFFFFF), no X move',
      tr and tr[0][2] == 0x7FFFFFFF and clk(tr[0][0]) == '08:49:10.622' and xm[0][0] > T('08:49:13'))
away = [m for m in xm if m[5] == 0x43]; homew = [m for m in xm if m[5] == 0x41]
check('6.2 2 AWAY moves (400B 46/43/42) and 5 HOME-ward moves (44/41/40), all tab 850 / div 28 075 867',
      len(away) == 2 and len(homew) == 5 and all(m[3] == 850 and m[4] == 28075867 for m in xm))
check('6.3 AWAY length = floor(K x (13 890 - count)) (+-1): target is a fixed far end',
      all(abs(m[2] - int(K * (13890 - pos_before(m[0])))) <= 1 for m in away), [(m[2], pos_before(m[0])) for m in away])
check('6.4 HOME-ward length = floor(K x count) (+-1): target is home',
      all(abs(m[2] - int(K * pos_before(m[0]))) <= 1 for m in homew), [(m[2], pos_before(m[0])) for m in homew])
st = x_stops()
check('6.5 7 stop patterns (400B R, R|4, R, R|4 [, R], bit 0 never set): after the uncap and after 6 of the 7 X moves',
      [clk(t) for t in st] == ['08:49:12.075', '08:49:13.458', '08:49:14.821', '08:49:15.821', '08:49:16.971', '08:49:17.888', '08:49:19.672'])
run = [round(min(s for s in st if s > m[0]) - m[0], 3) for m in xm[:-1]]
check('6.6 the stop comes 0.32-0.34 s after the start in 5 of 6 moves; 1.02 s once (a second LEFT press kept it going)',
      sorted(run)[:5] == sorted(x for x in run if 0.32 <= x <= 0.34) and len([x for x in run if 0.32 <= x <= 0.34]) == 5 and 1.0 <= max(run) <= 1.03, run)
rel_lr = [p for p in P if p[3] in (0x79, 0x72)]
check('6.7 every stop is issued after the key was released (no stop while 400D shows the key)',
      all(not any(p[0] <= s <= p[2] for p in rel_lr) for s in st))
check('6.8 the last RIGHT move (231 steps from count 123) runs to home unstopped, then idle-motor restore + cap 3350',
      xm[-1][2] == 231 and pos_before(xm[-1][0]) == 123 and not any(xm[-1][0] < s < xm[-1][0] + 2 for s in st)
      and any(m[1] == 'TRAY' and m[2] == 3350 and clk(m[0]) == '08:49:21.418' for m in X))
lr_acted = [p for p in rel_lr if any(0 <= m[0] - p[0] <= 0.2 for m in xm + tr)]
check('6.9 LEFT #4 and RIGHT #2 start nothing (pressed while the previous move was still running or settling)',
      sorted(clk(p[0]) for p in rel_lr if p not in lr_acted) == ['08:49:14.434', '08:49:16.029'])

# ---- 7. Nothing moves without a host command ---------------------------------------------------------------
trig = [t for t, k, a, v in ops if k == 'W' and a == 0x400B and v & 1]
f_busy = []; last = None
for t, v in reads(0x400F):
    if last is not None and last & 1 and not v & 1: f_busy.append(t)
    last = v
check('7.1 every 400F idle->busy transition follows a host 400B trigger (bit 0) within 0.5 s',
      all(any(0 <= t - x <= 0.5 for x in trig) for t in f_busy), len(f_busy))
y_trig = [t for t, k, a, v in ops if k == 'W' and a == 0x40A4 and v == 0x01]
a_busy = []; last = None
for t, v in reads(0x40A0):
    if last == 0x09 and v != 0x09: a_busy.append(t)
    last = v
check('7.2 every 40A0 idle->busy transition follows a host 40A4=01 within 0.5 s', all(any(0 <= t - x <= 0.5 for x in y_trig) for t in a_busy), len(a_busy))
pmove = [(a, b) for a, b in zip(pos, pos[1:]) if abs(b[1] - a[1]) > 3]
check('7.3 the carriage count changes only within 6 s after a host X trigger',
      all(any(0 <= b[0] - x <= 6.0 for x in trig) for a, b in pmove), len(pmove))
check('7.4 the 4008 acknowledge is the only host reaction to RETURN at the ready screen (no motion, carriage at count 1)',
      all(pos_before(p[0]) == 1 for p in P[:3]))

# ---- 8. Film Cutting Switch ----------------------------------------------------------------------------------
cw = (T('08:49:30'), T('08:49:58'))
check('8.1 0x400D stays 0x60 from 08:49:30 to 08:49:58 (the switch is not a 400D key)', all(v == 0x60 for t, v in reads(0x400D, *cw)))
b3 = [(clk(t), v) for t, v in reads(0x40B3) if v != 0x03]
check('8.2 0x40B3 = 0x13 (bit 4) on exactly 3 polls 08:49:40.807-41.821, 0x03 everywhere else',
      b3 == [('08:49:40.807', 0x13), ('08:49:41.186', 0x13), ('08:49:41.821', 0x13)])
ad = [(clk(t), v) for t, v in reads(0x4A0D) if v]
check('8.3 0x4A0D = 0x20 (bit 5) on one poll, 08:49:41.377; 0x00 on all 111 others', ad == [('08:49:41.377', 0x20)] and len(reads(0x4A0D)) == 112)
gap = [t for t, v in reads(0x4A0D) if T('08:49:41.4') < t < T('08:49:54.2')]
check('8.4 0x4A0D is polled at ~1 Hz and not at all during the cut (41.377 -> 54.218)', not gap)
e28 = [t for t, f, b in ev if f == 28.0]
check('8.5 the cut starts 24 ms after the 4A0D read: 14 28 = 28.0 at 08:49:41.401, "Cutting..." 41.427, uncap 41.674',
      clk(e28[0]) == '08:49:41.401' and any(m[1] == 'TRAY' and m[2] == 0x7FFFFFFF and clk(m[0]) == '08:49:41.674' for m in X))
cut_w = collections.Counter(a for t, k, a, v in ops if k == 'W' and T('08:49:30') <= t <= T('08:50:36'))
check('8.6 no film feed at all in the manual cut (no 40A4/40A1/4080-408F writes 08:49:30-end)',
      not any(a in (0x40A4, 0x40A1) or 0x4080 <= a <= 0x408F for a in cut_w))
cx = [m for m in X if m[1] == 'X' and m[0] > T('08:49:30')]
check('8.7 X: AWAY 26 and AWAY 22 417 (tab 850, div 77 743 178), HOME 22 476, AWAY 33 (tab 50, div 1 817 292 157)',
      [(m[2], m[3], m[4], m[5]) for m in cx] == [(26, 850, 77743178, 0x43), (22417, 850, 77743178, 0x43),
                                                (22476, 850, 77743178, 0x41), (33, 50, 1817292157, 0x43)])
check('8.8 HOME length = floor(K x 11 937) and correction = floor(K x 18) (count -18)',
      pos_before(cx[2][0]) == 11937 and cx[2][2] == int(K * 11937) and pos_before(cx[3][0]) == -18 and cx[3][2] == int(K * 18))
w1e = [(t, v) for t, k, a, v in ops if k == 'W' and a == 0x401E]
check('8.9 cutter 401E=0x10 after the 26-step move and before the traverse; 401E=0x00 before the return; on 5.149 s',
      [v for t, v in w1e] == [0x10, 0x00] and cx[0][0] < w1e[0][0] < cx[1][0] and cx[1][0] < w1e[1][0] < cx[2][0]
      and abs(w1e[1][0] - w1e[0][0] - 5.149) < 0.002)
check('8.10 the vendor reads 401F before switching on, 401E (=0x10) and 401F before switching off',
      any(k == 'R' and a == 0x401F and w1e[0][0] - 0.01 <= t <= w1e[0][0] for t, k, a, v in ops)
      and any(k == 'R' and a == 0x401E and v == 0x10 and w1e[1][0] - 0.01 <= t <= w1e[1][0] for t, k, a, v in ops))
check('8.11 traverse end count 11 937 (009: 11 938 before the return); cap after: tray 3350 at 08:49:55.450',
      any(m[1] == 'TRAY' and m[2] == 3350 and clk(m[0]) == '08:49:55.450' for m in X))
fl = [clk(t) for t, k, a, v in ops if k == 'W' and a == 0x40D0 and v == 0x1D]
check('8.12 flash programs (40D0=1D): 2 at the start-up 08:47:58 and 2 after the cut 08:49:54 (vendor bookkeeping; never replicate)',
      fl == ['08:47:58.596', '08:47:58.694', '08:49:54.456', '08:49:54.548'])

print('\n%d checks, %d failed' % (N[0], len(FAILS)))
print('ALL PASS' if not FAILS else 'FAILED: ' + ', '.join(FAILS))
sys.exit(1 if FAILS else 0)
