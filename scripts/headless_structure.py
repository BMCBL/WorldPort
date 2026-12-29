"""Verify independently authored Bedrock structural states in vanilla Java.

No existing world is opened. Supply server jars and an already accepted EULA.
"""
import argparse
import os
from pathlib import Path
import shutil
import subprocess
import tempfile
from types import SimpleNamespace

from headless_roundtrip import run_server

MARKERS = [
    (-1,71,2,"blue_bed[facing=east,part=foot]"),
    (0,71,2,"blue_bed[facing=east,part=head]"),
    (-1,71,5,"chest[facing=north,type=left]"),
    (0,71,5,"chest[facing=north,type=right]"),
    (-2,71,7,"dark_prismarine_slab[type=top]"),
    (1,71,7,"red_nether_brick_slab[type=double]"),
    (-3,71,9,"stone_stairs[facing=west,half=top]"),
    (2,71,9,"cobblestone_stairs[facing=east,half=bottom]"),
    (-5,71,12,"loom[facing=south]"),
    (3,71,12,"carved_pumpkin[facing=north]"),
    (-8,71,10,"jack_o_lantern[facing=west]"),
    (6,71,10,"anvil[facing=east]"),
    (8,71,14,"lectern[facing=north]"),
]

PISTON_MARKERS=[
    (-10,71,2,"piston[facing=east,extended=true]"),
    (-9,71,2,"piston_head[facing=east,type=normal,short=false]"),
    (-6,71,4,"sticky_piston[facing=west,extended=true]"),
    (-7,71,4,"piston_head[facing=west,type=sticky]"),
    (-12,71,7,"piston[facing=south,extended=false]"),
    (-3,71,8,"piston[facing=up,extended=true]"),
    (-3,72,8,"piston_head[facing=up,type=normal]"),
    (-11,71,11,"piston[facing=south,extended=false]"),
    (-11,71,12,"air"),
    (-8,71,13,"gold_block"),
]

def main():
    parser=argparse.ArgumentParser(description=__doc__)
    for name in ("java","jar","fixture","converter","eula"):
        parser.add_argument("--"+name,required=True,type=lambda p:Path(p).resolve(strict=True))
    parser.add_argument("--version",required=True)
    parser.add_argument("--pistons",action="store_true")
    args=parser.parse_args()
    if "eula=true" not in args.eula.read_text().lower().splitlines():
        parser.error("Supply an already accepted server EULA.")
    markers=PISTON_MARKERS if args.pistons else MARKERS
    builder="create_headless_piston_fixture" if args.pistons else "create_headless_structural_fixture"
    with tempfile.TemporaryDirectory(prefix="worldport-structure-") as path:
        root=Path(path)
        shutil.copyfile(args.eula,root/"eula.txt")
        subprocess.run([args.fixture,"--exact","--ignored",builder],
            env=dict(os.environ,WORLDPORT_HEADLESS_ROOT=str(root)),check=True)
        subprocess.run([args.converter,"convert",root/"bedrock",root/"converted",
            "--to","java","--target-version",args.version],check=True,timeout=300)
        run_server(SimpleNamespace(java=str(args.java),jar=str(args.jar)),
            root,"converted",True,markers)
        print(f"Java {args.version}: {len(markers)}/{len(markers)} structural block probes verified in vanilla.")

if __name__=="__main__":
    main()
