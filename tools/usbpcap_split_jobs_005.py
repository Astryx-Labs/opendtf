import struct, sys, time, collections, pickle
d=open(sys.argv[1],'rb').read(); off=24; ev=[]
while off+16<=len(d):
    sec,usec,incl,orig=struct.unpack('<IIII',d[off:off+16]); p=d[off+16:off+16+incl]; off+=16+incl
    hl=struct.unpack('<H',p[0:2])[0]; dev=struct.unpack('<H',p[19:21])[0]
    if dev!=4: continue
    ev.append((sec+usec/1e6, p[21], p[16]&1, struct.unpack('<I',p[23:27])[0], bytes(p[hl:])))
def T(s): return time.mktime(time.strptime('2026-12-18 '+s[:8],'%Y-%m-%d %H:%M:%S'))+float('0'+s[8:])
jobs={'strip':('13:18:14.9','13:18:43.8'),'t00':('13:19:01.1','13:23:49.0'),
 't01':('13:25:21.0','13:25:29.8'),'t02':('13:26:06.1','13:26:15.0'),'t03':('13:26:51.2','13:27:00.2'),
 't04':('13:27:36.3','13:27:45.7'),'t05':('13:28:23.8','13:28:33.1'),'t06':('13:29:09.9','13:29:19.1'),
 't07':('13:29:55.0','13:30:04.5'),'t08':('13:30:40.1','13:30:48.5'),'t09':('13:31:25.2','13:31:33.7'),
 't10':('13:32:10.3','13:32:21.2'),'t11':('13:32:55.4','13:33:09.4'),'t12':('13:33:40.5','13:33:50.0'),
 't13':('13:34:25.7','13:34:34.3'),'nozzle':('13:35:25.6','13:35:38.1'),'clean':('13:35:46.5','13:36:21.9')}
out={}
for k,(a,b) in jobs.items():
    lo,hi=T(a)-1.5,T(b)+1.5
    w=[e for e in ev if lo<=e[0]<=hi]
    ep1=[e[4] for e in w if e[1]==0x01 and not e[2] and e[3]>0]
    regs=[e for e in w if e[1]==0x02 and not e[2]]
    out[k]=(w,ep1)
    tot=sum(len(x) for x in ep1); nz=sum(sum(1 for b in x if b) for x in ep1)
    print(f'{k:7s} ep01 urbs={len(ep1):3d} bytes={tot:>10,} nonzero={nz:>8,} sizes={[len(x) for x in ep1][:6]} regops={sum(len(e[4])//4 for e in regs)}')
pickle.dump(out,open(sys.argv[2],'wb'))
