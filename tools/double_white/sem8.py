#!/usr/bin/env python3
"""Semantic timeline for capture 008: python3 sem8.py START END [--all] (reuses pass_analysis/sem.py)."""
import sys, os
sys.path.insert(0, os.path.join(os.path.dirname(__file__), '..', 'pass_analysis'))
import sem
from cap008 import ops_window, clk
if __name__ == '__main__':
    a = [x for x in sys.argv[1:] if not x.startswith('--')]
    for t, s, c in sem.compress(sem.events(ops_window(a[0], a[1]), '--all' in sys.argv)):
        print(clk(t), s, f'  x{c}' if c > 1 else '')
