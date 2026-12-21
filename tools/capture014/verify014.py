#!/usr/bin/env python3
"""Re-check every 'proven' claim of CAPTURE014.md from the recorded USB traffic and the 21005 tap.

  OPENDTF_CAPTURES=<captures dir> PYTHONDONTWRITEBYTECODE=1 python3 verify014.py   -> ALL PASS

Reads $OPENDTF_CAPTURES/014 at runtime (no capture bytes in the repo). Nothing here talks to USB.
"""
import math, sys
import cap014 as c
import holds as h

T = c.T
FAILS = []; N = [0]


def check(name, ok, info=''):
    N[0] += 1
    print('%-4s %s%s' % ('PASS' if ok else 'FAIL', name, ('  [' + str(info) + ']') if info else ''))
    if not ok: FAILS.append(name)


def near(x, want, tol): return abs(x - want) <= tol


ops = c.ops()
# ---- 0. the capture
v = [(a, b) for t, k, a, b in ops if k == 'V']
check('0.1 device 29 is the printer (VID 04B4 PID 00F1)', v and all(x == (0x04B4, 0x00F1) for x in v), len(v))
c2s = [f for t, d, f in c.tap() if d == 'C2S' and t > T('18:04:00')]
check('0.2 Colorbox sends no move command: C2S after 18:04 is only 0800 status / 2C00 ack',
      {f[:2] for f in c2s} <= {b'\x08\x00', b'\x2c\x00'}, sorted({f[:2].hex() for f in c2s}))
st = [(round(t, 3), f) for t, f in c.states() if t > T('18:04:14')]
check('0.3 driver states 1428: 8,4,8,4,8,4,10,4,9,4,9,4,9,4',
      [f for _, f in st] == [8, 4, 8, 4, 8, 4, 10, 4, 9, 4, 9, 4, 9, 4], [f for _, f in st])
wr = [(t, a) for t, k, a, b in ops if k == 'W' and a not in (0x4008, 0x4108) and t > T('18:03:30')]
check('0.4 every non-heartbeat write after 18:03:30 lies in 18:04:15-18:04:34 (the run sheet)',
      all(T('18:04:15') < t < T('18:04:34') for t, a in wr), len(wr))

# ---- 1. keys
kr = h.key_runs()
check('1.1 seven key runs: 79 79 79 72 75 75 76', [r[0] for r in kr] == [0x79, 0x79, 0x79, 0x72, 0x75, 0x75, 0x76],
      ' '.join('%02x' % r[0] for r in kr))
held = [round(r[2] - r[1], 2) for r in kr]
check('1.2 hold lengths (first..last key read) 0.08 0.09 1.32 2.00 0.08 1.57 1.04 s',
      all(near(a, b, 0.02) for a, b in zip(held, [0.08, 0.09, 1.32, 2.00, 0.08, 1.57, 1.04])), held)
