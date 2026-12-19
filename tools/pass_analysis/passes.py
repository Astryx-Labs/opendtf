#!/usr/bin/env python3
"""Per-pass register table for every job in capture 005, joined with raster geometry.

For each job: the captured EP01 pass buffers are decoded with tools/raster_model.py to recover
(n, X0, X1, W) and each arm event (0x410B write with bit 0 set) is joined with the
0x4130/0x4134 values written before it, the X move that follows it (direction, steps,
profile, position read just before), the Y feed after that move and R4138.
Writes passes.json next to this script.
"""
import sys, os, json, struct
sys.path.insert(0, os.path.join(os.path.dirname(os.path.abspath(__file__)), '..'))
import raster_model as rm
from ops import window, T, clk
from sem import events

def geometry(k, bufs):
    job = rm.parse_job(open(rm.job_file(k), 'rb').read())
    Y0 = rm.first_row(job); prev = -1; out = []
    for buf in bufs:
        W = len(buf) // 720; bits = list(rm.decode_bits(buf))
        sample = bits[::max(1, len(bits) // 300)]; found = None
        for n in range(prev + 1, prev + 60):
            for X0 in range(0, job['w'] + 16, 16):
                if rm._fits(sample, n, X0, W, job, Y0) and rm._fits(bits, n, X0, W, job, Y0):
                    found = (n, X0); break
            if found: break
        if not found:
            out.append(dict(n=None, W=W)); continue
        n, X0 = found; prev = n
        out.append(dict(n=n, X0=X0, X1=X0 + W - 563, W=W, Y0=Y0, width=job['w'], rows=job['rows']))
    return out

def job_windows():
    """(start, end) of every job: first 0x4108=0x88 write of a pair .. the single 0x4108=0x88 at job end."""
    from ops import all_ops
    st = [t for t, kk, a, v in all_ops() if kk == 'W' and a == 0x4108 and v == 0x88]
    grp = []
    for t in st:
        if not grp or t - grp[-1][-1] > 1.0: grp.append([t])
        else: grp[-1].append(t)
    wins = []
    for i, g in enumerate(grp):
        if len(g) == 2 and i + 1 < len(grp): wins.append((g[0] - 0.5, grp[i + 1][0] + 0.5))
    out = {}
    for k, (a, b) in rm.JOBS_005.items():
        out[k] = next(w for w in wins if w[0] - 2.0 <= T(a) <= w[1])
    return out
WIN = job_windows()

def bufs_in(k):
    res = []; cur = b''
    for t, kk, a, v in window(*WIN[k]):
        if kk != 'D': continue
        cur += v
        if a != 2097152: res.append(cur); cur = b''
    return res

def arms(k):
    ev = list(events(window(*WIN[k])))
    res = []; cur = None; regs = {}; lastpos = None; pending = None
    for i, (t, s) in enumerate(ev):
        if s.startswith('R POS'): lastpos = int(s.split('=')[1])
        if s.startswith('W R4130'): regs['4130'] = int(s.split('=')[1].split()[0])
        if s.startswith('W R4134'): regs['4134'] = int(s.split('=')[1].split()[0])
        if s.startswith('W 410b=') :
            v = int(s[-2:], 16)
            if v in (0x00, 0x10) and 'base_t' not in regs: regs['base'] = v; regs['base_t'] = t
            if v in (0x01, 0x11):
                cur = dict(t=clk(t), base=v & 0x10, r4130=regs.get('4130'), r4134=regs.get('4134'), pos_arm=lastpos)
                res.append(cur); regs = {}
        if s.startswith('XMOVE') and cur is not None and 'move' not in cur:
            p = dict(x.split('=') for x in s.split()[2:])
            cur['move'] = s.split()[1]; cur['steps'] = int(p['len']); cur['tab'] = int(p['tab']); cur['div'] = int(p['div'])
            cur['pos_move'] = lastpos
        if s.startswith('YFEED') and cur is not None and 'feed' not in cur and 'move' in cur:
            cur['feed'] = int(s.split()[1].split('=')[1])
        if s.startswith('R R4138') and cur is not None and 'r4138' not in cur: cur['r4138'] = int(s.split('=')[1])
    return res

if __name__ == '__main__':
    allj = {}
    for k in rm.JOBS_005:
        g = geometry(k, bufs_in(k)); a = arms(k)
        allj[k] = dict(geom=g, arms=a)
        print(f'== {k}: {len(g)} buffers, {len(a)} arms')
        for i in range(max(len(g), len(a))):
            gg = g[i] if i < len(g) else {}; aa = a[i] if i < len(a) else {}
            print(f"  {i:2d} n={gg.get('n')} X0={gg.get('X0')} X1={gg.get('X1')} W={gg.get('W')} | "
                  f"{aa.get('t')} base={aa.get('base')} 4130={aa.get('r4130')} 4134={aa.get('r4134')} "
                  f"{aa.get('move')} steps={aa.get('steps')} tab={aa.get('tab')} from={aa.get('pos_move')} feed={aa.get('feed')} 4138={aa.get('r4138')}")
    json.dump(allj, open(os.path.join(os.path.dirname(os.path.abspath(__file__)), 'passes.json'), 'w'), indent=1)
