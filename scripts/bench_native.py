"""Reproducible Windows conversion A/B benchmark with scoped disposable output.
No real saves: input must be an explicitly provided, independently sanitized or
synthetic world. The input is read-only. Repetition alternates binaries A/B/B/A.
"""
import argparse,ctypes,json,os,subprocess,sys,tempfile,threading,time
from pathlib import Path
from ctypes import wintypes

class Mem(ctypes.Structure):
    _fields_=[("cb",wintypes.DWORD),("PageFaultCount",wintypes.DWORD),
        *[(k,ctypes.c_size_t) for k in ("PeakWorkingSetSize","WorkingSetSize",
        "QuotaPeakPagedPoolUsage","QuotaPagedPoolUsage","QuotaPeakNonPagedPoolUsage","QuotaNonPagedPoolUsage","PagefileUsage","PeakPagefileUsage","PrivateUsage")]]

def run(bin,src,target,edition,ver,jobs,limit,profile):
    cmd=[str(bin),"convert",str(src),str(target),"--to",edition,"--target-version",ver,
        "--jobs",str(jobs),"--compression","6","--no-players","--no-maps",
        "--no-entities","--no-block-entities","--no-ticks","--no-village-interests","--no-chunk-metadata"]
    if limit:cmd+=["--limit-chunks",str(limit)]
    env=dict(os.environ)
    if profile:env["WORLDPORT_PROFILE"]="1"
    else:env.pop("WORLDPORT_PROFILE",None)
    start=time.perf_counter()
    with subprocess.Popen(cmd,stdout=subprocess.PIPE,stderr=subprocess.PIPE,env=env) as proc:
        handle=wintypes.HANDLE(int(proc._handle))
        peak=0
        stop=threading.Event()
        def sampler():
            nonlocal peak
            while not stop.wait(.035):
                m=Mem();m.cb=ctypes.sizeof(m)
                if ctypes.windll.psapi.GetProcessMemoryInfo(handle,ctypes.byref(m),m.cb):
                    peak=max(peak,m.PeakWorkingSetSize)
        thread=threading.Thread(target=sampler);thread.start()
        try:out,err=proc.communicate(timeout=300)
        finally:stop.set();thread.join()
        elapsed=time.perf_counter()-start
        creation,exit,kern,user=[wintypes.FILETIME() for _ in range(4)]
        cpu=None
        if ctypes.windll.kernel32.GetProcessTimes(handle,*map(ctypes.byref,(creation,exit,kern,user))):
            def seconds(t):return ((t.dwHighDateTime<<32)|t.dwLowDateTime)/1e7
            cpu=seconds(kern)+seconds(user)
        if proc.returncode!=0:raise RuntimeError(err.decode("utf8","replace"))
        report=json.loads(out)
        return dict(wall_s=round(elapsed,3),peak_working_set_mib=round(peak/1048576,2),
            cpu_s=cpu,chunks=report["counters"]["chunks"],counters=report["counters"],
            profile=[line for line in err.decode("utf8","replace").splitlines() if line.startswith("profile:")],
            warnings=[(w["code"],w["key"],w["count"]) for w in report["warnings"]])
def main():
    p=argparse.ArgumentParser(description=__doc__)
    for arg in ("a","source","json","scratch"):p.add_argument("--"+arg,required=True,type=Path)
    p.add_argument("--b",type=Path)
    p.add_argument("--edition",default="java",choices=("java","bedrock"))
    p.add_argument("--version",default="26.4")
    p.add_argument("--jobs",type=int,default=4)
    p.add_argument("--limit",type=int,default=10000)
    p.add_argument("--repeat",type=int,default=1)
    p.add_argument("--profile",action="store_true");a=p.parse_args()
    if sys.platform!="win32":p.error("Windows process-memory counters required")
    a.scratch.mkdir(exist_ok=True,parents=True)
    rows=[]
    with tempfile.TemporaryDirectory(prefix="wp-ab-",dir=a.scratch) as scratch:
        seq=([("A",a.a),("B",a.b),("B",a.b),("A",a.a)] if a.b else [("A",a.a)])*a.repeat
        for i,(label,bin) in enumerate(seq):
            with tempfile.TemporaryDirectory(prefix=f"{i}-{label}-",dir=scratch) as folder:
                r=run(bin.resolve(strict=True),a.source.resolve(strict=True),Path(folder)/"output",a.edition,a.version,a.jobs,a.limit,a.profile)
                r["binary"]=label;rows.append(r)
                print(label,r["chunks"],r["wall_s"],r["peak_working_set_mib"],r["cpu_s"],r["profile"],flush=True)
                a.json.write_text(json.dumps(rows,indent=2),encoding="utf8")
if __name__=="__main__":main()
