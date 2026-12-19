#!/usr/bin/env python3
"""Re-checks every claim marked *proven* in CAPTURE006.md against captures 006 and 005.
PYTHONDONTWRITEBYTECODE=1 python3 verify006.py   -> one line per check, then ALL PASS / N FAILED.
Capture paths: OPENDTF_PCAP (006), OPENDTF_PCAP005 (005). Nothing here talks to USB."""
import sys, os, struct, math, datetime, bisect, collections
sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import ops as O
from ops import all_ops, ops005, T, clk, find_dev, PCAP
from cleans import extract
from motor_cmds import triggers
from panel import lines as panel_lines

K = 1.8829
fails = []
def check(name, cond, info=''):
    print(('PASS ' if cond else 'FAIL ') + name + (f'   [{info}]' if info else ''))
    if not cond: fails.append(name)

o6 = all_ops(); o5 = ops005()
t6 = o6[0][0]; t5 = o5[0][0]
INF = 0x7FFFFFFF

# ---------------------------------------------------------------- 0. capture basics
check('printer is device 7 (VID 04b4 PID 00f1 descriptor)', find_dev(PCAP) == 7)
check('first 006 register op at 18:52:10.001', abs(t6 - T('18:52:10.001')) < 0.002, clk(t6))
check('no EP 0x01 data anywhere in 006', not any(k == 'D' for _, k, _, _ in o6))
pl = list(panel_lines())
ctab = [t for t, ln, s in pl if ln == 0 and s.strip() == 'Clean...']
tap_0c = [T('18:52:50.330'), T('18:53:31.775'), T('18:54:10.231')]
starts = [min(ctab, key=lambda c: abs(c - x)) for x in tap_0c]
check('pcap and tap clocks agree (panel "Clean..." within 0.1 s of each tap op 0C)',
      all(abs(a - b) < 0.1 for a, b in zip(starts, tap_0c)), ', '.join(f'{a - b:+.3f}' for a, b in zip(starts, tap_0c)))

# ---------------------------------------------------------------- 1. start-up
def win(o, lo, hi): return [x for x in o if lo <= x[0] <= hi]
su6 = win(o6, t6, t6 + 13.0); su5 = win(o5, t5, t5 + 14.0)
m6 = [m for m in triggers(win(o6, t6 - 1, t6 + 40)) if m['t'] <= t6 + 13.0]
m5 = [m for m in triggers(win(o5, t5 - 1, t5 + 20)) if m['t'] <= t5 + 14.0]
for lab, ms, t0 in (('006', m6, t6), ('005', m5, t5)):
    kinds = [(bool(m['cmd'] & 0x80), m['c0'], m['len'], m['st']) for m in ms]
    check(f'{lab} start-up: exactly 2 motor triggers, tray DOWN to sensor then tray UP 3350, no X move',
          kinds == [(True, 0x38, INF, 0x13), (True, 0x3a, 3350, 0x19)],
          ' '.join(f"{'tray' if k[0] else 'X'} {k[1]:#x} {k[2]} end {k[3]:#x} @+{m['t'] - t0:.2f}s" for k, m in zip(kinds, ms)))
check('006 start-up: tray down at +3.38 s, cap trigger at +11.47 s, cap done (400F=19) at +12.80 s',
      abs(m6[0]['t'] - t6 - 3.379) < 0.01 and abs(m6[1]['t'] - t6 - 11.473) < 0.01 and abs(m6[1]['t'] + m6[1]['done'] - t6 - 12.797) < 0.02)
check('005 start-up: cap trigger at +12.55 s (outside the 11.97 s replay window)', abs(m5[1]['t'] - t5 - 12.548) < 0.01)
check('006 start-up: 401E never written (no pump), only read', not any(k == 'W' and a in (0x401e, 0x401f) for _, k, a, _ in su6)
      and any(k == 'R' and a == 0x401e for _, k, a, _ in su6))
check('006 start-up: no flash command (40D0) and no 0x5000 traffic',
      not any(a == 0x40d0 and k == 'W' for _, k, a, _ in su6) and not any(a >= 0x5000 for _, k, a, _ in su6 if k != 'D'))
