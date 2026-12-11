import sys,re,collections
log,start,end=sys.argv[1],sys.argv[2],sys.argv[3]
ansi=re.compile(r'\x1b\[[0-9;]*m')
tot=collections.defaultdict(float);n=0;gq=0;cq=0;kinds=0
progs=collections.defaultdict(float)
for line in open(log,encoding='utf-8',errors='replace'):
    line=ansi.sub('',line)
    ts=line[:27]
    if not (start<=ts<=end): continue
    if "the card's time by what ran" not in line: continue
    n+=1
    m=re.search(r'graphics queue ([\d.]+) ms in (\d+) kinds, compute queue ([\d.]+) ms',line)
    gq+=float(m.group(1));cq+=float(m.group(3));kinds+=int(m.group(2))
    body=line.split('the longest stretch in ms): ',1)[1]
    heavy,_,pr=body.partition('; the draws of all pipelines')
    for item in heavy.split('; '):
        mm=re.match(r'(.*) ([\d.]+) \(([\d.]+), ([\d.]+)\)$',item.strip())
        if mm: tot[mm.group(1)]+=float(mm.group(2))
    for item in pr.split(': ',1)[-1].split('; '):
        mm=re.match(r'(.*) ([\d.]+)$',item.strip())
        if mm: progs[mm.group(1)]+=float(mm.group(2))
print(f"{n} lines; graphics queue {gq/n:.2f} ms/frame, compute {cq/n:.2f}, kinds {kinds/n:.0f}")
for k,v in sorted(tot.items(),key=lambda x:-x[1])[:40]: print(f"  {v/n:7.3f}  {k}")
print("programs:")
for k,v in sorted(progs.items(),key=lambda x:-x[1])[:15]: print(f"  {v/n:7.3f}  {k}")
