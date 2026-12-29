"""Verify synthetic Bedrock entity/item payload in vanilla Java; reads no user worlds."""
import argparse
import subprocess
import queue
import time
import tempfile
import threading
import shutil
import socket
from pathlib import Path

def verify(root, java, jar, world):
    with socket.socket() as s:
        s.bind(("127.0.0.1", 0))
        port = s.getsockname()[1]
    (root / "server.properties").write_text(
        f"server-ip=127.0.0.1\nserver-port={port}\nlevel-name={world}\n"
        "view-distance=2\nsimulation-distance=2\nonline-mode=true\n"
        "enable-rcon=false\nenable-query=false\nenable-status=false\n"
        "difficulty=normal\n",encoding="ascii")
    proc=subprocess.Popen([java, "-XX:ActiveProcessorCount=2", "-Xms512M", "-Xmx1500M",
        "-Djava.awt.headless=true", "-jar", jar, "nogui"], cwd=root, stdin=subprocess.PIPE,
        stdout=subprocess.PIPE, stderr=subprocess.STDOUT, encoding="utf8", errors="replace")
    lines=queue.Queue()
    errors=[]
    def reader():
        for line in proc.stdout:
            if any(e in line for e in ["Unknown registry key", "ChunkReadException", "Failed to read field", "Failed to decode value"]):
                errors.append(line.strip())
            lines.put(line.strip())
        lines.put(None)
    threading.Thread(target=reader,daemon=True).start()
    def send(cmd):
        proc.stdin.write(cmd+"\n")
        proc.stdin.flush()
    def until(needle,timeout):
        end=time.monotonic()+timeout
        recent=[]
        while time.monotonic()<end:
            try: line=lines.get(timeout=0.2)
            except queue.Empty:continue
            if line is None:break
            recent=(recent+[line])[-10:]
            if needle in line:return
        raise RuntimeError(f"missing {needle}: {recent}")
    try:
        until("Done (",220)
        send("forceload add 4 4")
        checks=[
            'execute if block 4 71 4 minecraft:chest if data block 4 71 4 Items[{id:"minecraft:red_tulip",Slot:0b}]',
            'execute if block 5 71 4 minecraft:suspicious_sand if data block 5 71 4 item{id:"minecraft:emerald"}',
            'execute if entity @e[type=minecraft:zombie,nbt={equipment:{mainhand:{id:"minecraft:iron_sword"},head:{id:"minecraft:iron_helmet"},feet:{id:"minecraft:golden_boots"}}}]',
            'execute if entity @e[type=minecraft:zombie,nbt={attributes:[{id:"minecraft:movement_speed",base:0.25d}]}]',
        ]
        checks.extend(f"execute if block {x} 71 8 minecraft:{block}"
            for x,block in [(9,"red_sand"),(10,"gravel"),(11,"yellow_concrete_powder")])
        for i,cmd in enumerate(checks):
            token=f"WP_ENTITY_{i}"
            for j in range(10):
                send(cmd+" run say "+token)
                try:until(token,3);break
                except RuntimeError:
                    if j==9:raise
            print(token,flush=True)
        send("save-all flush")
        until("Saved the game",30)
        send("stop")
        if proc.wait(timeout=100)!=0:raise RuntimeError("server abnormal exit")
        if errors:raise RuntimeError(errors[:5])
        print(f"{world}: {len(checks)}/{len(checks)} vanilla probes; no registry or chunk decode errors.")
    finally:
        if proc.poll() is None:
            proc.kill()
            proc.wait()

def main():
    import os
    p=argparse.ArgumentParser(description=__doc__)
    for key in ["java","jar","eula"]:
        p.add_argument("--"+key,required=True,type=lambda x: str(Path(x).resolve(strict=True)))
    p.add_argument("--version", default="26.4")
    p.add_argument("--roundtrip",action="store_true")
    args=p.parse_args()
    if "eula=true" not in Path(args.eula).read_text().lower().splitlines():
        raise ValueError("Provide an already accepted server EULA")
    with tempfile.TemporaryDirectory(prefix="wp-entity-264-") as folder:
        root=Path(folder)
        shutil.copyfile(args.eula,root/"eula.txt")
        env=dict(os.environ,WORLDPORT_ENTITY_FIXTURE_ROOT=str(root),WORLDPORT_ENTITY_VERSION=args.version)
        if args.roundtrip: env["WORLDPORT_ENTITY_ROUNDTRIP"]="1"
        subprocess.run(["cargo","test","-p","worldport-core","--test","entities_format","--offline","--","--ignored","--nocapture"],check=True,env=env)
        verify(root,args.java,args.jar,"converted")
        if args.roundtrip: verify(root,args.java,args.jar,"roundtrip")

if __name__=="__main__":main()
