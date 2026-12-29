"""Check both world-setting conversion directions against a real vanilla server.
Supply a Mojang 1.21.11+ jar, its exact version, a settings test executable
(cargo test -p worldport-core --test world_settings --no-run) and an already
accepted EULA. Binds loopback, uses temporary synthetic worlds and no players.
"""
import argparse
import os
from pathlib import Path
import queue
import re
import shutil
import socket
import subprocess
import tempfile
import threading
import time


def serve(a, root, world):
    with socket.socket() as sock:
        sock.bind(("127.0.0.1", 0))
        port = sock.getsockname()[1]
    creating = world == "fixture"
    # Old dedicated servers can override world defaults from properties at load.
    # The Rust harness independently checks the saved defaults BEFORE this boot.
    mode, difficulty = ("creative", "easy") if creating else ("adventure", "hard")
    (root / "server.properties").write_text(
        f"server-ip=127.0.0.1\nserver-port={port}\nlevel-name={world}\nlevel-type=minecraft:flat\n"
        f"gamemode={mode}\ndifficulty={difficulty}\nforce-gamemode=false\nonline-mode=true\n"
        "view-distance=2\nsimulation-distance=2\nenable-rcon=false\nenable-status=false\n",
        encoding="ascii")
    p = subprocess.Popen([a.java, "-XX:ActiveProcessorCount=2", "-Xms256M", "-Xmx900M",
                          "-Djava.awt.headless=true", "-jar", a.jar, "nogui"], cwd=root,
                         stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=subprocess.STDOUT,
                         text=True, encoding="utf-8", errors="replace")
    q = queue.Queue()

    def read():
        for line in p.stdout:
            q.put(line.strip())
        q.put(None)
    threading.Thread(target=read, daemon=True).start()

    def send(cmd):
        p.stdin.write(cmd + "\n")
        p.stdin.flush()

    def expect(pattern, seconds=15):
        last = []
        deadline = time.monotonic() + seconds
        while time.monotonic() < deadline:
            try:
                line = q.get(timeout=.4)
            except queue.Empty:
                continue
            if line is None:
                break
            last = (last + [line])[-6:]
            if re.search(pattern, line, re.I):
                return line
        raise RuntimeError(f"Missing {pattern!r} in vanilla response: {last}")

    try:
        expect(r"Done \(", 180)
        keys = ["keep_inventory", "mob_griefing", "respawn_radius"]
        expected = ["true", "false", "7"] if creating else ["false", "false", "2"]
        for key, value in zip(keys, expected):
            if creating:
                send(f"gamerule minecraft:{key} {value}")
            send(f"gamerule minecraft:{key}")
            print(expect(rf"\b{key} is currently set to:? {value}$"), flush=True)
        send("difficulty")
        print(expect(rf"The difficulty is {difficulty}$"), flush=True)
        send("save-all flush")
        expect("Saved the game", 45)
        send("stop")
        if p.wait(timeout=90):
            raise RuntimeError("Vanilla exited abnormally")
    finally:
        if p.poll() is None:
            p.kill()
            p.wait()


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    for arg in ("jar", "harness", "eula"):
        parser.add_argument("--" + arg, required=True, type=lambda x: Path(x).resolve(strict=True))
    parser.add_argument("--java", default="java")
    parser.add_argument("--version", required=True)
    a = parser.parse_args()
    if "eula=true" not in a.eula.read_text().lower().splitlines():
        parser.error("supply an existing accepted EULA")
    with tempfile.TemporaryDirectory(prefix="worldport-vanilla-settings-") as temporary:
        root = Path(temporary)
        shutil.copyfile(a.eula, root / "eula.txt")
        serve(a, root, "fixture")
        env = {**os.environ, "WORLDPORT_SETTINGS_FIXTURE": temporary, "WORLDPORT_SETTINGS_VERSION": a.version}
        subprocess.run([a.harness, "--ignored", "--exact", "vanilla_settings_round_trip", "--nocapture"],
                       env=env, check=True, timeout=200)
        serve(a, root, "result")
        print(f"Validated vanilla {a.version}: source defaults, Bedrock copy, overrides and runtime queries.")


if __name__ == "__main__":
    main()
