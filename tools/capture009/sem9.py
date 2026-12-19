#!/usr/bin/env python3
"""Semantic timeline of capture 009 (reuses pass_analysis/sem.py).
python3 sem9.py 07:21:20 07:21:50 [--all]"""
import sys, os
sys.path.insert(0, os.path.join(os.path.dirname(os.path.abspath(__file__)), '..', 'pass_analysis'))
import sem
from cap009 import ops_sem, clk

def timeline(lo, hi, show_all=False):
    return list(sem.compress(sem.events(ops_sem(lo, hi), show_all)))

if __name__ == '__main__':
    a = [x for x in sys.argv[1:] if not x.startswith('--')]
    for t, s, c in timeline(a[0], a[1], '--all' in sys.argv):
        print(clk(t), s, f'  x{c}' if c > 1 else '')
