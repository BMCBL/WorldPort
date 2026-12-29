"""Verify every emitted vanilla Java biome against the selected release's own registry.

Offline: python scripts/check_biome_catalog.py --targets targets.json --jar /path/to/client-or-bundled-server.jar
Online:  python scripts/check_biome_catalog.py --targets targets.json --release 26.4
The online path reads only the official client's ZIP central directory, not a
redistributed registry or an entire client. Earlier clients without biome JSON entries require the official data generator output
(--report generated/reports --version 1.18).
"""
import argparse
import hashlib
import json
import struct
import urllib.request
import zipfile
from io import BytesIO
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
MANIFEST = "https://piston-meta.mojang.com/mc/game/version_manifest_v2.json"
VERSIONS = json.loads((ROOT / "mappings/je_versions.json").read_text())
# Java-only vanilla biomes have no separate native Bedrock id.
JAVA_ONLY = {"end_barrens", "end_highlands", "end_midlands", "small_end_islands", "the_void"}

def get(url):
    with urllib.request.urlopen(url, timeout=40) as r:
        return r.read()

def http_range(url, start, stop, length):
    req = urllib.request.Request(url, headers={"Range": f"bytes={start}-{stop-1}", "Accept-Encoding":"identity"})
    with urllib.request.urlopen(req, timeout=40) as r:
        if r.status != 206 or r.headers.get("Content-Range") != f"bytes {start}-{stop-1}/{length}":
            raise ValueError(f"server did not honor ZIP range {start}-{stop-1}")
        buf = r.read()
    if len(buf) != stop-start:
        raise ValueError("short ZIP range")
    return buf

def remote_entries(download):
    size, url = download["size"], download["url"]
    start = max(0, size-65557)
    tail = http_range(url, start, size, size)
    end = tail.rfind(b"PK\x05\x06")
    if end < 0: raise ValueError("ZIP end marker missing")
    _,disk,central_disk,disk_count,count,nbytes,offset,_ = struct.unpack_from("<4s4H2LH", tail, end)
    if disk or central_disk or disk_count != count:
        raise ValueError("multipart/ZIP64 release jar not supported")
    directory = http_range(url, offset, offset+nbytes, size)
    pos = 0
    for _ in range(count):
        if directory[pos:pos+4] != b"PK\x01\x02": raise ValueError("invalid ZIP directory")
        ln,ex,cm = struct.unpack_from("<HHH",directory,pos+28)
        yield directory[pos+46:pos+46+ln].decode("utf8")
        pos += 46+ln+ex+cm
    if pos != len(directory): raise ValueError("extra central directory bytes")

def registry(names):
    prefix = "data/minecraft/worldgen/biome/"
    return {n[len(prefix):-5] for n in names if n.startswith(prefix) and n.endswith(".json")}

def local(path):
    with zipfile.ZipFile(path) as outer:
        inners = [n for n in outer.namelist() if n.startswith("META-INF/versions/") and n.endswith(".jar")]
        if len(inners)>1: raise ValueError("ambiguous multi-version bundle")
        if inners:
            with zipfile.ZipFile(BytesIO(outer.read(inners[0]))) as inner:
                return json.loads(inner.read("version.json"))["id"],registry(inner.namelist())
        return json.loads(outer.read("version.json"))["id"],registry(outer.namelist())

def generated_registry(path):
    if path.is_dir():
        # 1.18–1.19.2 place builtin worldgen entries here (--reports).
        for base in (path/"worldgen", path):
            folder=base/"minecraft"/"worldgen"/"biome"
            if folder.is_dir(): return {f.stem for f in folder.glob("*.json")}
        path=path/"registries.json"
    entries=json.loads(path.read_text()).get("minecraft:worldgen/biome",{}).get("entries",{})
    return {k.removeprefix("minecraft:") for k in entries}


def check(version, ids, targets):
    if not ids: raise ValueError(f"{version}: no data-driven registry; use a vanilla datagen report for that release")
    dv = VERSIONS[version]
    if dv < 2860: raise ValueError("writer only supports Java 1.18+")
    mapped = set(targets[version])
    predicted=mapped|JAVA_ONLY
    if predicted!=ids:
        raise ValueError(f"{version}: unsafe={sorted(predicted-ids)}, unaccounted vanilla={sorted(ids-predicted)}")
    return f"{version} ({dv}): registry {len(ids)}, all {len(mapped)} emitted biome ids valid"

def main():
    p=argparse.ArgumentParser(description=__doc__)
    p.add_argument("--targets",required=True,type=Path,help="output of the export_java_biome_targets ignored Rust test")
    p.add_argument("--jar",type=Path,action="append",default=[])
    p.add_argument("--release",action="append",default=[])
    p.add_argument("--report",type=Path)
    p.add_argument("--version",help="release id of a supplied vanilla data generator report")
    a=p.parse_args()
    if not(a.jar or a.release or a.report):p.error("provide --jar, --release or --report plus --version")
    targets=json.loads(a.targets.read_text())
    for jar in a.jar:print(check(*local(jar), targets),flush=True)
    if a.report:
        if not a.version:p.error("--report requires --version")
        print(check(a.version,generated_registry(a.report),targets),flush=True)
    if a.release:
        index={v["id"]:v for v in json.loads(get(MANIFEST))["versions"]}
        from concurrent.futures import ThreadPoolExecutor
        def run(version):
            descriptor=index[version]; raw=get(descriptor["url"])
            if hashlib.sha1(raw).hexdigest()!=descriptor["sha1"]:raise ValueError("release metadata checksum mismatch")
            return check(version,registry(remote_entries(json.loads(raw)["downloads"]["client"])),targets)
        with ThreadPoolExecutor(3) as pool:
            for line in pool.map(run,a.release):print(line,flush=True)

if __name__=="__main__":main()
