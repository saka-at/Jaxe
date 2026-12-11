import sys,csv,re,datetime,os,glob,statistics as st
sys.path.insert(0,os.path.dirname(__file__))
def t(s): return datetime.datetime.fromisoformat(s).replace(tzinfo=datetime.timezone.utc).timestamp()*1000
def bounds(d,mode):
    segs=[];play=None;end=None;cur={}
    for line in open(os.path.join(d,'gate-lines.txt'),encoding='utf-8',errors='replace'):
        m=re.match(r'(\S+)Z\s+INFO gate.ps1: (.*)',line)
        if not m: continue
        ts,msg=t(m.group(1)),m.group(2)
        if msg.startswith('play clock starts'): play=ts
        if msg.startswith('measurement ends'): end=ts
        mm=re.match(r'segment (\S+) (starts|ends)',msg)
        if mm:
            if mm.group(2)=='starts': cur[mm.group(1)]=ts
            else: segs.append((cur.pop(mm.group(1)),ts))
    if mode=='play': return [(play,end)]
    return segs
def frames(d,mode):
    R=list(csv.DictReader(open(os.path.join(d,'perf.csv'),encoding='utf-8')))
    out=[];extra=[]
    for a,b in bounds(d,mode):
        for r in R:
            u=float(r['unix_ms'])
            if a<=u<=b and r['presents_us']:
                f=[int(x)/1000 for x in r['presents_us'].split()]
                out+=f
                if any(x>50 for x in f): extra.append((round((u-a)/1000,1),max(f),r['pipelines_making'],r['shader_cache_misses'],r['ram_private_mb'],r['draws']))
    return out,extra
def q(v,p):
    v=sorted(v);return v[min(len(v)-1,int(p*len(v)))]
mode=sys.argv[1]
for d in sys.argv[2:]:
    f,extra=frames(d,mode)
    if not f: print(os.path.basename(d),'no frames');continue
    tot=sum(f)
    print(f"{os.path.basename(d)[16:]:22s} frames {len(f):6d} avg {1000*len(f)/tot:5.1f} fps  1%low {1000/q(f,0.99):5.1f}  0.1%low {1000/q(f,0.999):5.1f}  >25 {sum(x>25 for x in f):4d} >33 {sum(x>33.3 for x in f):4d} >50 {sum(x>50 for x in f):3d} >100 {sum(x>100 for x in f):3d}  max {max(f):6.1f} ms")
    for e in extra[:12]: print("      spike at",e[0],"s: max",e[1],"ms pipelines_making",e[2],"misses",e[3],"private",e[4],"draws",e[5])
