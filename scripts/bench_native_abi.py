"""Measure the exact loaded A/B DLLs, not a statically linked CLI.
Uses the opt-in native integration-test driver and isolated disposable targets.
"""
import argparse, ctypes, json, os, subprocess, tempfile, time, threading
from ctypes import wintypes
from pathlib import Path
from bench_native import Mem

def main():
    p=argparse.ArgumentParser(description=__doc__)
    for n in ("driver","a","b","source","scratch","json"):
        p.add_argument("--"+n,required=True,type=Path)
    a=p.parse_args();rows=[]
    for i,(label,dll) in enumerate([("A",a.a),("B",a.b),("B",a.b),("A",a.a)]):
        with tempfile.TemporaryDirectory(prefix="worldport-abi-ab-",dir=a.scratch) as temp:
            out=Path(temp)/"result"
            env=dict(os.environ,WORLDPORT_ABI_TEST_DLL=str(dll.resolve(strict=True)),
                WORLDPORT_ABI_BENCH_SOURCE=str(a.source.resolve(strict=True)),WORLDPORT_ABI_BENCH_TARGET=str(out))
            start=time.perf_counter()
            with subprocess.Popen([str(a.driver.resolve(strict=True)),"--ignored","--exact","actual_dll_benchmark","--nocapture"],
                                 env=env,stdout=subprocess.PIPE,stderr=subprocess.STDOUT) as proc:
                peak=[0];stop=threading.Event()
                def sample():
                    handle=wintypes.HANDLE(int(proc._handle))
                    while not stop.wait(.035):
                        m=Mem();m.cb=ctypes.sizeof(m)
                        if ctypes.windll.psapi.GetProcessMemoryInfo(handle,ctypes.byref(m),m.cb):
                            peak[0]=max(peak[0],m.PeakWorkingSetSize)
                thread=threading.Thread(target=sample);thread.start()
                try:stdout,_=proc.communicate(timeout=180)
                finally:stop.set();thread.join()
                if proc.returncode:raise RuntimeError(stdout.decode('utf8','replace'))
                c,e,k,u=[wintypes.FILETIME() for _ in range(4)]
                def seconds(t):return ((t.dwHighDateTime<<32)|t.dwLowDateTime)/1e7
                cpu=seconds(k)+seconds(u) if ctypes.windll.kernel32.GetProcessTimes(wintypes.HANDLE(int(proc._handle)),*map(ctypes.byref,(c,e,k,u))) else None
                r=json.loads(next(line[len("WP_ABI_BENCH "):] for line in stdout.decode('utf8','replace').splitlines() if line.startswith("WP_ABI_BENCH ")))
                r.update(binary=label,process_wall_s=round(time.perf_counter()-start,3),
                    cpu_s=cpu,peak_working_set_mib=round(peak[0]/1048576,2))
                rows.append(r);print(r,flush=True);a.json.write_text(json.dumps(rows,indent=2),encoding="utf8")
if __name__=="__main__":main()
