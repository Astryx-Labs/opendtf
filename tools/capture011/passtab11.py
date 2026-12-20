#!/usr/bin/env python3
"""Per-pass table for the four capture-011 jobs (speed High / Medium / Low / High).

jobs()     -> [(t_start, t_end)]: start = first `4008=51` of the start pair, end = the single `4008=51` after the park
passes(i)  -> (arms, moves, feeds) for job i (0-based)
  arms : dicts {t, dir, fire (0x4130), W (0x4134), move (dir, len, tab, div) = the first X move after the arm,
                t_move, t_done (410E=05 read), feed, ytab, ydiv, r4138, r4144, pos}
  moves: every XMOVE (t, dir, len, tab, div)
  feeds: every YFEED (t, len, tab, div)
python3 passtab11.py [job ...]
"""
import sys, os, re
sys.path.insert(0, os.path.join(os.path.dirname(os.path.abspath(__file__)), '..', 'pass_analysis'))
sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import sem
from cap011 import all_ops, ops_sem, clk, SPEEDS


def jobs():
    w = [t for t, k, a, v in all_ops() if k == 'W' and a == 0x4008 and v == 0x51]
    out = []; i = 0
    while i < len(w):
        if i + 2 < len(w) and w[i + 1] - w[i] < 0.5:
            out.append((w[i], w[i + 2])); i += 3
        else:
            i += 1
    return out


def passes(i, pad=0.2):
    s, e = jobs()[i]
    arms = []; moves = []; feeds = []; pend = {}
    for t, s_ in sem.events(ops_sem(s - pad, e + pad)):
        m = re.match(r'W (R4130|R4134) = (\d+)', s_)
        if m:
            pend[m.group(1)] = int(m.group(2)); continue
        if s_.startswith('W 410b='):
            v = int(s_[7:], 16)
            if v in (0x11, 0x01):
                arms.append(dict(t=t, dir='AWAY' if v & 0x10 else 'HOME', fire=pend.get('R4130'), W=pend.get('R4134'),
                                 move=None, t_move=None, t_done=None, feed=None, r4138=None, r4144=None, pos=[]))
            continue
        m = re.match(r'XMOVE (\S+) len=(\d+) tab=(\d+) div=(\d+)', s_)
        if m:
            mv = (t, m.group(1), int(m.group(2)), int(m.group(3)), int(m.group(4)))
            moves.append(mv)
            if arms and arms[-1]['move'] is None:
                arms[-1]['move'] = mv[1:]; arms[-1]['t_move'] = t
            continue
        m = re.match(r'YFEED len=(\d+) tab=(\d+) div=(\d+)', s_)
        if m:
            fd = (t, int(m.group(1)), int(m.group(2)), int(m.group(3)))
            feeds.append(fd)
            if arms and arms[-1]['feed'] is None and arms[-1]['r4138'] is not None:
                arms[-1]['feed'], arms[-1]['ytab'], arms[-1]['ydiv'] = fd[1:]
            continue
        m = re.match(r'R POS = (-?\d+)', s_)
        if m:
            if arms and arms[-1]['move'] is None: arms[-1]['pos'].append(int(m.group(1)))
            continue
        if s_ == 'R 410e=05' and arms and arms[-1]['t_done'] is None and arms[-1]['move'] is not None:
            arms[-1]['t_done'] = t; continue
        m = re.match(r'R (R4138|R4144) = (-?\d+)', s_)
        if m and arms:
            k = m.group(1).lower()
            if arms[-1][k] is None: arms[-1][k] = int(m.group(2))
    return arms, moves, feeds


if __name__ == '__main__':
    J = jobs()
    sel = [int(x) - 1 for x in sys.argv[1:]] or range(len(J))
    for i in sel:
        arms, moves, feeds = passes(i)
        print(f'== job {i+1} ({SPEEDS[i]}): {clk(J[i][0])} - {clk(J[i][1])}: {len(arms)} arms')
        for k, p in enumerate(arms):
            print(k, clk(p['t']), p['dir'], p['fire'], p['W'], p['move'], 'mv-done %.3f' % ((p['t_done'] or 0) - (p['t_move'] or 0)),
                  p['feed'], p.get('ytab'), p.get('ydiv'), p['r4138'], p['r4144'])
        print('moves not after an arm:', [(clk(m[0]),) + m[1:] for m in moves if not any(a['t_move'] == m[0] for a in arms)])
