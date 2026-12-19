#!/usr/bin/env python3
"""Re-run tools/raster_model.py on FULL job windows (0x4108=0x88 start .. end) with the
pass-count cutoff N disabled.  The original harness window for t11 ended at 13:33:10.9 and
missed the last 3 of 34 pass buffers."""
import sys, os
sys.path.insert(0, os.path.join(os.path.dirname(os.path.abspath(__file__)), '..'))
import raster_model as rm
from passes import bufs_in, WIN
rm.n_passes = lambda rows, Y0, hw: 10**6
for k in WIN:
    job = rm.parse_job(open(rm.job_file(k), 'rb').read()); cap = bufs_in(k)
    m = rm.Mask(); ok = rm.learn_mask(job, cap, m)
    got = rm.model(None, m, job=job)
    print(f"{k:6s} buffers={len(cap):2d} learn={ok} self-mask reproduction: {'EXACT' if [g for _, g in got] == cap else 'MISMATCH'} dropped-inferred={m.dropped}")
