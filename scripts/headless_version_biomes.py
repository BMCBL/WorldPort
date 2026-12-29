"""Validate old↔new worlds in actual Java servers via a Bedrock intermediate.
    python scripts/headless_version_biomes.py --old-jar ... --new-jar ... --java ... --eula ... --cli ...
All save paths are disposable; never opens existing player worlds.
"""
import argparse,shutil,subprocess,tempfile,json
from pathlib import Path
from types import SimpleNamespace
from headless_roundtrip import run_server,MARKERS

def verdict(cli,src,dst,edition,version=None):
    cmd=[cli,"convert",src,dst,"--to",edition,"--jobs","2"]
    if version:cmd+=["--target-version",version]
    r=subprocess.run(cmd,capture_output=True,encoding="utf8",errors="replace",timeout=180,check=True)
    # The CLI writes JSON for machine consumers; don't mix editor logs with it.
    report=json.loads(r.stdout)
    print(f"{src.name} -> {dst.name}: {report['counters']['chunks']} chunks",flush=True)
    return report

def main():
    p=argparse.ArgumentParser(description=__doc__)
    for n in ["old-jar","new-jar","java","eula","cli"]:
        p.add_argument("--"+n,type=lambda x:Path(x).resolve(strict=True),required=True)
    p.add_argument("--direction",choices=["up","down"],required=True)
    p.add_argument("--old-version",default="1.21.8")
    p.add_argument("--new-version",default="26.4")
    a=p.parse_args()
    if "eula=true" not in a.eula.read_text().lower().splitlines():p.error("previously accepted EULA required")
    up=a.direction=="up"
    src=SimpleNamespace(java=a.java,jar=a.old_jar if up else a.new_jar)
    dst=SimpleNamespace(java=a.java,jar=a.new_jar if up else a.old_jar)
    checks=[(-16,80,0,"desert"),(16,84,16,"forest")]
    # 1.21.8 stores one biome for an entire quart. Choose 26.4 cells at
    # quart centres, so those samples should survive the documented downsample.
    if not up:checks=[(-14,82,2,"desert"),(18,86,18,"forest")]
    with tempfile.TemporaryDirectory(prefix="worldport-vanilla-version-") as name:
        root=Path(name);shutil.copyfile(a.eula,root/"eula.txt")
        run_server(src,root,"original",False,MARKERS,biome_checks=checks)
        verdict(a.cli,root/"original",root/"bedrock","bedrock")
        verdict(a.cli,root/"bedrock",root/"result","java",a.new_version if up else a.old_version)
        # Older Java queries the world using a fuzzed noise lookup, not a raw
        # quart indexing operation. Fill a local volume in source to avoid
        # ambiguity around a single quart boundary (see run_server).
        run_server(dst,root,"result",True,MARKERS,biome_checks=checks)
        print(f"{a.direction}: 4 terrain + 2 biome probes passed in original and target Java; both saved and stopped.",flush=True)
if __name__=="__main__":main()
