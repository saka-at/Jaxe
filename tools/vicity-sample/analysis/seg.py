import sys, csv, re, datetime, statistics as st, os
def seg_times(d):
    s=[];
    for line in open(os.path.join(d,'gate-lines.txt'),encoding='utf-8',errors='replace'):
        m=re.match(r'(\S+)Z\s+INFO gate.ps1: segment (\S+) (starts|ends)',line)
        if m:
            t=datetime.datetime.fromisoformat(m.group(1)).replace(tzinfo=datetime.timezone.utc).timestamp()*1000
            s.append((m.group(2),m.group(3),t))
    out=[];cur={}
    for name,kind,t in s:
        if kind=='starts': cur[name]=t
        else: out.append((name,cur.pop(name),t))
    return out
def rows(d):
    return list(csv.DictReader(open(os.path.join(d,'perf.csv'),encoding='utf-8')))
cols=sys.argv[2].split(',') if len(sys.argv)>2 else ['fps','frame_ms','draws','card_busy_pct','card_idle_ms','card_idle_behind_vicity_ms','card_idle_title_ms','submit_stood_ms','card_both_queues_ms','graphics_waits_compute_ms','compute_waits_graphics_ms','process_cpu_pct','submit_pct','ram_private_mb','ram_commit_mb','vram_used_mb','shared_used_mb']
d=sys.argv[1]; R=rows(d)
for name,a,b in seg_times(d):
    sel=[r for r in R if a<=float(r['unix_ms'])<=b]
    print(f"segment {name}: {len(sel)} rows")
    for c in cols:
        v=[float(r[c]) for r in sel if r.get(c) not in (None,'')]
        if v: print(f"  {c:28s} median {st.median(v):9.2f}  mean {st.mean(v):9.2f}  min {min(v):9.2f} max {max(v):9.2f}")