hb = lambda s: [(k, a, v) for _, k, a, v in s if 0x41c0 <= a <= 0x41c3 and k in 'WR']
h6, h5 = hb(su6), hb(su5)
check('head-board upload (0x41C0-3) identical in 005 and 006, writes AND read replies',
      h6 == h5 and len(h6) == 78056, f'{len(h6)} ops, {sum(1 for x in h6 if x[0] == "W")} writes')
check('head-board segments 41C3 = 01, 02, 04, 08', [v for k, a, v in h6 if k == 'W' and a == 0x41c3] == [1, 2, 4, 8])
w5_flash = [(t - t5, v) for t, k, a, v in o5 if k == 'W' and a == 0x40d0 and t - t5 <= 11.97]
n5k = sum(1 for t, k, a, v in o5 if k == 'W' and 0x5000 <= a <= 0x5fff and t - t5 <= 11.97)
check('005 replay window 0-11.97 s CONTAINS flash programs: 2x 40D0=1D, 8192 writes to 0x5000-0x5FFF',
      [v for _, v in w5_flash].count(0x1d) == 2 and n5k == 8192,
      f"40D0 cmds {len(w5_flash)} ({[v for _, v in w5_flash].count(0x1d)} program) at +{w5_flash[0][0]:.2f}..+{w5_flash[-1][0]:.2f} s; {n5k} window writes")
IGN = {0x400b, 0x410b, 0x4108, 0x4008} | set(range(0x40d0, 0x40d7))
def setup_writes(s):
    return [(a, v) for _, k, a, v in s if k == 'W' and a not in IGN and not (0x41c0 <= a <= 0x41c3) and a < 0x5000]
check('start-up writes identical 005 vs 006 apart from 400B/410B read-modify-write values, 4008/4108 and flash',
      setup_writes(su6) == setup_writes(su5), f'{len(setup_writes(su6))} writes')
w416 = [v for _, k, a, v in su6 if k == 'W' and 0x416c <= a <= 0x416f]
check('416C-416F = 7b 02 12 00 (both captures)', w416 == [0x7b, 2, 0x12, 0] and
      [v for _, k, a, v in su5 if k == 'W' and 0x416c <= a <= 0x416f] == w416)
def hold(s):
    wt = [t for t, k, a, v in s if k == 'W' and a == 0x4008 and v == 0x10]
    w11 = [t for t, k, a, v in s if k == 'W' and a == 0x4008 and v == 0x11 and t > wt[-1]][0]
    r = [v for t, k, a, v in s if k == 'R' and a == 0x4008 and wt[-1] < t < w11]
    return w11 - wt[-1], r
for lab, s_ in (('006', su6), ('005', su5)):
    d, r = hold(s_)
    check(f'{lab} handshake: 4008 held at 0x10 for 2.16 s (host-timed: the board still reads 0x10, then the HOST writes 0x11)',
          abs(d - 2.16) < 0.01 and r and all(v == 0x10 for v in r), f'{d:.3f} s, reads {r}')

ACT = {0x400b, 0x40c0, 0x401e, 0x401f, 0x40a4} | set(range(0x4050, 0x4060)) | set(range(0x4080, 0x4090)) | set(range(0x40d0, 0x40d7))
for lab, o_, t0 in (('006', o6, t6), ('005', o5, t5)):
    segs = [(t0, t0 + 3.30), (t0 + 4.95, t0 + 10.50)]
    inside = [x for x in o_ if any(a <= x[0] < b for a, b in segs)]
    badw = sorted({'%04x' % a for _, k, a, v in inside if k == 'W' and (a in ACT or a >= 0x5000)})
    nhb = sum(1 for _, k, a, _ in inside if 0x41c0 <= a <= 0x41c3 and k in 'WR')
    gap = [x for x in o_ if t0 + 3.30 <= x[0] < t0 + 4.95 and x[1] == 'W' and x[2] in ACT]
    check(f'{lab}: fixed segments +0..3.30 s and +4.95..10.50 s contain no actuator/flash writes and the whole head-board upload; '
          f'the only actuator in between is the tray-down trigger',
          not badw and nhb == 78056 and all(a in (0x400b, 0x40c0) or 0x4050 <= a <= 0x405f for _, _, a, _ in gap) and gap,
          f'{len(inside)} ops, forbidden writes: {badw or "none"}')

