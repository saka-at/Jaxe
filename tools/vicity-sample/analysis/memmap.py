import ctypes as C, ctypes.wintypes as W, sys, collections, subprocess
k=C.WinDLL('kernel32',use_last_error=True); psapi=C.WinDLL('psapi')
class MBI(C.Structure):
    _fields_=[('BaseAddress',C.c_void_p),('AllocationBase',C.c_void_p),('AllocationProtect',W.DWORD),('PartitionId',W.WORD),('RegionSize',C.c_size_t),('State',W.DWORD),('Protect',W.DWORD),('Type',W.DWORD)]
pid=int(sys.argv[1])
h=k.OpenProcess(0x0400|0x0010,False,pid)
k.VirtualQueryEx.argtypes=[W.HANDLE,C.c_void_p,C.POINTER(MBI),C.c_size_t]
psapi.GetMappedFileNameW.argtypes=[W.HANDLE,C.c_void_p,W.LPWSTR,W.DWORD]
addr=0;m=MBI()
tot=collections.Counter();alloc=collections.defaultdict(int);names=collections.Counter();big=[]
while k.VirtualQueryEx(h,addr,C.byref(m),C.sizeof(m)):
    sz=m.RegionSize
    if m.State==0x1000:
        t={0x20000:'private',0x40000:'mapped',0x1000000:'image'}.get(m.Type,'?')
        tot[t]+=sz
        if t=='private': alloc[m.AllocationBase or 0]+=sz
        if t in('mapped','image'):
            buf=C.create_unicode_buffer(520)
            n=psapi.GetMappedFileNameW(h,m.BaseAddress,buf,520)
            nm=buf.value.split(chr(92))[-1] if n else '(pagefile-backed section)'
            names[(t,nm)]+=sz
        if (m.BaseAddress or 0) < (1<<32): tot['below 4 GiB ('+t+')']+=sz
    elif m.State==0x2000: tot['reserved']+=sz
    addr=(m.BaseAddress or 0)+sz
    if addr>=(1<<47): break
MB=1<<20
for k2,v in tot.most_common(): print(f"{k2:30s} {v/MB:10.0f} MB")
print("private by allocation size:")
buckets=collections.Counter();cnt=collections.Counter()
for b,v in alloc.items():
    key='>=1 GiB' if v>=1<<30 else '>=256 MiB' if v>=256*MB else '>=64 MiB' if v>=64*MB else '>=16 MiB' if v>=16*MB else '>=1 MiB' if v>=MB else '<1 MiB'
    buckets[key]+=v;cnt[key]+=1
for k2,v in buckets.most_common(): print(f"  {k2:12s} {v/MB:9.0f} MB in {cnt[k2]} allocations")
print("largest private allocations:")
for b,v in sorted(alloc.items(),key=lambda x:-x[1])[:15]: print(f"  {b:#x} {v/MB:8.0f} MB")
print("mapped/image:")
for k2,v in names.most_common(15): print(f"  {k2[0]:7s} {k2[1]:40s} {v/MB:8.0f} MB")
