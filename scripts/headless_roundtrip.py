"""Exercise both converter directions, then let vanilla verify the resulting world.

Usage: python scripts/headless_roundtrip.py --java ... --jar ... --converter ...
       --eula <existing accepted eula.txt> --version 26.3
The server binds loopback only. No player or existing world is opened.
"""
import argparse
import copy
import os
import queue
import shutil
import socket
import subprocess
import tempfile
import threading
import time
from pathlib import Path

# Cross chunk and region boundaries, including negative coordinates.
MARKERS = [(-17, 80, -1, "emerald_block"), (16, 81, 16, "gold_block"),
           (0, 82, 0, "diamond_block"), (2, 82, 0, "oak_log[axis=x]")]


# Independent Bedrock LevelDB fixture (not produced by Java/WorldPort).
BEDROCK_MARKERS = [(-513, 70, 33, "emerald_block"), (-512, -22, 32, "gold_block"),
                   (-514, 119, 34, "gold_block"), (-512, 70, 33, "stone"),
                   (-513, 71, 33, "air")]


def run_server(args, root, world, verify, markers=MARKERS, check_spawn=False, biome_checks=()):
    with socket.socket() as s:
        s.bind(("127.0.0.1", 0))
        port = s.getsockname()[1]
    (root / "server.properties").write_text(
        f"server-ip=127.0.0.1\nserver-port={port}\nlevel-name={world}\n"
        "level-type=minecraft:flat\ngenerate-structures=false\nlevel-seed=4128\n"
        "view-distance=2\nsimulation-distance=2\nonline-mode=true\n"
        "enable-rcon=false\nenable-query=false\nenable-status=false\n", encoding="ascii")
    p = subprocess.Popen([args.java, "-XX:ActiveProcessorCount=3", "-Xms512M", "-Xmx1500M", "-Djava.awt.headless=true",
                          "-jar", args.jar, "nogui"], cwd=root, stdin=subprocess.PIPE,
                         stdout=subprocess.PIPE, stderr=subprocess.STDOUT, text=True,
                         encoding="utf-8", errors="replace")
    lines = queue.Queue()
    decode_errors = []
    def reader():
        for line in p.stdout:
            if any(msg in line for msg in ("Recoverable errors when loading section", "missing level data, skipping",
                                         "Failed to read PalettedContainer", "ChunkReadException",
                                         "Failed to read field", "Unknown registry key")) and not decode_errors:
                decode_errors.append(line.strip())
            lines.put(line.strip())
        lines.put(None)
    threading.Thread(target=reader, daemon=True).start()
    def send(cmd):
        p.stdin.write(cmd + "\n")
        p.stdin.flush()
    def until(needle, timeout=100):
        tail = []
        end = time.monotonic() + timeout
        while time.monotonic() < end:
            try:
                line = lines.get(timeout=0.3)
            except queue.Empty:
                continue
            if line is None:
                break
            tail = (tail + [line])[-8:]
            if needle in line:
                return
        raise RuntimeError(f"Vanilla did not report {needle}: {tail}")
    try:
        until('Done (', 220)
        for i, (x, y, z, block) in enumerate(markers):
            send(f"forceload add {x} {z}")
            token = f"WP_VERIFIED_{i}"
            for attempt in range(12):
                if not verify:
                    send(f"setblock {x} {y} {z} minecraft:{block}")
                send(f"execute if block {x} {y} {z} minecraft:{block} run say {token}")
                try:
                    until("[Server] " + token, 2)
                    break
                except RuntimeError:
                    if attempt == 11:
                        raise
        for i, (x, y, z, name) in enumerate(biome_checks):
            send(f"forceload add {x} {z}")
            for attempt in range(12):
                if not verify:
                    send(f"fillbiome {x-6} {y-6} {z-6} {x+6} {y+6} {z+6} minecraft:{name}")
                token = f"WP_BIOME_VERIFIED_{i}"
                send(f"execute if biome {x} {y} {z} minecraft:{name} run say {token}")
                try:
                    until("[Server] " + token, 3)
                    break
                except RuntimeError:
                    if attempt == 11:
                        raise
        if check_spawn:
            # A dedicated server's command source is at its *actual* world spawn.
            # Check the server-relative block underfoot rather than probing only
            # absolute locations (which can pass with a broken level.dat).
            send("execute if block ~ ~-1 ~ minecraft:emerald_block run say WP_SPAWN_VALID")
            until("[Server] WP_SPAWN_VALID", 5)
        send("save-all flush")
        until("Saved the game")
        send("stop")
        if p.wait(timeout=100) != 0:
            raise RuntimeError("Vanilla server stopped abnormally")
        if decode_errors:
            raise RuntimeError(decode_errors[0])
    finally:
        if p.poll() is None:
            p.kill()
            p.wait()


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    for name in ("jar", "eula"):
        parser.add_argument("--" + name, required=True, type=lambda p: Path(p).resolve(strict=True))
    route = parser.add_mutually_exclusive_group(required=True)
    route.add_argument("--converter", type=lambda p: Path(p).resolve(strict=True))
    route.add_argument("--native-abi", type=lambda p: Path(p).resolve(strict=True))
    parser.add_argument("--java", default="java")
    parser.add_argument("--version", required=True)
    parser.add_argument("--bedrock-fixture", type=lambda p: Path(p).resolve(strict=True),
                        help="start with an independent raw-v9 Bedrock fixture test executable")
    parser.add_argument("--bedrock-subchunk", choices=("8","9"), default="9",
                        help="use legacy v8 or modern v9 on-disk Bedrock block storage")
    parser.add_argument("--source-jar", type=lambda p: Path(p).resolve(strict=True),
                        help="generate the Java source on a different version (upgrade/downgrade test)")
    parser.add_argument("--copper-bars", choices=("preserved","absent"),
                        help="place the post-1.21.8 block and assert its chosen target behavior")
    args = parser.parse_args()
    if "eula=true" not in args.eula.read_text().lower().splitlines():
        parser.error("Supply an existing, explicitly accepted server EULA.")
    with tempfile.TemporaryDirectory(prefix="worldport-roundtrip-") as path:
        root = Path(path)
        shutil.copyfile(args.eula, root / "eula.txt")
        if args.bedrock_fixture:
            env = dict(os.environ, WORLDPORT_HEADLESS_ROOT=str(root), WORLDPORT_BEDROCK_SUBCHUNK=args.bedrock_subchunk)
            subprocess.run([args.bedrock_fixture, "--exact", "--ignored", "create_headless_bedrock_fixture"],
                           env=env, check=True, timeout=60)
            if args.native_abi:
                env.update(WORLDPORT_HEADLESS_DIRECTION="java", WORLDPORT_HEADLESS_VERSION=args.version)
                subprocess.run([args.native_abi, "--ignored", "--exact", "vanilla_headless_conversion", "--nocapture"],
                               env=env, check=True, timeout=300)
            else:
                subprocess.run([args.converter, "convert", root / "bedrock", root / "roundtrip",
                                "--to", "java", "--target-version", args.version], check=True, timeout=300)
            markers = [(x, 22 if y == -22 and args.bedrock_subchunk == "8" else y, z, name)
                       for x,y,z,name in BEDROCK_MARKERS]
            run_server(args, root, "roundtrip", True, markers, True)
            print("Vanilla Bedrock-first: 5/5 block probes; world spawn stands on the original emerald block.")
            return
        source = copy.copy(args)
        source.jar = args.source_jar or args.jar
        original = list(MARKERS)
        expected = list(MARKERS)
        if args.copper_bars:
            original.append((4, 83, 4, "copper_bars"))
            expected.append((4, 83, 4, "copper_bars" if args.copper_bars == "preserved" else "air"))
        run_server(source, root, "original", False, original)
        print(f"Vanilla original: {len(original)}/{len(original)} marker blocks.", flush=True)
        for src, dst, edition, extra in [("original", "bedrock", "bedrock", []),
                                         ("bedrock", "roundtrip", "java", ["--target-version", args.version])]:
            if args.native_abi:
                env = dict(os.environ, WORLDPORT_HEADLESS_ROOT=str(root), WORLDPORT_HEADLESS_DIRECTION=edition,
                           WORLDPORT_HEADLESS_VERSION=args.version)
                subprocess.run([args.native_abi, "--ignored", "--exact", "vanilla_headless_conversion", "--nocapture"],
                               check=True, env=env, timeout=600)
                if not (root / dst / "level.dat").is_file():
                    raise RuntimeError("Native module did not create the requested world")
                continue
            subprocess.run([args.converter, "convert", root / src, root / dst, "--to",
                            edition, "--jobs", "4", *extra], check=True, timeout=600)
        run_server(args, root, "roundtrip", True, expected)
        print(f"Vanilla reopened the round trip: {len(expected)}/{len(expected)} probes matched at original coordinates.")


if __name__ == "__main__":
    main()
