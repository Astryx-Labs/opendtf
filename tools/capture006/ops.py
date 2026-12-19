#!/usr/bin/env python3
"""Capture-006 parser (adapted from ../pass_analysis/ops.py).

Differences from the capture-005 version:
  * the capture path defaults to capture 006 (override with OPENDTF_PCAP);
  * the device address is found from the capture itself: the device whose GET_DESCRIPTOR(device)
    reply carries VID 04b4 / PID 00f1, falling back to the device with the most EP 0x02 traffic
    (override with OPENDTF_DEV);
  * the parsed-op cache goes to OPENDTF_OPS_CACHE or the scratch dir, never next to the capture;
  * `ctl()` returns the control transfers (vendor requests 0xE2/E3/EC/ED, descriptors).

all_ops() -> list of (t, kind, addr, val)
  'W' register write (EP 0x02, op 0x80), 'Q' read request (op 0x81),
  'R' read reply (EP 0x82 completion, op 0x81), 'D' EP 0x01 bulk OUT submission (addr = length).
"""
import struct, time, pickle, os, collections

PCAP = os.environ.get('OPENDTF_PCAP',
                      os.path.join(os.environ.get('OPENDTF_CAPTURES', 'captures-data'), '006/usb-006-20261218-185055.pcap'))
_SCR = os.environ.get('TMPDIR', '/tmp')
CACHE = os.environ.get('OPENDTF_OPS_CACHE',
                       os.path.join(_SCR, 'opendtf-' + os.path.basename(os.path.splitext(PCAP)[0]) + '.ops.pkl'))

def T(s):
    return time.mktime(time.strptime('2026-12-18 ' + s[:8], '%Y-%m-%d %H:%M:%S')) + float('0' + s[8:])

def clk(t):
    ms = int(round((t % 1) * 1000))
    s = int(t) + (1 if ms == 1000 else 0)
    return time.strftime('%H:%M:%S', time.localtime(s)) + '.%03d' % (ms % 1000)

def records(pcap=PCAP):
    d = open(pcap, 'rb').read(); off = 24
    while off + 16 <= len(d):
        sec, usec, incl, orig = struct.unpack('<IIII', d[off:off + 16]); p = d[off + 16:off + 16 + incl]; off += 16 + incl
        if len(p) < 27: continue
        hl = struct.unpack('<H', p[0:2])[0]
        yield dict(t=sec + usec / 1e6, dev=struct.unpack('<H', p[19:21])[0], ep=p[21], tr=p[22],
                   comp=p[16] & 1, hdr=p[:hl], data=p[hl:], p=p)

def find_dev(pcap=PCAP):
    if 'OPENDTF_DEV' in os.environ: return int(os.environ['OPENDTF_DEV'])
    vidpid = collections.Counter(); ep2 = collections.Counter()
    for r in records(pcap):
        d = r['data']
        if r['tr'] == 2 and len(d) >= 18 and d[0] == 18 and d[1] == 1 and d[8:12] == bytes.fromhex('b404f100'):
            vidpid[r['dev']] += 1
        if r['ep'] == 0x02: ep2[r['dev']] += 1
    if vidpid: return vidpid.most_common(1)[0][0]
    return ep2.most_common(1)[0][0]

DEV = None
PCAP005 = os.environ.get('OPENDTF_PCAP005',
                         os.path.join(os.environ.get('OPENDTF_CAPTURES', 'captures-data'), '005/usb-005-20261218-131644.pcap'))

def _cache(pcap):
    if pcap == PCAP: return CACHE
    return os.path.join(_SCR, 'opendtf-' + os.path.basename(os.path.splitext(pcap)[0]) + '.ops.pkl')

def all_ops(pcap=PCAP, dev=None):
    """Ops of the printer in `pcap` (device auto-detected unless `dev` is given). Cached per capture."""
    global DEV
    cache = _cache(pcap)
    if os.path.exists(cache):
        dv, out = pickle.load(open(cache, 'rb'))
        if dev is None or dev == dv:
            if pcap == PCAP: DEV = dv
            return out
    dv = dev if dev is not None else find_dev(pcap)
    out = []
    for r in records(pcap):
        if r['dev'] != dv: continue
        t, ep, comp, data, p = r['t'], r['ep'], r['comp'], r['data'], r['p']
        if ep == 0x01 and not comp:
            n = struct.unpack('<I', p[23:27])[0]
            if n: out.append((t, 'D', n, data))
        elif ep == 0x02 and not comp and len(data) % 4 == 0:
            for i in range(0, len(data), 4):
                v, a0, a1, op = data[i:i + 4]
                if op == 0x80: out.append((t, 'W', a0 | a1 << 8, v))
                elif op == 0x81: out.append((t, 'Q', a0 | a1 << 8, None))
        elif ep == 0x82 and comp:
            for i in range(0, len(data) - 3, 4):
                v, a0, a1, op = data[i:i + 4]
                if op == 0x81: out.append((t, 'R', a0 | a1 << 8, v))
    if dev is None or pcap != PCAP:   # an explicit device on the main capture is never cached
        if pcap == PCAP: DEV = dv
        pickle.dump((dv, out), open(cache, 'wb'))
    return out

def ops005():
    """Capture 005 (device 4), for comparisons."""
    return all_ops(PCAP005, dev=4)

def window(lo, hi, pcap=PCAP):
    lo = T(lo) if isinstance(lo, str) else lo; hi = T(hi) if isinstance(hi, str) else hi
    return [o for o in all_ops(pcap) if lo <= o[0] <= hi]

if __name__ == '__main__':
    ops = all_ops()
    print('device', DEV, len(ops), 'ops', clk(ops[0][0]), clk(ops[-1][0]))
    c = collections.Counter(k for _, k, _, _ in ops); print(dict(c))
