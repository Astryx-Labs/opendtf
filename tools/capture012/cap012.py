#!/usr/bin/env python3
"""Capture-012 loader: print speed High / Medium / Low / High, Print Direction = Bidirection.

Reuses ../capture011/cap011.py (configure('012')): $OPENDTF_CAPTURES/012/usb-012-*.pcap, printer = USB device 20,
tap-21005/conn-1-*.log, tap-9100/conn-{1..4}.c2s.bin. The parsed op list is cached in $OPENDTF_CACHE or $TMPDIR
(never in the repo). Nothing here talks to USB. Import this module before passtab11 / raster11.
"""
import sys, os
HERE = os.path.dirname(os.path.abspath(__file__))
for p in (HERE, os.path.join(HERE, '..', 'capture011'), os.path.join(HERE, '..', 'pass_analysis'),
          os.path.join(HERE, '..'), os.path.join(HERE, '..', 'double_white')):
    if p not in sys.path: sys.path.insert(0, p)
import cap011 as c
c.configure('012', dev=20)
from cap011 import all_ops, ops_sem, window, payload, tap, clk, T, SPEEDS   # noqa: E402,F401

if __name__ == '__main__':
    import collections
    o = all_ops()
    print(c.PCAP, len(o), clk(o[0][0]), clk(o[-1][0]), dict(collections.Counter(k for _, k, _, _ in o)))
