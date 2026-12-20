#!/usr/bin/env python3
"""Re-checks every claim marked *proven* in CAPTURE013.md (Power ink flushing). Analysis only: reads files, never USB.

  OPENDTF_CAPTURES=/path/to/captures PYTHONDONTWRITEBYTECODE=1 python3 -I verify013.py   -> ALL PASS
Checks marked [012] compare with capture 012's mid-job clean and are skipped when $OPENDTF_CAPTURES/012 is missing.
"""
import sys, os, collections
HERE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, HERE)
import maint13 as M
import cap011 as c
import passtab11 as P

FAILS = []; N = [0]


def check(name, cond, detail=''):
    N[0] += 1
    print(('PASS ' if cond else 'FAIL ') + name + (('  [' + str(detail) + ']') if detail != '' else ''))
    if not cond: FAILS.append(name)


ops = c.all_ops(); T = c.T
lo, hi = T(M.FLUSH[0]), T(M.FLUSH[1])
EV = M.events(); TP = c.tap()

# ---- 0. Identity / no printing -------------------------------------------------------------------------
V = [(a, v) for t, k, a, v in ops if k == 'V']
check('0.1 USB device 20 answers GET_DESCRIPTOR(device) with VID 04b4 / PID 00f1 (41 replies)',
      len(V) == 41 and set(V) == {(0x04B4, 0x00F1)}, len(V))
arms = [t for t, k, a, v in ops if k == 'W' and a == 0x410b and v in (0x11, 0x01)]
data = [t for t, k, a, v in ops if k == 'D']
j9100 = [f for f in os.listdir(os.path.join(c.CAP, 'tap-9100')) if f.endswith('.bin')] if os.path.isdir(os.path.join(c.CAP, 'tap-9100')) else []
check('0.2 no printing: no EP 0x01 data, no pass arm (410B=11/01), no 9100 job', not arms and not data and not j9100)

# ---- 1. What Colorbox sends ----------------------------------------------------------------------------
c2s = [(t, b) for t, d, b in TP if d == 'C2S']
cnt = collections.Counter(b[:2].hex() for t, b in c2s)
oc = [(c.clk(t), b) for t, b in c2s if b[:2] == b'\x0c\x01']
check('1.1 21005: the flush is one C2S frame 0C 01 at 12:30:21.005 (all bytes after the opcode zero; S2C answers 0C 00); '
      'every other C2S frame is 08 00 / 0D 00 / 2C 00 / 36 01 and payload-free',
      len(oc) == 1 and oc[0][0] == '12:30:21.005' and not any(oc[0][1][2:]) and set(cnt) == {'0800', '0d00', '2c00', '3601', '0c01'}
      and all(not any(b[2:]) for t, b in c2s)
      and any(d == 'S2C' and b[:2] == b'\x0c\x00' and abs(t - T('12:30:21.005')) < 0.01 for t, d, b in TP), dict(cnt))
st28 = [(c.clk(t), b[5:9].hex()) for t, d, b in TP if d == 'S2C' and b[:2] == b'\x14\x28' and lo <= t <= T('12:31:09.0')]
check('1.2 operation state 14 28 = 21.0 (cleaning, as CAPTURE006) from 12:30:21.050 to 12:31:08.981, one 10.0 (Move Tray) '
      'at 12:30:44.518; then 4.0 (Ready)', {v for t, v in st28} == {'0000a841', '00002041'}
      and [t for t, v in st28 if v == '00002041'] == ['12:30:44.518'] and st28[0][0] == '12:30:21.050', st28[:2])
pn = [(c.clk(t), ln, x) for t, ln, x in M.panel() if lo <= t <= hi]
pct = [x for t, ln, x in pn if ln == 1 and x.endswith('%')]
check('1.3 panel "Clean..." 0 % -> 100 % in 10 % steps (the normal clean uses 12.5 % steps: two more steps here)',
      ('12:30:21.076', 0, 'Clean...') in pn and pct == ['0.00%', '10.00%', '20.00%', '30.00%', '40.00%', '50.00%', '50.00%',
                                                       '60.00%', '70.00%', '80.00%', '90.00%', '100.00%'], pct)

# ---- 2. The USB sequence -------------------------------------------------------------------------------
sk = [e[1:] if e[1] in ('X', 'TRAY') else (e[1],) for e in EV]
exp = [('PUMP',), ('PUMP',), ('TRAY', 'down', 2147483647), ('X', 'AWAY', 2935, 400, 85667973), ('TRAY', 'up', 1550),
       ('X', 'AWAY', 3470, 400, 85667973), ('TRAY', 'down', 2147483647), ('X', 'HOME-WARD', 6426, 400, 85667973),
       ('PUMP',), ('TRAY', 'up', 2000), ('PUMP',), ('MIC',), ('TRAY', 'down', 1999), ('PUMP',), ('TRAY', 'up', 3349)]
check('2.1 sequence: capped pump, capped pump, uncap, wipe (2935 / tray 1550 / 3470), tray down, X home 6426, drain pump, '
      'tray 2000 + pump + head block, tray 1999, drain pump, cap 3349', sk == exp, sk)
