#!/usr/bin/env python3
"""Per-pass register table for the six capture-009 jobs.

jobs()            -> [(t_start, t_end)]: job start = first `4008=51` of the start pair, job end = the `4008=51`
                     after the park (found from the ops, not hard-coded)
passes(i)         -> (arms, moves, feeds) for job i (0-based)
  arms : dicts {t, dir, fire (0x4130), W (0x4134), move (dir, len, tab, div) of the print move, feed, ytab, ydiv,
                r4138, r4144, pos (POS reads between the arm and the print move), ret (return move or None),
                pos_ret (POS reads between the previous pass end and the return move)}
  moves: every XMOVE (t, dir, len, tab, div)
  feeds: every YFEED (t, len, tab, div, 40a1 value written right before it)
"""
import sys, os, re
sys.path.insert(0, os.path.join(os.path.dirname(os.path.abspath(__file__)), '..', 'pass_analysis'))
import sem
from cap009 import all_ops, ops_sem, clk

PRINT = (1600, 16058228)


def jobs():
    w = [t for t, k, a, v in all_ops() if k == 'W' and a == 0x4008 and v == 0x51]
    # start pairs are < 0.5 s apart; the end write is single
    out = []; i = 0
    while i < len(w):
        if i + 1 < len(w) and w[i + 1] - w[i] < 0.5:
            s = w[i]; i += 2
            e = w[i]; i += 1
            out.append((s, e))
        else:
            i += 1
    return out


def passes(i, pad=0.2):
    s, e = jobs()[i]
    arms = []; moves = []; feeds = []; last40a1 = None; posbuf = []; pend = {}
    for t, s_ in sem.events(ops_sem(s - pad, e + pad)):
        m = re.match(r'W (R4130|R4134) = (\d+)', s_)
        if m:
            pend[m.group(1)] = int(m.group(2)); continue
        if s_ == 'W 40a1=1a' or s_ == 'W 40a1=18':
            last40a1 = int(s_[-2:], 16); continue
        if s_.startswith('W 410b='):
            v = int(s_[7:], 16)
            if v in (0x11, 0x01):
                p = pend
                arms.append(dict(t=t, dir='AWAY' if v & 0x10 else 'HOME', fire=p.get('R4130'), W=p.get('R4134'),
                                 move=None, feed=None, r4138=None, r4144=None, pos=[], ret=None,
                                 pos_ret=list(posbuf)))
                posbuf = []
            continue
        m = re.match(r'XMOVE (\S+) len=(\d+) tab=(\d+) div=(\d+)', s_)
        if m:
            mv = (t, m.group(1), int(m.group(2)), int(m.group(3)), int(m.group(4)))
            moves.append(mv)
            if arms and arms[-1]['move'] is None and (mv[3], mv[4]) == PRINT:
                arms[-1]['move'] = mv[1:]
            elif arms and arms[-1]['move'] is not None and arms[-1]['r4138'] is not None and mv[3] == 1600:
                arms[-1]['ret'] = mv[1:]; arms[-1]['pos_ret'] = list(posbuf); posbuf = []
            continue
        m = re.match(r'YFEED len=(\d+) tab=(\d+) div=(\d+)', s_)
        if m:
            fd = (t, int(m.group(1)), int(m.group(2)), int(m.group(3)), last40a1)
            feeds.append(fd)
            if arms and arms[-1]['feed'] is None and arms[-1]['r4138'] is not None:
                arms[-1]['feed'] = fd[1]; arms[-1]['ytab'] = fd[2]; arms[-1]['ydiv'] = fd[3]; arms[-1]['f40a1'] = fd[4]
            continue
        m = re.match(r'R POS = (-?\d+)', s_)
        if m:
            if arms and arms[-1]['move'] is None:
                arms[-1]['pos'].append(int(m.group(1)))
            else:
                posbuf.append(int(m.group(1)))
            continue
        m = re.match(r'R R4144 = (-?\d+)', s_)
        if m and arms and arms[-1]['r4144'] is None and arms[-1]['r4138'] is not None:
            arms[-1]['r4144'] = int(m.group(1)); continue
        m = re.match(r'R R4138 = (-?\d+)', s_)
        if m and arms:
            arms[-1]['r4138'] = int(m.group(1)); posbuf = []; continue
    return arms, moves, feeds



if __name__ == '__main__':
    J = jobs()
    sel = [int(x) - 1 for x in sys.argv[1:]] or range(len(J))
    for i in sel:
        arms, moves, feeds = passes(i)
        print(f'== burst {i+1}: {clk(J[i][0])} - {clk(J[i][1])}: {len(arms)} arms')
        for k, p in enumerate(arms):
            print(k, clk(p['t']), p['dir'], p['fire'], p['W'], p['move'], p['feed'], p.get('ytab'), p['r4138'],
                  'ret', p['ret'], p['pos_ret'][:4], p['pos'][:4])
        print('other moves:', [(clk(m[0]),) + m[1:] for m in moves if (m[3], m[4]) != PRINT and m[4] != 13649366])
        print('other feeds:', [(clk(f[0]),) + f[1:] for f in feeds if f[4] != 0x1a or f[2] > 600])
