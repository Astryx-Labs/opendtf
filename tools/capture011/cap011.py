#!/usr/bin/env python3
"""Capture-011 parser: print speed High / Medium / Low / High (USBPcap, printer = device 20).
configure('012') points it at another capture with the same layout (used by ../capture012).

Paths come from $OPENDTF_CAPTURES (default 'captures-data'):
  $OPENDTF_CAPTURES/011/usb-011-20261220-113419.pcap
  $OPENDTF_CAPTURES/011/tap-21005/conn-1-20261220-113619.log   (Colorbox <-> vendor driver)
  $OPENDTF_CAPTURES/011/tap-9100/conn-{1..4}.c2s.bin           (the four RIP jobs)
Parsed ops are cached in $OPENDTF_CACHE (default $TMPDIR), never in the repo. Nothing here talks to USB.

all_ops() -> [(t, kind, addr, val)]
  'W' register write (EP 0x02 op 0x80), 'Q' read request (op 0x81), 'R' read reply (EP 0x82 completion),
  'V' device descriptor reply on this address: addr = idVendor, val = idProduct
  'D' EP 0x01 bulk OUT submission: addr = length, val = (file offset, length) of the payload (read lazily
      with payload(); the raster is never pickled).
tap() -> [(t, dir, frame)] 21005 control-channel frames.
"""
import struct, pickle, os, mmap, datetime, glob

CAPS = os.environ.get('OPENDTF_CAPTURES', 'captures-data')
DEV = int(os.environ.get('OPENDTF_DEV', 20))


def configure(capno='011', dev=None):
    """Point this module at capture `capno` (folder $OPENDTF_CAPTURES/<capno>, the single usb-<capno>-*.pcap in it).
    Capture 012 (bidirectional High / Medium / Low / High) has the same layout and also uses device 20."""
    global CAPNO, CAP, PCAP, TAP, JOBS, DEV, _OPS, _F
    CAPNO = capno; CAP = os.path.join(CAPS, capno)
    pc = sorted(glob.glob(os.path.join(CAP, f'usb-{capno}-*.pcap')))
    PCAP = pc[0] if pc else os.path.join(CAP, f'usb-{capno}.pcap')
    tp = sorted(glob.glob(os.path.join(CAP, 'tap-21005', 'conn-1-*.log')))
    TAP = tp[0] if tp else None
    JOBS = [os.path.join(CAP, 'tap-9100', f'conn-{i}.c2s.bin') for i in range(1, 5)]
    if dev is not None: DEV = dev
    _OPS = None; _F = None


CACHE_DIR = os.environ.get('OPENDTF_CACHE', os.environ.get('TMPDIR', '/tmp'))
TZ = datetime.timezone(datetime.timedelta(hours=-6))   # the PC clock (UTC-6)
SPEEDS = ['High', 'Medium', 'Low', 'High']              # run-sheet order of the four jobs


def T(s):
    """'11:37:41.774' (PC local time) -> epoch seconds."""
    hh, mm, ss = s.split(':')
    return datetime.datetime(2026, 12, 20, int(hh), int(mm), 0, tzinfo=TZ).timestamp() + float(ss)


def clk(t):
    return datetime.datetime.fromtimestamp(round(t, 3), TZ).strftime('%H:%M:%S.%f')[:12]


def _parse():
    f = open(PCAP, 'rb'); d = mmap.mmap(f.fileno(), 0, access=mmap.ACCESS_READ)
    off = 24; out = []; L = len(d)
    while off + 16 <= L:
        sec, usec, incl, orig = struct.unpack_from('<IIII', d, off); s = off + 16; off = s + incl
        if incl < 27:
            continue
        if struct.unpack_from('<H', d, s + 19)[0] != DEV:
            continue
        hl = struct.unpack_from('<H', d, s)[0]
        t = sec + usec / 1e6; ep = d[s + 21]; comp = d[s + 16] & 1
        if d[s + 22] == 2:                                 # control: keep device-descriptor replies only
            data = d[s + hl:off]
            if comp and len(data) >= 18 and data[0] == 18 and data[1] == 1:
                out.append((t, 'V', struct.unpack_from('<H', data, 8)[0], struct.unpack_from('<H', data, 10)[0]))
            continue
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
    return out


_OPS = None
_F = None
configure('011')


def all_ops():
    global _OPS
    if _OPS is None:
        os.makedirs(CACHE_DIR, exist_ok=True)
        st = os.stat(PCAP)
        cache = os.path.join(CACHE_DIR, f'opendtf-cap{CAPNO}-dev{DEV}-v2.pkl')
        if os.path.exists(cache):
            key, val = pickle.load(open(cache, 'rb'))
            if key == (st.st_size, int(st.st_mtime)): _OPS = val
        if _OPS is None:
            _OPS = _parse()
            pickle.dump(((st.st_size, int(st.st_mtime)), _OPS), open(cache, 'wb'), protocol=4)
    return _OPS


def payload(ref):
    global _F
    if _F is None: _F = open(PCAP, 'rb')
    o, n = ref; _F.seek(o); return _F.read(n)


def window(lo, hi):
    lo = T(lo) if isinstance(lo, str) else lo; hi = T(hi) if isinstance(hi, str) else hi
    return [o for o in all_ops() if lo <= o[0] <= hi]


def ops_sem(lo, hi):
    return [(t, k, a, None if k == 'D' else v) for t, k, a, v in window(lo, hi)]


def tap():
    out = []
    for ln in open(TAP, encoding='utf-8', errors='replace'):
        f = ln.split()
        if len(f) < 4 or f[1] not in ('C2S', 'S2C'): continue
        try: b = bytes.fromhex(f[3])
        except ValueError: continue
        out.append((datetime.datetime.fromisoformat(f[0]).timestamp(), f[1], b))
    return out


if __name__ == '__main__':
    import collections
    o = all_ops()
    print(len(o), clk(o[0][0]), clk(o[-1][0]), dict(collections.Counter(k for _, k, _, _ in o)))