# ---------------------------------------------------------------- 2. load ink
li = extract('loadink-006')
check('load ink: exactly one pump interval, 5.15-5.25 s', len(li['pumps']) == 1 and 5.15 < li['pumps'][0][1] - li['pumps'][0][0] < 5.25,
      f"{li['pumps'][0][1] - li['pumps'][0][0]:.3f} s")
check('load ink: no motor trigger, no 410B=DE, no 41C0 traffic', not li['motors'] and not li['de']
      and not any(0x41c0 <= a <= 0x41c3 for _, k, a, _ in li['ops']))
check('load ink: tray stays capped (last tray move before it = UP 3350, next = clean 1 tray DOWN after R 4A0C=02)',
      m6[1]['len'] == 3350 and extract('clean1-006')['regs'][0x4a0c][0x02] >= 1)
check('load ink: idle motor stopped during the pump and restored after (4A0F 00 -> 20)',
      [v for _, a, v in li['idle'] if a == 0x4a0f] == [0x00, 0x20])
check('load ink: carriage at count 2 throughout', set(p for _, p in li['pos']) == {2})
check('load ink: one flash program pair', sum(1 for _, k, a, v in li['ops'] if k == 'W' and a == 0x40d0 and v == 0x1d) == 2)

# ---------------------------------------------------------------- 3. cleans
CL = ['clean1-006', 'clean2-006', 'clean3-006', 'clean-005']
E = {n: extract(n) for n in CL}
for n, e in E.items():
    p = [b - a for a, b in e['pumps']]
    check(f'{n}: 4 pump intervals 0.32-0.35 / 4.00-4.11 / 8.03-8.08 / 6.03-6.12 s', len(p) == 4 and 0.32 < p[0] < 0.35 and
          4.0 < p[1] < 4.11 and 8.03 < p[2] < 8.08 and 6.03 < p[3] < 6.12, ' / '.join(f'{x:.3f}' for x in p))
    tr = [(d['dir'], d['len']) for d in e['trays']]
    check(f'{n}: tray DOWN-sensor, UP 1550, DOWN-sensor, UP 2000, DOWN 1999, UP 3349',
          tr == [('DOWN', INF), ('UP', 1550), ('DOWN', INF), ('UP', 2000), ('DOWN', 1999), ('UP', 3349)])
    xs = e['xs']
    check(f'{n}: X AWAY 2935 then AWAY 3470 (fixed lengths, tab 400 div 85667973)',
          [(x['dir'], x['len'], x['tab'], x['div']) for x in xs[:2]] == [('AWAY', 2935, 400, 85667973), ('AWAY', 3470, 400, 85667973)],
          f"from count {xs[0]['pos0']}")
    ret = xs[2]
    check(f'{n}: return HOME length = floor(K x POS read before) (target 0)', ret['dir'] == 'HOME' and ret['len'] == math.floor(K * ret['pos0']),
          f"POS {ret['pos0']} -> {ret['len']}")
    settled = [pp for tt, pp in e['pos'] if ret['t'] + ret['done'] <= tt and (len(xs) < 4 or tt <= xs[3]['t'])][-1]
    if len(xs) == 4:
        c = xs[3]
        check(f'{n}: correction AWAY floor(K x -POS) with slow profile tab 50 div 1817292157 because POS {settled} <= -10',
              settled <= -10 and c['len'] == math.floor(K * -settled) and c['tab'] == 50 and c['div'] == 1817292157,
              f"len {c['len']}, ends at {c['pos_settled']}")
    else:
        check(f'{n}: no correction move because POS {settled} > -10', settled > -10 and len(xs) == 3)
    w = e['trays'][1]; x0 = xs[0]
    check(f'{n}: wipe raise (UP 1550) happens with the carriage at the wipe start (1554..1579)', 1550 <= (x0['pos_settled'] or 0) <= 1580,
          f"count {x0['pos_settled']}")
    check(f'{n}: 410B=DE for 8.03-8.07 s inside the 2000 pump', len(e['de']) == 1 and 8.03 < e['de'][0][1] - e['de'][0][0] < 8.07
          and e['pumps'][2][0] <= e['de'][0][0] and e['de'][0][1] <= e['pumps'][2][1] + 0.002)
    vals = collections.OrderedDict()
    for t, k, a, v in e['ops']:
        if k == 'W' and (0x4120 <= a <= 0x4137 or 0x4150 <= a <= 0x4161) and e['de'][0][0] - 0.05 < t < e['de'][0][0]:
            vals[a] = v
    if n == 'clean1-006': ref = vals
    check(f'{n}: MIC constants (412C=0x0019FFCE, 4128=0x7F28, 4120.., 4150..) identical to clean 1',
          vals == ref and struct.unpack('<I', bytes(vals[0x412c + i] for i in range(4)))[0] == 0x0019FFCE
          and struct.unpack('<I', bytes(vals[0x4128 + i] for i in range(4)))[0] == 0x7F28)
    dv = [v for t, k, a, v in e['ops'] if k == 'R' and a == 0x410f and e['de'][0][0] < t < e['de'][0][1]]
    check(f'{n}: during 410B=DE, 410F bit 0 reads 0 and no fire enable (400A/40E0) is written',
          dv and all(not v & 1 for v in dv) and not any(k == 'W' and a in (0x400a, 0x40e0) for _, k, a, _ in e['ops']),
          f'{len(dv)} reads: ' + ','.join(sorted({'%02x' % v for v in dv})))
    check(f'{n}: idle motor stopped (4A0F=00) at the start and restored (4A0F=20) at the end',
          [v for _, a, v in e['idle'] if a == 0x4a0f] == [0x00, 0x20])
    check(f'{n}: no 41C0 head-board traffic, no EP 0x01 data', not any(0x41c0 <= a <= 0x41c3 for _, k, a, _ in e['ops']) and
          not any(k == 'D' for _, k, _, _ in e['ops']))
    check(f'{n}: exactly one flash program pair (2x 40D0=1D)', sum(1 for _, k, a, v in e['ops'] if k == 'W' and a == 0x40d0 and v == 0x1d) == 2)
    ends = [d['end'] for d in e['trays']]
    check(f'{n}: DOWN-to-sensor moves end 0x13; UP moves end 0x19', ends[0] == ends[2] == 0x13 and ends[1] == ends[3] == ends[5] == 0x19)
    fin = e['trays'][-1]['h']
    check(f'{n}: final tray height 3349/3350 (capped); 1999 lower ended {ends[4]:#x}', fin in (3349, 3350))
    tot = sum(b - a for a, b in e['pumps'])
    check(f'{n}: total pump time < 20 s', tot < 20, f'{tot:.3f} s')

