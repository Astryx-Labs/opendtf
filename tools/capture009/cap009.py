#!/usr/bin/env python3
"""Capture-009 parser (USBPcap, printer = device 10), adapted from double_white/cap008.py.

all_ops() -> [(t, kind, addr, val)]
  'W' register write (EP 0x02, op 0x80), 'Q' read request (op 0x81), 'R' read reply (EP 0x82 completion),
  'D' EP 0x01 bulk OUT submission: addr = length, val = (file offset, length) of the payload in the pcap
      (payloads are read lazily with payload(); the 1 GB of raster is never pickled).
Parsed ops are cached in $OPENDTF_CACHE (default: the session scratch dir), never in the repo.
"""
import struct, time, pickle, os, mmap

CAP = os.environ.get('OPENDTF_CAP009', os.path.join(os.environ.get('OPENDTF_CAPTURES', 'captures-data'), '009'))
PCAP = f'{CAP}/usb-009-20261219-071303.pcap'
JOB = f'{CAP}/tap-9100/conn-1.c2s.bin'
DEV = int(os.environ.get('OPENDTF_DEV', 10))
CACHE_DIR = os.environ.get('OPENDTF_CACHE', os.path.join(os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__)))), '.cache', 'opendtf-tools'))
DAY = '2026-12-19'


def T(s):
    return time.mktime(time.strptime(DAY + ' ' + s[:8], '%Y-%m-%d %H:%M:%S')) + float('0' + s[8:])


def clk(t):
    ms = int(round((t % 1) * 1000)); s = int(t) + (ms == 1000)
    return time.strftime('%H:%M:%S', time.localtime(s)) + '.%03d' % (ms % 1000)


_OPS = None


def all_ops():
    global _OPS
    if _OPS is not None:
        return _OPS
    os.makedirs(CACHE_DIR, exist_ok=True)
    cache = os.path.join(CACHE_DIR, os.path.basename(PCAP) + f'.dev{DEV}.ops.pkl')
    if os.path.exists(cache):
        _OPS = pickle.load(open(cache, 'rb')); return _OPS
    f = open(PCAP, 'rb'); d = mmap.mmap(f.fileno(), 0, access=mmap.ACCESS_READ)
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
                out.append((t, 'D', n, (s + hl, off - (s + hl))))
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
    _OPS = out
    return out


_F = None


def payload(ref):
    global _F
    if _F is None:
        _F = open(PCAP, 'rb')
    o, n = ref
    _F.seek(o)
    return _F.read(n)


def window(lo, hi):
    lo = T(lo) if isinstance(lo, str) else lo; hi = T(hi) if isinstance(hi, str) else hi
    return [o for o in all_ops() if lo <= o[0] <= hi]


def ops_sem(lo, hi):
    """ops in a window with 'D' payload refs replaced by None (what pass_analysis/sem.py expects)."""
    return [(t, k, a, None if k == 'D' else v) for t, k, a, v in window(lo, hi)]


if __name__ == '__main__':
    import collections
    o = all_ops()
    print(len(o), clk(o[0][0]), clk(o[-1][0]), dict(collections.Counter(k for _, k, _, _ in o)))


def buffers(lo, hi):
    """Pass buffers uploaded on EP 0x01 in [lo, hi] as [(t_first_chunk, bytes)].
    Bulk OUT transfers are 2 MiB chunks; a buffer ends with a shorter chunk (zero-length packets carry no data)."""
    res = []; cur = []; t0 = None
    for t, k, a, v in all_ops():
        if k != 'D' or not (lo <= t <= hi):
            continue
        if t0 is None: t0 = t
        cur.append(v)
        if a != 2097152:
            res.append((t0, b''.join(payload(r) for r in cur))); cur = []; t0 = None
    assert not cur, 'buffer cut at the window edge'
    return res
