import ctypes, struct, time, sys
ntdll=ctypes.WinDLL('ntdll')
def snap(name):
    size=16<<20; buf=ctypes.create_string_buffer(size); need=ctypes.c_ulong()
    st=ntdll.NtQuerySystemInformation(5,buf,size,ctypes.byref(need))
    assert st==0, hex(st & 0xffffffff)
    b=buf.raw; off=0; out={}
    while True:
        nxt,n=struct.unpack_from('<II',b,off)
        nlen,nmax,npad,nptr=struct.unpack_from('<HHIQ',b,off+0x38)
        pid=struct.unpack_from('<Q',b,off+0x50)[0]
        pname=ctypes.wstring_at(nptr,nlen//2) if nptr else ''
        if pname.lower()==name:
            for i in range(n):
                t=off+0x100+i*0x50
                kt,ut=struct.unpack_from('<qq',b,t)
                tid=struct.unpack_from('<Q',b,t+0x30)[0]
                cs,state,wr=struct.unpack_from('<III',b,t+0x40)
                out[tid]=(kt,ut,cs)
        if nxt==0: break
        off+=nxt
    return out
a=snap('vicity-engine.exe'); t0=time.time(); time.sleep(float(sys.argv[1])); b=snap('vicity-engine.exe'); dt=time.time()-t0
rows=[]
for tid,(kt,ut,cs) in b.items():
    if tid in a:
        k=(kt-a[tid][0])/1e7/dt*100; u=(ut-a[tid][1])/1e7/dt*100; c=(cs-a[tid][2])/dt
        rows.append((k+u,k,u,c,tid))
rows.sort(reverse=True)
print('tid      cpu%%  kernel%%  user%%  ctxsw/s   (over %.1f s)'%dt)
for r in rows[:30]: print('%6d  %6.1f  %6.1f  %6.1f  %8.0f'%(r[4],r[0],r[1],r[2],r[3]))
print('total ctx switches/s %.0f, total cpu %.1f%% of a core, kernel %.1f%%'%(sum(r[3] for r in rows),sum(r[0] for r in rows),sum(r[1] for r in rows)))
