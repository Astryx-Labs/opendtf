#!/usr/bin/env python3
"""Distinct values written to the head-board / fire registers per job (capture 005)."""
import collections
from ops import window, all_ops
from passes import WIN
from sem import events
NAMES = ('R412C', 'R4128', 'R4120', 'R4124', 'R4126', '4150..415B', 'R4160', 'R4078', '4060-406F', '401e', '400a', '40e0', '4ae0', '40c0', '40a1', '40c1', '4a0f', '4108')
jobs = dict(WIN)
# extra windows: nozzle check (13:35:26.6 .. 13:35:38.2) and the start-up
jobs['nozzle'] = (__import__('ops').T('13:35:26.0'), __import__('ops').T('13:35:38.7'))
for k, (lo, hi) in jobs.items():
    vals = collections.defaultdict(collections.Counter)
    for t, s in events(window(lo, hi)):
        if not s.startswith('W '): continue
        body = s[2:]
        nm, _, v = body.partition('=') if ' = ' not in body else body.partition(' = ')
        nm = nm.strip(); v = v.strip().split()[0]
        for N in NAMES:
            if nm.startswith(N) or nm == N: vals[N][v] += 1
    print(k, {n: dict(vals[n]) for n in NAMES if vals[n]})
