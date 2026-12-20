#!/usr/bin/env python3
"""Mid-job maintenance across all captures: when did the vendor driver stop a job to clean?

Scans every $OPENDTF_CAPTURES/0*/usb-*.pcap (printer = any device answering VID 04b4 / PID 00f1), and prints per
capture: job starts (4008=51), armed passes per burst (away / home-ward), pump periods (401E=02 .. 00) and every
X move with divider 45 503 527 (the park the driver uses before a mid-job clean; it is also used before a film cut,
so a mid-job clean = that park followed by a 0.33 s pump). Analysis only; reads files, never USB. ~30 s for 2.5 GB.
python3 -I history12.py [capture ...]
"""
import struct, mmap, sys, os, glob, datetime
TZ = datetime.timezone(datetime.timedelta(hours=-6))
CAPS = os.environ.get('OPENDTF_CAPTURES', 'captures-data')


def clk(t):
    return datetime.datetime.fromtimestamp(t, TZ).strftime('%m-%d %H:%M:%S.%f')[:18]


def scan(path):
    f = open(path, 'rb'); d = mmap.mmap(f.fileno(), 0, access=mmap.ACCESS_READ)
    off = 24; L = len(d); devs = set(); ev = []; acc = {}; pon = None
    while off + 16 <= L:
        sec, usec, incl, orig = struct.unpack_from('<IIII', d, off); s = off + 16; off = s + incl
        if incl < 27: continue
        dev = struct.unpack_from('<H', d, s + 19)[0]; hl = struct.unpack_from('<H', d, s)[0]; t = sec + usec / 1e6
        if d[s + 22] == 2:
            data = d[s + hl:off]
            if len(data) >= 18 and data[0] == 18 and data[1] == 1 and data[8:12] == b'\xb4\x04\xf1\x00': devs.add(dev)
            continue
        if dev not in devs or d[s + 21] != 0x02 or d[s + 16] & 1: continue
        data = d[s + hl:off]
        if len(data) % 4: continue
        for i in range(0, len(data), 4):
            v, a0, a1, op = data[i:i + 4]
            if op != 0x80: continue
            a = a0 | a1 << 8
            if 0x405c <= a <= 0x405f:
                acc[a - 0x405c] = v
                if len(acc) == 4:
                    if sum(acc[j] << (8 * j) for j in range(4)) == 45503527: ev.append((t, 'park 400/45503527'))
                    acc = {}
            elif a == 0x4008 and v == 0x51: ev.append((t, 'job start/end 4008=51'))
            elif a == 0x401e:
                if v == 2: pon = t
                elif pon: ev.append((pon, 'pump %.2f s' % (t - pon))); pon = None
            elif a == 0x410b and v in (0x11, 0x01): ev.append((t, 'A' if v == 0x11 else 'H'))
    return sorted(ev)


if __name__ == '__main__':
    sel = sys.argv[1:] or sorted(os.path.basename(p) for p in glob.glob(os.path.join(CAPS, '0*')))
    for cap in sel:
        for path in sorted(glob.glob(os.path.join(CAPS, cap, 'usb-*.pcap'))):
            print('==', cap, os.path.basename(path))
            na = nh = 0
            for t, e in scan(path):
                if e in ('A', 'H'):
                    na += 1; nh += e == 'H'; continue
                if na: print('     %d passes (%d home-ward)' % (na, nh)); na = nh = 0
                print('  ', clk(t), e)
            if na: print('     %d passes (%d home-ward)' % (na, nh))
