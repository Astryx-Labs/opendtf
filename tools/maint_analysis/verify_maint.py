#!/usr/bin/env python3
"""Checks every number in MAINT_SPEC.md against capture 005.  python3 verify_maint.py
(no USB access; reads the pcap via ../pass_analysis/ops.py)"""
import sys, os, math
HERE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, HERE); sys.path.insert(0, os.path.join(HERE, '..', 'pass_analysis'))
from ops import all_ops, window, clk, T
from motor_cmds import triggers
import panel

K = 1.8829
ok = True
def check(cond, msg):
    global ok
    print(('PASS ' if cond else 'FAIL ') + msg); ok &= bool(cond)

ops = all_ops()
ms = triggers(ops)

# 1. bit-7 (0xCx) triggers never move the X encoder
tray = [m for m in ms if m['cmd'] & 0x80]
moved = [m for m in tray if m['pos0'] is not None and m['pos1'] is not None and abs(m['pos1'] - m['pos0']) > 10
         and not (m['t'] > T('13:35:56.8') and m['t'] < T('13:35:57'))]   # 56.900: pos0 is an in-flight read of the preceding X sweep (it ended at 3414)
check(len(tray) == 58 and not moved, f'{len(tray)} tray (0x400B bit 7) triggers, X encoder unchanged (<=10 counts of settling) in all ({len(moved)} exceptions)')

# 2. 0x40C0 = 0x38 -> moves toward the sensor (ends 0x12/0x13 when it reaches it); 0x3A -> away, length-terminated
sensor_end = all((m['st'] == 0x13) == (m['len'] == 0x7fffffff or (m['c0'] == 0x38 and m['t'] > T('13:36:14'))) for m in tray if m['c0'] == 0x38)
check(all(m['st'] == 0x19 for m in tray if m['c0'] == 0x3a), 'every 40c0=3a tray move ends length-terminated (400F 0x18->0x19)')
check(all(m['st'] in (0x13, 0x19) for m in tray if m['c0'] == 0x38) and sensor_end,
      '40c0=38 tray moves: 0x7FFFFFFF seeks and the 1999 move end on the sensor (0x13); the 1450 moves end by length (0x19)')
check(all(m['c_after'] in (None, 0) for m in tray if m['st'] == 0x13) and all(m['c_after'] in (None, 2) for m in tray if m['c0'] == 0x3a or m['len'] == 1450),
      '0x4A0C bit 1 = 0 after every sensor stop, = 1 after every up move and after the 1450 partial lower')

# 3. tray position bookkeeping in steps above the sensor (up = 3a, down = 38)
pos = None; hist = []
for m in tray:
    if m['c0'] == 0x3a: pos = (pos or 0) + m['len']
    elif m['st'] == 0x13: pos = 0
    else: pos = pos - m['len']
    hist.append((m['t'], pos))
jobstart = [p for t, p in hist if p == 1900]
check(len(jobstart) == 16, f'job-start partial lower leaves the tray at 3350-1450 = 1900 steps (x{len(jobstart)})')
clean = [(clk(t), p) for t, p in hist if T('13:35:45') < t < T('13:36:30')]
check([p for _, p in clean] == [0, 1550, 0, 2000, 0, 3349], f'cleaning tray heights {clean}')

# 4. clean X moves = 55.0 mm and 65.0 mm at 720 counts/in, return = floor(K * latched pos)
xs = [m for m in ms if not m['cmd'] & 0x80 and T('13:35:45') < m['t'] < T('13:36:30')]
c55 = round(55 / 25.4 * 720); c65 = round(65 / 25.4 * 720)
check([m['len'] for m in xs] == [math.floor(c55 * K), math.floor(c65 * K), math.floor(3414 * K)],
      f'clean X lengths {[m["len"] for m in xs]} = floor(K*{c55}), floor(K*{c65}), floor(K*3414)')
check(all((m['tab'], m['div']) == (400, 85667973) for m in xs), 'clean X moves use the slow profile tab 400 / div 85 667 973')
S = sum(m['len'] * (1 if m['cmd'] == 0x43 else -1) for m in xs)
check(abs(S) <= 30, f'clean X steps sum to {S} (out and back)')

# 5. pump (0x401E bit 1) on-times during the clean
on = None; dur = []
for t, k, a, v in window('13:35:45', '13:36:30'):
    if k == 'W' and a == 0x401e:
        if v == 2: on = t
        elif on: dur.append(round(t - on, 3)); on = None
check(len(dur) == 4 and [round(d) for d in dur] == [0, 4, 8, 6] and 0.3 <= dur[0] <= 0.4,
      f'401e=02 periods {dur} s (~0.3 / 4 / 8 / 6)')
de = [t for t, k, a, v in window('13:35:45', '13:36:30') if k == 'W' and a == 0x410b and v in (0xde, 0x5e)]
check(round(de[1] - de[0], 1) == 8.0, f'410b=de (micro-vibration?) lasted {de[1]-de[0]:.3f} s in the clean')

# 6. nozzle check
nc = [m for m in ms if not m['cmd'] & 0x80 and T('13:35:33') < m['t'] < T('13:35:38')]
check([m['len'] for m in nc] == [math.floor((2976 - 850 - 6) * K), math.floor((2976 + 6880 + 850 - 2046) * K),
                                  math.floor((10800 - 142) * K), math.floor(123 * K)],
      f'nozzle-check X lengths {[m["len"] for m in nc]} follow PASS_SPEC 4.1/4.2/4.4 (W=6880, 4130=2976)')
mx = max(v for v in [m['pos1'] or 0 for m in ms])
check(mx == 10800 or mx < 10850, f'max latched X position in the capture after a move: {mx}')

# 7. panel percentage steps
pct = [(clk(t), s.strip()) for t, ln, s in panel.lines() if ln == 1 and '%' in s and T('13:35:45') < t < T('13:36:30')]
seen = []
for c, s in pct:
    if not seen or seen[-1][1] != s: seen.append((c, s))
print('     panel:', seen)
check([s for _, s in seen] == ['12.50%', '25.00%', '37.50%', '50.00%', '62.50%', '75.00%', '87.50%', '100.00%'], 'eight 12.5 % steps')

# 8. persistent-storage writes
fl = [clk(t) for t, k, a, v in ops if k == 'W' and a == 0x40d0 and v == 0x1d]
check(any('13:35:38' in f for f in fl) and any('13:36:21' in f for f in fl), '40d0=1d (flash program) after the nozzle check and after the clean')

# 9. interlocks: X moves only with the tray at the sensor (except the wipe sweep); tray-up only at home
H = None; xbad = []; ubad = []; nx = 0; nt = 0; lastpos = None
for m in ms:
    if m['cmd'] & 0x80:
        nt += 1
        if m['c0'] == 0x3a:
            if H not in (0, None) or not (m['pos0'] is not None and (abs(m['pos0']) <= 11 or (m['len'] == 1550 and abs(m['pos0'] - 1572) <= 10))):
                ubad.append(clk(m['t']))
            H = (H or 0) + m['len']
        elif m['st'] == 0x13: H = 0
        else: H -= m['len']
    else:
        nx += 1
        if H not in (0, None) and not (H == 1550 and m['len'] == 3470): xbad.append((clk(m['t']), H))
check(not xbad, f'{nx} X moves: all with the tray at its sensor except the wipe sweep {xbad}')
check(not ubad, f'{sum(1 for m in ms if m["cmd"] & 0x80 and m["c0"] == 0x3a)} tray-up moves: all start at the sensor with the carriage at home (or the wipe raise at 1572) {ubad}')
print('ALL PASS' if ok else 'SOME CHECKS FAILED')
