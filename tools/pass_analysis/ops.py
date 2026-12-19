#!/usr/bin/env python3
"""Parse a USBPcap capture into a flat register-op / data timeline for device 4.

ops(pcap, lo, hi) -> list of (t, kind, addr, val)
  kind 'W'  register write (EP 0x02, op 0x80)
  kind 'R'  register read reply (EP 0x82 completion, op 0x81) -> val = register value
  kind 'D'  EP 0x01 bulk OUT submission, addr = length, val = bytes
"""
import struct, time, pickle, os, sys

PCAP = os.path.join(os.environ.get('OPENDTF_CAPTURES', 'captures-data'), '005', 'usb-005-20261218-131644.pcap')
PCAP = os.environ.get('OPENDTF_PCAP', PCAP)
# parsed-op cache lives next to the capture (keeps the repo free of capture data)
CACHE = os.environ.get('OPENDTF_OPS_CACHE', os.path.splitext(PCAP)[0] + '.ops.pkl')

def T(s):
    return time.mktime(time.strptime('2026-12-18 ' + s[:8], '%Y-%m-%d %H:%M:%S')) + float('0' + s[8:])

def clk(t):
    return time.strftime('%H:%M:%S', time.localtime(t)) + ('%.3f' % (t % 1))[1:]

def all_ops(pcap=PCAP):
    if os.path.exists(CACHE):
        return pickle.load(open(CACHE, 'rb'))
    d = open(pcap, 'rb').read(); off = 24; out = []
    while off + 16 <= len(d):
        sec, usec, incl, orig = struct.unpack('<IIII', d[off:off + 16]); p = d[off + 16:off + 16 + incl]; off += 16 + incl
        if len(p) < 27: continue
        hl = struct.unpack('<H', p[0:2])[0]
        if struct.unpack('<H', p[19:21])[0] != 4: continue
        t = sec + usec / 1e6; ep = p[21]; comp = p[16] & 1; data = p[hl:]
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
    pickle.dump(out, open(CACHE, 'wb'))
    return out

def window(lo, hi, pcap=PCAP):
    lo = T(lo) if isinstance(lo, str) else lo; hi = T(hi) if isinstance(hi, str) else hi
    return [o for o in all_ops(pcap) if lo <= o[0] <= hi]

if __name__ == '__main__':
    ops = all_ops()
    print(len(ops), clk(ops[0][0]), clk(ops[-1][0]))