pumps = [e[2] for e in EV if e[1] == 'PUMP']; mic = [e[2] for e in EV if e[1] == 'MIC']
check('2.2 pump on-times 5.033 / 0.331 / 4.108 / 8.115 / 6.103 s (23.69 s in total); head block 8.111 s',
      pumps == [5.033, 0.331, 4.108, 8.115, 6.103] and mic == [8.111] and round(sum(pumps), 2) == 23.69, (pumps, mic))
tp = [e[0] for e in EV if e[1] == 'PUMP']; pe = [e[0] + e[2] for e in EV if e[1] == 'PUMP']
tray_before = [e for e in M.events('12:29:00', M.FLUSH[0]) if e[1] in ('TRAY', 'X')]
idle = [t for t, k, a, v in c.window(lo, hi) if k == 'W' and a == 0x4a0f and v == 0]
soak = (round(tp[1] - pe[0], 2), round(EV[2][0] - pe[1], 2))
check('2.3 the first two pumps run capped (last tray move before them: up 3350 at 12:29:37, carriage at count 3): '
      'pump 5.03 s (idle motor 4A0F/4078 stopped 0.53 s into it), soak 8.33 s, pump 0.33 s, soak 4.14 s, then uncap',
      tray_before and tray_before[-1][1:] == ('TRAY', 'up', 3350) and len(idle) == 1 and round(idle[0] - tp[0], 2) == 0.53
      and soak == (8.33, 4.14), (soak, round(idle[0] - tp[0], 3)))
w = collections.Counter((a, v) for t, k, a, v in c.window(lo, hi) if k == 'W')
check('2.4 head block with the clean constants (412C = 0x0019FFCE, 4128 = 0x7F28, 4130 = 0, 4134 = 1, 410B = DE); no fire enable '
      '(400A / 40E0) and no film feed (40A4) write',
      (0x412c, 0xce) in w and (0x412e, 0x19) in w and (0x4128, 0x28) in w and (0x4129, 0x7f) in w and (0x410b, 0xde) in w
      and not any(a in (0x400a, 0x40e0, 0x40a4) for a, v in w))
pos = []
acc = {}
for t, k, a, v in c.window(lo, hi):
    if k == 'R' and 0x417c <= a <= 0x417f:
        acc[a] = v
        if a == 0x417f and len(acc) == 4:
            pos.append(int.from_bytes(bytes(acc[0x417c + j] for j in range(4)), 'little', signed=True)); acc = {}
check('2.5 carriage counts during the flush stay in [-9, 3414] (wipe 1571 -> 3413), and it ends at -8 with no trim move',
      min(pos) == -9 and max(pos) == 3414 and pos[-1] == -8 and not any(e[1] == 'X' and e[4] == 50 for e in EV), (min(pos), max(pos)))
fl = [(c.clk(t), v) for t, k, a, v in c.window(lo, hi) if k == 'W' and a == 0x40d0]
rest = [t for t, k, a, v in c.window(lo, hi) if k == 'W' and a == 0x4a0f and v == 0x20]
check('2.6 end: idle motor restored (4A0F = 20 + 4078..7B) at 12:31:09.488, flash read x8 + program x2 (40D0 = 1D; vendor '
      'bookkeeping, never replicate), cap 3349',
      len(rest) == 1 and c.clk(rest[0]) == '12:31:09.488' and [v for t, v in fl].count(0x1d) == 2 and [v for t, v in fl].count(1) >= 8)
dur = round(EV[-1][0] - T('12:30:21.005'), 2)
check('2.7 0C 01 -> first pump 0.42 s; 0C 01 -> cap trigger 49.66 s', round(tp[0] - T('12:30:21.005'), 2) == 0.42 and dur == 49.66, dur)

# ---- 3. Comparison with capture 012's mid-job clean -----------------------------------------------------
if os.path.isdir(os.path.join(c.CAPS, '012')):
    import bidi12 as B
    c.configure('012', dev=20)
    t0, t1, pev = B.pause()
    c.configure('013', dev=20)
    p12 = [e[2] for e in pev if e[1] == 'PUMP']
    core13 = [e[1:] if e[1] in ('X', 'TRAY') else (e[1],) for e in EV[1:-1]]
    core12 = [e[1:] if e[1] in ('X', 'TRAY') else (e[1],) for e in pev[3:-2]]
    core12 = [e for e in core12 if not (e[0] == 'X' and e[3] == 50)]          # 012's 18-step trim before resuming
    norm = lambda s: [(e[0], e[1], e[3], e[4]) if e[0] == 'X' and e[2] not in (2935, 3470) else e for e in s]
    check('3.1 [012] after its first 5.03 s pump and 8.33 s soak, the flush is step for step the head clean that capture 012 '
          'inserted mid-job (capped 0.33 s pump, wipe, drain 4 s, 2000 + 8 s, drain 6 s); pumps within 0.11 s',
          norm(core13) == norm(core12) and all(abs(a - b) <= 0.11 for a, b in zip(pumps[1:], p12)), (pumps[1:], p12))

print('\n%d checks, %d failed' % (N[0], len(FAILS)))
print('ALL PASS' if not FAILS else 'FAILED: ' + ', '.join(FAILS))
sys.exit(1 if FAILS else 0)