# ---------------------------------------------------------------- 4. interlocks over every motor move in 006 and the 005 clean
def interlocks(ops_, lo, hi, lab):
    ms = triggers(win(ops_, lo - 1, hi))
    posr = []; acc = {}
    for t, k, a, v in win(ops_, lo - 1, hi):
        if k == 'R' and 0x417c <= a <= 0x417f:
            acc[a - 0x417c] = v
            if a == 0x417f: posr.append((t, struct.unpack('<i', bytes(acc.get(i, 0) for i in range(4)))[0]))
    pt = [t for t, _ in posr]
    def pos_at(t):
        # first POS read AFTER the tray trigger: tray moves never change X, and the vendor's last read
        # before the trigger is sometimes an in-flight value from the preceding X move
        i = bisect.bisect(pt, t); return posr[i][1] if i < len(posr) else None
    h = None; bad = []; nx = nt = 0
    busy = []
    for m in ms:
        if not (lo <= m['t'] <= hi): 
            if m['cmd'] & 0x80: h = 0 if m['c0'] == 0x38 and m['st'] == 0x13 else (3350 if m['c0'] == 0x3a else None)
            continue
        busy.append((m['t'], m['t'] + (m['done'] or 0)))
        if m['cmd'] & 0x80:
            if m['c0'] == 0x3a:
                nt += 1; p = pos_at(m['t'])
                if h is None or h > 1: bad.append(f'tray up from height {h} @{clk(m["t"])}')
                if not (abs(p) <= 11 or (m['len'] == 1550 and 1550 <= p <= 1580)): bad.append(f'tray up at count {p} @{clk(m["t"])}')
                h = (h or 0) + m['len']
            else:
                h = 0 if m['st'] == 0x13 else h - m['len']
        else:
            nx += 1
            if not (h == 0 or (h == 1550 and m['len'] == 3470)): bad.append(f'X move with tray at {h} @{clk(m["t"])}')
    return bad, nx, nt, busy
