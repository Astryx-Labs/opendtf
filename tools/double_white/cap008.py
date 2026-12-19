#!/usr/bin/env python3
"""Capture-008 parser (USBPcap, printer = device 8), adapted from pass_analysis/ops.py.

all_ops(pcap) -> [(t, kind, addr, val)]   kind W/Q/R as in ops.py, 'D' = EP 0x01 bulk OUT (addr=len, val=bytes)
Parsed ops are cached in $OPENDTF_CACHE (default: a session scratch dir; keeps capture data out of the repo).
"""
import struct, time, pickle, os, mmap

CAP = os.path.join(os.environ.get('OPENDTF_CAPTURES', 'captures-data'), '008')
PCAPS = [f'{CAP}/usb-008-20261218-191521.pcap', f'{CAP}/usb-008b-20261218-191940.pcap']
JOB = f'{CAP}/job-008-A-white-normal.bin'
DEV = 8
CACHE_DIR = os.environ.get('OPENDTF_CACHE', os.path.join(os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__)))), '.cache', 'opendtf-tools'))
# job windows (local time 2026-12-18)
WIN = {'A': ('19:16:52.474', '19:17:28.184'), 'B': ('19:18:01.453', '19:20:01.027')}


def T(s):
    return time.mktime(time.strptime('2026-12-18 ' + s[:8], '%Y-%m-%d %H:%M:%S')) + float('0' + s[8:])


def clk(t):
    return time.strftime('%H:%M:%S', time.localtime(t)) + ('%.3f' % (t % 1))[1:]


def all_ops(pcap):
    os.makedirs(CACHE_DIR, exist_ok=True)
    cache = os.path.join(CACHE_DIR, os.path.basename(pcap) + f'.dev{DEV}.dw.ops.pkl')
    if os.path.exists(cache):
        return pickle.load(open(cache, 'rb'))
    f = open(pcap, 'rb'); d = mmap.mmap(f.fileno(), 0, access=mmap.ACCESS_READ)
    off = 24; out = []; L = len(d)
    while off + 16 <= L:
        sec, usec, incl, orig = struct.unpack_from('<IIII', d, off); s = off + 16; off = s + incl
        if incl < 27:
            continue
        hl = struct.unpack_from('<H', d, s)[0]
        if struct.unpack_from('<H', d, s + 19)[0] != DEV:
            continue
        t = sec + usec / 1e6; ep = d[s + 21]; comp = d[s + 16] & 1
        if ep == 0x01 and not comp:
            n = struct.unpack_from('<I', d, s + 23)[0]
            if n:
                out.append((t, 'D', n, bytes(d[s + hl:off])))
            continue
        data = d[s + hl:off]
        if ep == 0x02 and not comp and len(data) % 4 == 0:
            for i in range(0, len(data), 4):
                v, a0, a1, op = data[i:i + 4]
                if op == 0x80: out.append((t, 'W', a0 | a1 << 8, v))
                elif op == 0x81: out.append((t, 'Q', a0 | a1 << 8, None))
        elif ep == 0x82 and comp:
            for i in range(0, len(data) - 3, 4):
                v, a0, a1, op = data[i:i + 4]
                if op == 0x81: out.append((t, 'R', a0 | a1 << 8, v))
    pickle.dump(out, open(cache, 'wb'), protocol=4)
    return out


def ops_window(lo, hi):
    lo = T(lo) if isinstance(lo, str) else lo; hi = T(hi) if isinstance(hi, str) else hi
    out = []
    for p in PCAPS:
        out += [o for o in all_ops(p) if lo <= o[0] <= hi]
    return out


def buffers(job, pad=1.5):
    """Pass buffers of job 'A' or 'B' as [(t_first_chunk, pcap_index, bytes)].
    Bulk OUT transfers are 2 MiB chunks; a buffer ends with a shorter chunk."""
    lo, hi = T(WIN[job][0]) - pad, T(WIN[job][1]) + pad
    res = []
    for pi, p in enumerate(PCAPS):
        cur = b''; t0 = None
        for t, k, a, v in all_ops(p):
            if k != 'D' or not (lo <= t <= hi):
                continue
            if t0 is None: t0 = t
            cur += v
            if a != 2097152:
                res.append((t0, pi, cur)); cur = b''; t0 = None
        if cur:
            res.append((t0, pi, None))   # truncated at capture end
    return res


if __name__ == '__main__':
    for p in PCAPS:
        o = all_ops(p)
        print(os.path.basename(p), len(o), clk(o[0][0]), clk(o[-1][0]))
    for j in 'AB':
        b = buffers(j)
        print(j, len(b), [(clk(t), pi, None if x is None else len(x) // 720) for t, pi, x in b][:6], '...')
