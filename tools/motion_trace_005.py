import struct,sys,time,collections
d=open(sys.argv[1],'rb').read(); off=24
T=lambda s: time.mktime(time.strptime('2026-12-18 '+s,'%Y-%m-%d %H:%M:%S'))
lo,hi=T(sys.argv[2]),T(sys.argv[3])
def clk(t): return time.strftime('%M:%S',time.localtime(t))+('%.3f'%(t%1))[1:]
MOT=set(range(0x4050,0x4060))|set(range(0x4080,0x40a5))|{0x400b,0x40c0,0x40c1,0x40c2}|set(range(0x40b0,0x40c0))|{0x401e,0x401f,0x4134,0x4135,0x4136,0x4137,0x4130,0x4131,0x4132,0x4133}
regs={}; rows=[]; pend=collections.defaultdict(list)
while off+16<=len(d):
    sec,usec,incl,orig=struct.unpack('<IIII',d[off:off+16]); p=d[off+16:off+16+incl]; off+=16+incl
    t=sec+usec/1e6
    if not lo<=t<hi: continue
    hl=struct.unpack('<H',p[0:2])[0]; dev=struct.unpack('<H',p[19:21])[0]
    if dev!=4: continue
    ep=p[21]; comp=p[16]&1; data=p[hl:]
    if ep==1 and not comp and struct.unpack('<I',p[23:27])[0]>0: rows.append((t,'DATA %d'%struct.unpack('<I',p[23:27])[0]))
    if ep==2 and not comp and len(data)%4==0:
        ws=[]
        for i in range(0,len(data),4):
            v,a0,a1,op=data[i:i+4]; a=a0|a1<<8
            if op==0x80 and a in MOT: ws.append((a,v))
        if ws: rows.append((t,'W '+' '.join(f'{a:04x}={v:02x}' for a,v in ws)))
    if ep==0x82 and comp:
        for i in range(0,len(data)-3,4):
            v,a0,a1,op=data[i:i+4]; a=a0|a1<<8
            if op==0x81 and a in (0x417c,0x417d,0x417e,0x417f):
                regs[a]=v
                if a==0x417f:
                    pos=struct.unpack('<i',bytes(regs.get(x,0) for x in (0x417c,0x417d,0x417e,0x417f)))[0]
                    if rows and rows[-1][1].startswith('POS') : rows[-1]=(t,f'POS {pos}')
                    else: rows.append((t,f'POS {pos}'))
for t,r in rows[:int(sys.argv[4]) if len(sys.argv)>4 else 80]: print(clk(t), r)
