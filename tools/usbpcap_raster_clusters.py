import struct, sys, collections, time
d=open(sys.argv[1],'rb').read(); off=24; ev=[]
while off+16<=len(d):
    sec,usec,incl,orig=struct.unpack('<IIII',d[off:off+16]); p=d[off+16:off+16+incl]; off+=16+incl
    hl=struct.unpack('<H',p[0:2])[0]; dev=struct.unpack('<H',p[19:21])[0]
    if dev!=4: continue
    ev.append((sec+usec/1e6, p[21], p[16]&1, struct.unpack('<I',p[23:27])[0], p[hl:]))
def clk(t): return time.strftime('%H:%M:%S',time.localtime(t))+('%.3f'%(t%1))[1:]
# cluster ep01 non-zero submits
e1=[(t,dl,data) for t,ep,comp,dl,data in ev if ep==0x01 and not comp and dl>0]
clusters=[]
for t,dl,data in e1:
    if clusters and t-clusters[-1][-1][0]<8: clusters[-1].append((t,dl,data))
    else: clusters.append([(t,dl,data)])
for c in clusters:
    tot=sum(x[1] for x in c)
    print(f'{clk(c[0][0])} → {clk(c[-1][0])}  n={len(c):4d} total={tot:>11,} sizes={collections.Counter(x[1] for x in c).most_common(4)}')
