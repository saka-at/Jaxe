import sys,re,os,glob
ansi=re.compile(r'\x1b\[[0-9;]*m')
for d in sys.argv[1:]:
    segs=[];cur={}
    for line in open(os.path.join(d,'gate-lines.txt'),encoding='utf-8',errors='replace'):
        m=re.match(r'(\S+)Z\s+INFO gate.ps1: segment (\S+) (starts|ends)',line)
        if m:
            if m.group(3)=='starts': cur[m.group(2)]=m.group(1)
            else: segs.append((cur.pop(m.group(2)),m.group(1)))
    n=0;longest=0;summed=0;comp=0;lines=0;drops=0
    for line in open(os.path.join(d,'vicity.log'),encoding='utf-8',errors='replace'):
        line=ansi.sub('',line);ts=line[:26]
        if not any(a<ts<=b for a,b in segs): continue
        m=re.search(r"waits for a pipeline not made yet over these frames: (\d+) \((\d+) for a compute pipeline\), the longest ([\d.]+) ms, ([\d.]+) ms summed",line)
        if m:
            n+=int(m.group(1));comp+=int(m.group(2));longest=max(longest,float(m.group(3)));summed+=float(m.group(4));lines+=1
        m=re.search(r"not run by the layer in the last .*?in all: (.*)",line)
        if m:
            drops+=sum(int(x) for x in re.findall(r'\b(\d+) \(pipeline being made',m.group(1)))
    print(f"{os.path.basename(d)[16:]:20s} pipeline waits {n:4d} (compute {comp}) longest {longest:6.1f} ms, summed {summed:7.1f} ms over {lines*5} s; draws/dispatches skipped for a pipeline being made {drops}")
