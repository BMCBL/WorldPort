"""Run a fresh conversion of a *sanitized terrain fixture* in an isolated vanilla Java server.
Pair its source-probe stdout from core/tests/terrain_probe.rs with its Bedrock fixture.
Never set the server's level-name to an existing or personal save.
"""
import argparse
from pathlib import Path
import json
import shutil
import subprocess
import tempfile
from types import SimpleNamespace

from headless_roundtrip import run_server

def main():
    p=argparse.ArgumentParser(description=__doc__)
    for n in ("fixture","probes","java","jar","eula","cli"):
        p.add_argument("--"+n,required=True,type=lambda arg:Path(arg).resolve(strict=True))
    p.add_argument("--version",default="26.4")
    a=p.parse_args()
    if "eula=true" not in a.eula.read_text().lower().splitlines():
        p.error("Supply an existing accepted EULA.")
    markers=[]
    for ln in a.probes.read_text(encoding="utf-8").splitlines():
        if ln.startswith("WP_SOURCE_PROBE "):
            _,x,y,z,block=ln.split()
            if not all(c.isalnum() or c in "_:" for c in block):
                p.error("Invalid registry name in expected probe.")
            markers.append((int(x),int(y),int(z),block))
    if not markers or len({(x,y,z) for x,y,z,b in markers})!=len(markers):
        p.error("Missing or duplicate source probes.")
    with tempfile.TemporaryDirectory(prefix="wp-verify-source-terrain-") as path:
        tmp=Path(path)
        shutil.copyfile(a.eula,tmp/"eula.txt")
        r=subprocess.run([a.cli,"convert",a.fixture,tmp/"result","--to","java","--target-version",a.version],
                         capture_output=True,encoding="utf8",errors="replace",check=True,timeout=160)
        chunks=json.loads(r.stdout)["counters"]["chunks"]
        run_server(SimpleNamespace(java=str(a.java),jar=str(a.jar)),tmp,"result",True,markers)
        print(f"{chunks} imported chunks, {len(markers)}/{len(markers)} independent source-coordinate checks; vanilla {a.version} saved and stopped.")
if __name__=="__main__": main()
