#!/usr/bin/env python3
"""Capture-010 parser: front-panel keys and the Film Cutting Switch (USBPcap, printer = device 13).

Paths come from $OPENDTF_CAPTURES (default 'captures-data'), like ../capture006/ops.py:
  $OPENDTF_CAPTURES/010/usb-010-20261219-084612.pcap
  $OPENDTF_CAPTURES/010/tap-21005/conn-2-20261219-084814.log
Parsed data is cached in $OPENDTF_CACHE (default $TMPDIR), never in the repo. Nothing here talks to USB.

all_ops()  -> [(t, kind, addr, val)]  'W' write, 'Q' read request, 'R' read reply, 'D' EP 0x01 data (addr = length)
ctl()      -> [dict(t, bm, req, wValue, wIndex, wLength, data, tc)]  control transfers with their data stage
              (OUT: data sent; IN: data returned; tc = completion time)
tap()      -> [(t, dir, frame_bytes)]  21005 control-channel frames (C2S / S2C)
events()   -> [(t, code_f32, byte11)]  S2C 0x14 0x28 frames
"""
import struct, time, pickle, os, collections, datetime

CAPS = os.environ.get('OPENDTF_CAPTURES', 'captures-data')
CAP = os.path.join(CAPS, '010')
PCAP = os.path.join(CAP, 'usb-010-20261219-084612.pcap')
TAP = os.path.join(CAP, 'tap-21005', 'conn-2-20261219-084814.log')
DEV = int(os.environ.get('OPENDTF_DEV', 13))
CACHE_DIR = os.environ.get('OPENDTF_CACHE', os.environ.get('TMPDIR', '/tmp'))
DAY = '2026-12-19'
TZ = datetime.timezone(datetime.timedelta(hours=-6))   # the PC clock (tap logs say -06:00)


def T(s):
    """'08:49:43.369' (PC local time, UTC-6) -> epoch seconds."""
    hh, mm, ss = s.split(':')
    d = datetime.datetime(2026, 12, 19, int(hh), int(mm), 0, tzinfo=TZ)
    return d.timestamp() + float(ss)


def clk(t):
    return datetime.datetime.fromtimestamp(round(t, 3), TZ).strftime('%H:%M:%S.%f')[:12]


def _records():
    d = open(PCAP, 'rb').read(); off = 24
    while off + 16 <= len(d):
        sec, usec, incl, orig = struct.unpack_from('<IIII', d, off); p = d[off + 16:off + 16 + incl]; off += 16 + incl
        if len(p) < 27: continue
        hl = struct.unpack_from('<H', p, 0)[0]
        yield sec + usec / 1e6, p, hl


def _parse():
    ops = []; ctls = []; pend = {}
    for t, p, hl in _records():
        if struct.unpack_from('<H', p, 19)[0] != DEV: continue
        irp = struct.unpack_from('<Q', p, 2)[0]
        comp = p[16] & 1; ep = p[21]; tr = p[22]; data = p[hl:]
        if tr == 2:                                  # control
            stage = p[27]
            if stage == 0 and not comp and len(data) >= 8:
                bm, req, wv, wi, wl = struct.unpack_from('<BBHHH', data, 0)
                c = dict(t=t, bm=bm, req=req, wValue=wv, wIndex=wi, wLength=wl, data=bytes(data[8:]), tc=None)
                pend[irp] = c; ctls.append(c)
            elif irp in pend:
                c = pend[irp]
                if stage == 1 and data and not c['data']:
                    c['data'] = bytes(data)
                if comp and stage in (1, 3):
                    if c['bm'] & 0x80 and data: c['data'] = bytes(data)
                    c['tc'] = t
                    if stage == 3 or (c['bm'] & 0x80): pend.pop(irp, None)
            continue
        if ep == 0x01 and not comp:
            n = struct.unpack_from('<I', p, 23)[0]
            if n: ops.append((t, 'D', n, None))
        elif ep == 0x02 and not comp and len(data) % 4 == 0:
            for i in range(0, len(data), 4):
                v, a0, a1, op = data[i:i + 4]
                if op == 0x80: ops.append((t, 'W', a0 | a1 << 8, v))
                elif op == 0x81: ops.append((t, 'Q', a0 | a1 << 8, None))
        elif ep == 0x82 and comp:
            for i in range(0, len(data) - 3, 4):
                v, a0, a1, op = data[i:i + 4]
                if op == 0x81: ops.append((t, 'R', a0 | a1 << 8, v))
                else: ops.append((t, 'X', a0 | a1 << 8, data[i:i + 4]))   # anything else on EP 0x82
        elif ep == 0x81 and comp and data:
            ops.append((t, 'I', len(data), bytes(data)))
    return ops, ctls


_C = None


def _load():
    global _C
    if _C is None:
        os.makedirs(CACHE_DIR, exist_ok=True)
        cache = os.path.join(CACHE_DIR, 'opendtf-cap010-v2.pkl')
        st = os.stat(PCAP)
        if os.path.exists(cache):
            key, val = pickle.load(open(cache, 'rb'))
            if key == (st.st_size, int(st.st_mtime)): _C = val
        if _C is None:
            _C = _parse()
            pickle.dump(((st.st_size, int(st.st_mtime)), _C), open(cache, 'wb'), protocol=4)
    return _C


def all_ops(): return _load()[0]
def ctl(): return _load()[1]


def window(lo, hi):
    lo = T(lo) if isinstance(lo, str) else lo; hi = T(hi) if isinstance(hi, str) else hi
    return [o for o in all_ops() if lo <= o[0] <= hi]


def tap():
    out = []
    for ln in open(TAP, encoding='utf-8', errors='replace'):
        f = ln.split()
        if len(f) < 4 or f[1] not in ('C2S', 'S2C'): continue
        ts = datetime.datetime.fromisoformat(f[0]).timestamp()
        out.append((ts, f[1], bytes.fromhex(f[3])))
    return out


def events():
    """S2C 14 28 frames: (t, f32 at bytes 5..8, byte 11)."""
    return [(t, struct.unpack_from('<f', b, 5)[0], b[11]) for t, d, b in tap() if d == 'S2C' and b[:2] == b'\x14\x28']


def panel_lines():
    """(t, line, text) for each 0xEC wIndex-26 'WL' line frame."""
    for c in ctl():
        if c['req'] == 0xEC and not c['bm'] & 0x80 and c['wIndex'] == 26 and c['data'][:2] == b'WL':
            b = c['data']; yield c['t'], b[6], b[9:25].decode('latin-1')


def reads(addr, lo=None, hi=None):
    return [(t, v) for t, k, a, v in all_ops() if k == 'R' and a == addr and (lo is None or t >= lo) and (hi is None or t <= hi)]


def changes(addr):
    """[(t, old, new)] for every change of a read value."""
    out = []; last = None
    for t, v in reads(addr):
        if v != last: out.append((t, last, v)); last = v
    return out


if __name__ == '__main__':
    o = all_ops(); c = ctl()
    print(len(o), 'ops', clk(o[0][0]), clk(o[-1][0]), dict(collections.Counter(k for _, k, _, _ in o)))
    print(collections.Counter((x['bm'], x['req'], x['wValue'], x['wIndex']) for x in c))
