"""Optional official Java server probe of a synthetic raw Bedrock coral palette."""
import argparse, os, shutil, subprocess, tempfile
from pathlib import Path
from types import SimpleNamespace
from headless_roundtrip import run_server

MARKERS=[
(2,71,2,"dead_brain_coral_block"),(4,71,2,"dead_tube_coral[waterlogged=true]"),
(6,71,2,"dead_bubble_coral_fan[waterlogged=true]"),
(2,71,5,"dead_brain_coral_wall_fan[facing=west,waterlogged=true]"),
(8,71,5,"dead_bubble_coral_wall_fan[facing=east,waterlogged=true]"),
(5,71,8,"dead_horn_coral_wall_fan[facing=north,waterlogged=true]"),
(5,71,12,"dead_fire_coral_wall_fan[facing=south,waterlogged=true]"),
(12,71,5,"tube_coral_wall_fan[facing=west,waterlogged=true]"),
(10,71,12,"light_gray_concrete_powder"),(12,71,12,"red_sand")]
if __name__=="__main__":
    parser=argparse.ArgumentParser()
    for opt in ["java","jar_old","jar_new","eula","fixture"]:
        parser.add_argument("--"+opt,required=True)
    args=parser.parse_args()
    with tempfile.TemporaryDirectory(prefix="worldport-coral-probe-") as temp:
        root=Path(temp)
        shutil.copyfile(args.eula,root/"eula.txt")
        env=os.environ.copy();env["WORLDPORT_CORAL_ROOT"]=str(root)
        subprocess.run([args.fixture,"--ignored","--exact","export_java_coral_fixture","--nocapture"],env=env,check=True)
        for version,jar in [("1.21.8",args.jar_old),("26.4",args.jar_new)]:
            run_server(SimpleNamespace(java=args.java,jar=str(Path(jar).resolve())), root, "java-"+version, True, MARKERS)
            print(f"{version}: {len(MARKERS)}/{len(MARKERS)} vanilla coral/sand/powder probes passed",flush=True)
