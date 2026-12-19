#!/usr/bin/env python3
"""Front-panel text written by the host (vendor control request 0xEC, device found by ops.find_dev).
python3 panel.py [START END]    -> one line per change of a panel line (capture 005)
USBPcap control packets: 27-byte base header + 1 stage byte; stage 0 (setup) carries
the 8-byte setup packet, OUT data follows the setup in the same record or in stage 1."""
import struct, sys, os
sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from ops import PCAP, T, clk, all_ops
import ops as _ops

def panel_events(pcap=PCAP):
    global DEV
    all_ops(); DEV = _ops.DEV
    d = open(pcap, 'rb').read(); off = 24; out = []; pend = None
    while off + 16 <= len(d):
        sec, usec, incl, orig = struct.unpack('<IIII', d[off:off + 16]); p = d[off + 16:off + 16 + incl]; off += 16 + incl
        if len(p) < 28: continue
        hl = struct.unpack('<H', p[0:2])[0]
        if struct.unpack('<H', p[19:21])[0] != DEV or p[22] != 2: continue
        t = sec + usec / 1e6; stage = p[27]; data = p[hl:]
        if stage == 0 and len(data) >= 8:
            bm, req = data[0], data[1]
            if req == 0xEC and not bm & 0x80:
                body = data[8:]
                if body: out.append((t, body))
                else: pend = t
        elif stage == 1 and pend is not None and data:
            out.append((pend, data)); pend = None
    return out

def lines(pcap=PCAP):
    """(t, line_no, text) for each 0xEC payload '57 4c 1a 20 80 00 <line> 00 10' + 16 chars."""
    for t, b in panel_events(pcap):
        if len(b) >= 25 and b[:2] == b'WL':
            yield t, b[6], b[9:25].decode('latin-1').rstrip('\x00')
        else:
            yield t, -1, b.hex()

if __name__ == '__main__':
    lo = T(sys.argv[1]) if len(sys.argv) > 1 else 0
    hi = T(sys.argv[2]) if len(sys.argv) > 2 else 1e20
    last = {}
    for t, ln, s in lines():
        if not lo <= t <= hi: continue
        if last.get(ln) == s: continue
        last[ln] = s
        print(clk(t), ln, repr(s))