for lab, o_, lo, hi in (('006 whole capture', o6, t6, o6[-1][0]), ('005 clean', o5, T('13:35:46.7'), T('13:36:25'))):
    bad, nx, nt, busy = interlocks(o_, lo, hi, lab)
    check(f'{lab}: every X move with tray at sensor (or 1550 for the 3470 sweep); every tray-up from height 0/1 with |count|<=11 '
          f'(or at the wipe start for 1550)', not bad, f'{nx} X moves, {nt} tray-ups' + ('; ' + '; '.join(bad) if bad else ''))
    pumps = []; on = None
    for t, k, a, v in win(o_, lo, hi):
        if k == 'W' and a == 0x401e:
            if v & 2 and on is None: on = t
            elif not v & 2 and on is not None: pumps.append((on, t)); on = None
    ov = [(clk(a), clk(c)) for a, b in pumps for c, d in busy if a < d and c < b]
    check(f'{lab}: pump never on while a motor move is running; every pump-on has an off', not ov and on is None,
          f'{len(pumps)} pump intervals, max {max(b - a for a, b in pumps):.3f} s')
pos6 = []; acc = {}
for t, k, a, v in o6:
    if k == 'R' and 0x417c <= a <= 0x417f:
        acc[a - 0x417c] = v
        if a == 0x417f: pos6.append((t, struct.unpack('<i', bytes(acc.get(i, 0) for i in range(4)))[0]))
check('006 carriage range -18 .. 3413 counts', min(p for _, p in pos6) == -18 and max(p for _, p in pos6) == 3413, f'{len(pos6)} POS reads')
fl = [(t, v) for t, k, a, v in o6 if k == 'W' and a == 0x40d0]
check('006 flash: 8 programs (40D0=1D) in 4 pairs (load ink + 3 cleans), 40 reads (40D0=01), 32768 window writes',
      sum(1 for _, v in fl if v == 0x1d) == 8 and sum(1 for _, v in fl if v == 1) == 40 and
      sum(1 for t, k, a, v in o6 if k == 'W' and 0x5000 <= a <= 0x5fff) == 32768)

# ---------------------------------------------------------------- 5. control channel 14 29 = carriage position in mm
pt = [t for t, _ in pos6]; n = ok = 0
for line in open(os.path.join(os.environ.get('OPENDTF_CAPTURES', 'captures-data'), '006/tap-21005/conn-1-20261218-185203.log')):
    p = line.split()
    if len(p) < 4 or p[1] != 'S2C': continue
    t = datetime.datetime.fromisoformat(p[0]).timestamp()
    if t > pos6[-1][0]: break                       # USB capture ended before the tap log
    for i in range(0, len(p[3]), 618):
        f = bytes.fromhex(p[3][i:i + 618])
        if f[0] == 0x14 and f[1] == 0x29:
            n += 1; c = struct.unpack('<f', f[5:9])[0] * 720 / 25.4
            j = bisect.bisect(pt, t)
            cand = [pp for tt, pp in pos6[max(0, j - 40):j + 40] if t - 1.2 <= tt <= t + 0.05]
            ok += any(abs(c - pp) < 0.01 for pp in cand)
check('tap S2C 14 29 f32 = latched 0x417C x 25.4/720 mm (carriage position)', n > 100 and ok == n, f'{ok}/{n}')

print('ALL PASS' if not fails else f'{len(fails)} FAILED')
sys.exit(1 if fails else 0)
