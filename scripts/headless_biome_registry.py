"""Probe version-aware loss and preservation using independent wire fixtures and vanilla."""
import argparse,json,os,shutil,subprocess,tempfile
from pathlib import Path
from types import SimpleNamespace
from headless_roundtrip import run_server

def main():
    p=argparse.ArgumentParser(description=__doc__)
    for n in ["jar","java","eula","cli","fixture"]:
        p.add_argument("--"+n,type=lambda x:Path(x).resolve(strict=True),required=True)
    p.add_argument("--version",choices=["1.21.8","26.4"],required=True);a=p.parse_args()
    if "eula=true" not in a.eula.read_text().lower().splitlines():p.error("previously accepted EULA required")
    with tempfile.TemporaryDirectory(prefix="wp-registry-version-") as d:
        root=Path(d);shutil.copyfile(a.eula,root/"eula.txt")
        subprocess.run([a.fixture,"--exact","--ignored","make_versioned_biome_probe"],
                       env=dict(os.environ,WORLDPORT_BIOME_FIXTURE=str(root/"source")),check=True)
        r=subprocess.run([a.cli,"convert",root/"source",root/"target","--to","java","--target-version",a.version,"--jobs","2"],
                         capture_output=True,encoding="utf8",errors="replace",check=True)
        report=json.loads(r.stdout);warnings=json.dumps(report["warnings"])
        old=a.version=="1.21.8"
        if old and ("ice_caves" not in warnings or "frozen_peaks" not in warnings or "dappled_forest" not in warnings):
            raise RuntimeError(f"Expected explicit biome replacements: {warnings[:2400]}")
        if not old and any(k in warnings for k in ("ice_caves","dappled_forest")):raise RuntimeError(warnings[:2400])
        checks=[(8,72,8,"frozen_peaks" if old else "ice_caves"),
                (72,72,8,"forest" if old else "dappled_forest"),(-56,72,8,"desert")]
        blocks=[(x,y,z,"emerald_block") for x,y,z,_ in checks]
        run_server(SimpleNamespace(java=a.java,jar=a.jar),root,"target",True,blocks,biome_checks=checks)
        print(f"{a.version}: three exact vanilla biome probes, three imported block probes; source IDs 196/195/2; warnings checked.")
if __name__=="__main__":main()