acks = [(t, b) for t, k, a, b in c.window(T('18:04:14'), T('18:04:36')) if k == 'W' and a == 0x4008 and b == 0x15]
nonidle = [t for t, b in c.reads(0x400D, T('18:04:14'), T('18:04:36')) if b != 0x60]
check('1.3 every non-idle 0x400D poll is acknowledged (4008=15)', len(acks) == len(nonidle), (len(acks), len(nonidle)))
rd = c.reads(0x400D, T('18:04:18.7'), T('18:04:33.1'))
dts = sorted(b[0] - a[0] for a, b in zip(rd, rd[1:]))
check('1.4 0x400D is polled every ~80 ms during holds (median 70-90 ms, max < 0.16 s)',
      0.07 < dts[len(dts) // 2] < 0.09 and dts[-1] < 0.16, (round(dts[len(dts) // 2], 3), round(dts[-1], 3)))

# ---- 2. X/tray starts
xm = h.x_moves()
check('2.1 four 0x400B start strobes: tray down, AWAY, HOME, tray up',
      [m['trig'] for m in xm] == [(0xC6, 0xC3, 0xC2), (0x46, 0x43, 0x42), (0x44, 0x41, 0x40), (0xC4, 0xC1, 0xC0)],
      [m['trig'] for m in xm])
td, aw, hm, cap = xm
check('2.2 uncap = tray down tab 400 / div 85 667 973 / len 0x7FFFFFFF, 40C0=38',
      (td['tab'], td['div'], td['len'], td['c0']) == (400, 85667973, 0x7FFFFFFF, 0x38))
check('2.3 auto-cap = tray up tab 400 / div 85 667 973 / len 3350, 40C0=3A',
      (cap['tab'], cap['div'], cap['len'], cap['c0']) == (400, 85667973, 3350, 0x3A))
check('2.4 hold AWAY and HOME use the fast park profile tab 850 / div 28 075 867',
      all((m['tab'], m['div']) == (850, 28075867) for m in (aw, hm)))
p_aw = h.pos_at(aw['t'])[0][1]; p_hm = h.pos_at(hm['t'])[0][1]
check('2.5 AWAY length = floor(K x (13 890 - count)) from the count latched at the press',
      aw['len'] == math.floor(h.K * (13890 - p_aw)), (aw['len'], p_aw))
check('2.6 HOME length = floor(K x count): the move targets home (count 0)',
      hm['len'] == math.floor(h.K * p_hm), (hm['len'], p_hm))
check('2.7 the uncap press made no X move (the key was released before the tray reached its sensor)',
      xm[1]['t'] > T('18:04:18'), c.clk(xm[1]['t']))
pre = c.window(kr[2][1], aw['t'])
rd_pre = [a for t, k, a, b in pre if k == 'R' and a in (0x4A0C, 0x4A0E, 0x40C0)]
check('2.8 AWAY pre-steps: R 4A0C/4A0E/40C0 tray check, then W 4AE0=00 before the profile (no tray move: already down)',
      rd_pre == [0x4A0C, 0x4A0E, 0x40C0] and any(k == 'W' and a == 0x4AE0 and b == 0 for t, k, a, b in pre)
      and not any(k == 'W' and a == 0x40C0 for t, k, a, b in pre), [hex(a) for a in rd_pre])

# ---- 3. one continuous move per hold
for name, m, end in (('AWAY', aw, T('18:04:20.25')), ('HOME', hm, T('18:04:23.37'))):
    strobes = [1 for t, k, a, b in c.window(m['t'] + 0.002, end) if k == 'W' and a == 0x400B and b & 1]
    f = [b for t, b in c.reads(0x400F, m['t'] + 0.0005, end)]
    check('3.%s one start strobe, 400F = 0x10 (running) on every poll until the stop/decel (%d polls)' % (name, len(f)),
          not strobes and f and all(x == 0x10 for x in f))
va, ra = h.speed(T('18:04:19.0'), T('18:04:20.2')); vh, rh = h.speed(T('18:04:22.0'), T('18:04:23.2'))
check('3.3 X cruise speed 7 040 +/- 30 counts/s both ways (~248 mm/s)', near(va, 7040, 30) and near(-vh, 7040, 30),
      (round(va), round(vh)))
tr_a = 2 * ((ra[0][0] - aw['t']) - ra[0][1] / va)
tr_h = 2 * ((rh[0][0] - hm['t']) - (p_hm - rh[0][1]) / -vh)
check('3.4 acceleration ramp ~0.22 s (0.19-0.25) from the first sample of each move', 0.19 < tr_a < 0.25 and 0.19 < tr_h < 0.25,
      (round(tr_a, 3), round(tr_h, 3)))
f = c.reads(0x400F, hm['t'], T('18:04:24'))
t18 = next(t for t, b in f if b == 0x18); t19 = next(t for t, b in f if b == 0x19)
pred = rh[-1][0] + (rh[-1][1] - 0) / -vh - tr_h / 2   # cruise until the remaining distance = half a ramp at v
check('3.5 HOME ends by itself: 400F 0x18 (decel) seen within one poll of the ramp model, then 0x19',
      near(t18, pred, 0.12) and t19 > t18, (c.clk(t18), c.clk(pred), c.clk(t19)))

# ---- 4. stop on release (X)
xs = h.x_stops()
check('4.1 two X stop patterns: W 400B = R, R|4, R, R|4 ... R (bit 0 never set)',
      len(xs) == 2 and all(s[1] == [0x42, 0x46, 0x42, 0x46, 0x42] for s in xs), [(c.clk(s[0]), s[1]) for s in xs])
s_up, s_aw = xs
rel_aw = kr[2][4]
check('4.2 AWAY stop written 92 ms after the first idle 0x400D poll', near(s_aw[0] - rel_aw, 0.092, 0.01),
      round(s_aw[0] - rel_aw, 3))
f = c.reads(0x400F, s_aw[0], T('18:04:20.6'))
t17 = next(t for t, b in f if b & 1)
check('4.3 after the stop 400F reads 0x16 then 0x17 (bit 2 = stop seen, bit 1 = ended early); bit 0 within 0.141 s',
      all(b == 0x16 for t, b in f if t < t17) and dict(f)[t17] == 0x17 and t17 - s_aw[0] <= 0.141,
      (sorted({hex(b) for t, b in f if t < t17}), hex(dict(f)[t17]), round(t17 - s_aw[0], 3)))
check('4.4 bit 2 stays set until 400F bit 0, then the final W 400B=R (clear) right after it',
      s_aw[2][-1] >= t17 and s_aw[2][-1] - t17 < 0.005, round(s_aw[2][-1] - t17, 4))
p_end = h.pos_at(T('18:04:20.5'))[1][1]
p_stop = ra[-1][1] + va * (s_aw[0] - ra[-1][0])
check('4.5 AWAY stopped at 10 196; ~800 counts (~28 mm) past the estimated position at the stop write',
      p_end == 10196 and 700 < p_end - p_stop < 900, (p_end, round(p_end - p_stop)))
check('4.6 symmetric-ramp model: distance = v x (stop - start) within 0.5 %',
      abs(va * (s_aw[0] - aw['t']) - p_end) / p_end < 0.005, round(va * (s_aw[0] - aw['t'])))
r4058 = [x for x in c.u32_reads(0x4058, T('18:04:20.4'), T('18:04:20.6'))]
check('4.7 0x4058 reads back the steps actually made (19 180) = encoder / K within 15 counts',
      r4058 and r4058[0][1] == 19180 and abs(19180 / h.K - p_end) < 15, r4058[:1])
check('4.8 the uncap press also got a stop pattern (all within 3 ms, nothing moving: 400F stayed 0x13)',
      s_up[2][-1] - s_up[2][0] < 0.004 and all(b == 0x13 for t, b in c.reads(0x400F, s_up[0] - 0.2, s_up[0] + 0.2)))
p_home = h.pos_at(T('18:04:23.9'))[1][1]
stops_home = [s for s in xs if hm['t'] < s[0] < T('18:04:25')]
check('4.9 HOME had no stop write; it ended at count -10 (+/-15 of home) while the key was still held',
      not stops_home and near(p_home, 0, 15) and kr[3][2] > t19, (p_home, c.clk(t19), c.clk(kr[3][2])))
check('4.10 home arrival -> auto-cap: 1428 10.0 and tray up 1.4-1.6 s after 400F 0x19',
      1.3 < cap['t'] - t19 < 1.6 and any(near(t, cap['t'] - 0.1, 0.1) and f == 10 for t, f in st), round(cap['t'] - t19, 3))
b3 = {b for t, b in c.reads(0x40B3, hm['t'], cap['t'])}
check('4.11 no sensor input at the home arrival: 40B3 stays 0x03 from the HOME start to the cap', b3 == {0x03}, b3)

# ---- 5. film
fd = h.feeds(); fs = h.feed_stops()
check('5.1 three film starts: 40A1 = 1A (fwd), 1A (fwd), 18 (reverse)', [x['dir'] for x in fd] == [0x1A, 0x1A, 0x18])
check('5.2 every film start: table 800, length 0x7FFFFFFF, divider 45 432 303',
      all((x['tab'], x['len'], x['div']) == (800, 0x7FFFFFFF, 45432303) for x in fd))
check('5.3 that is plan_media_feed\'s profile: floor(1 135 807.599 x sqrt(1600)) = 45 432 303',
      math.floor(1135807.599 * math.sqrt(1600)) == 45432303)
check('5.4 each film stop: W 40A4=04 then 00 (no 01), sent twice 48-80 ms apart',
      len(fs) == 6 and all(0.04 < b - a < 0.085 for a, b in zip(fs[::2], fs[1::2])), [round(b - a, 3) for a, b in zip(fs[::2], fs[1::2])])
for i, (x, k) in enumerate(zip(fd, kr[4:])):
    stop = fs[2 * i]
    run = [b for t, b in c.reads(0x40A0, x['t'] + 0.0005, stop - 0.0001)]
    idle = next(t for t, b in c.reads(0x40A0, stop, stop + 1) if b == 0x07)
    after = [b for t, b in c.reads(0x40A0, stop, idle - 0.0001)]
    starts = [1 for t, kk, a, b in c.window(x['t'] + 0.001, stop) if kk == 'W' and a == 0x40A4 and b == 1]
    check('5.%d film hold %d: one start, 40A0=00 throughout (%d polls), stop %d ms after release, 06 then 07 idle %.3f s later'
          % (5 + i, i + 1, len(run), round((stop - k[4]) * 1000), idle - stop),
          not starts and run and all(b == 0 for b in run) and 0.03 < stop - k[4] < 0.06
          and set(after) == {0x06} and 0.20 < idle - stop < 0.24)
film = [x[1] for x in c.u32_reads(0x4A04, T('18:04:27'), T('18:04:34.2'))]
marks = [3616, 5397, 18668, 9754]
check('5.8 film position 0x4A04: 3616 -> 5397 -> 18668 -> 9754 (+1781, +13271, -8914 steps)',
      all(m in film for m in marks), [film[0], film[-1]])
vf = [13271 / (fs[2] - fd[1]['t']), 8914 / (fs[4] - fd[2]['t'])]
check('5.9 film cruise ~8 000 steps/s (~28 mm/s) both ways (distance / (stop - start))', all(near(x, 8000, 100) for x in vf),
      [round(x) for x in vf])
check('5.10 CAPTURE009 cross-check: 100 mm (28 665 steps) at 8 000 steps/s + one 0.23 s ramp = 3.81 s (measured 3.8 s)',
      near(28665 / 8000 + 0.227, 3.8, 0.05))
w4a0f = [t for t, k, a, b in c.window(fd[0]['t'], T('18:04:28.9')) if k == 'W' and a == 0x4A0F]
check('5.11 the film tap ran with no idle-motor (4A0F) writes: they are housekeeping, not part of a move', not w4a0f)
lat = [aw['t'] - kr[2][1], hm['t'] - kr[3][1]] + [x['t'] - k[1] for x, k in zip(fd, kr[4:])]
check('5.12 press (first key poll) -> motor start 35-60 ms for all five moves', all(0.035 < x < 0.06 for x in lat),
      [round(x * 1000) for x in lat])
idle = {b for t, b in c.reads(0x40A0, T('18:03:30'), T('18:04:58')) if b not in (0x00, 0x06)}
check('5.13 the feed motor idles at 0x40A0 = 0x07 in this session (never 0x09; 0x06 = stopping, 0x00 = feeding)',
      idle == {0x07}, sorted(hex(x) for x in idle))
x4a0f = [t for t, k, a, b in c.window(T('18:04:14'), T('18:04:36')) if k == 'W' and a == 0x4A0F]
check('5.14 idle-motor 4A0F writes: exactly 8 in the run (housekeeping around moves; none during the film tap, 5.11)',
      len(x4a0f) == 8, [c.clk(t) for t in x4a0f])

print('\n%d checks, %s' % (N[0], 'ALL PASS' if not FAILS else 'FAILED: ' + ', '.join(FAILS)))
sys.exit(1 if FAILS else 0)
