"""Vendor the launcher's committed map runtime, independently of its checkout."""
import io
import json
from pathlib import Path
import subprocess
import sys
import tarfile

CRATES = ("bedrock-nbt", "bedrock-leveldb", "bedrock-world")
REPO = Path(__file__).resolve().parents[1]


def git(root, *args):
    return subprocess.check_output(["git", "-C", str(root), *args])


def main(source, ref):
    revision = git(source, "rev-parse", "--verify", f"{ref}^{{commit}}").decode().strip()
    prefixes = [f"crates/{c}" for c in CRATES]
    # Take one immutable snapshot. Raw historical capture files are authoring
    # inputs; the converter consumes the compiled, versioned catalog instead.
    argv = ["archive", "--format=tar", revision, *prefixes,
            ":(exclude)crates/bedrock-world/data/block-catalog/**"]
    archives = [git(source, *argv), git(source, "archive", "--format=tar", revision,
                                        "crates/bedrock-world/data/block-catalog/runtime-palettes")]
    expected = set()
    for raw in archives:
        with tarfile.open(fileobj=io.BytesIO(raw)) as tar:
            for member in tar:
                if not member.isfile():
                    continue
                rel = Path(member.name).relative_to("crates")
                if rel.parts[0] not in CRATES or ".." in rel.parts:
                    raise ValueError(member.name)
                file = REPO / "vendor" / rel
                expected.add(file)
                data = tar.extractfile(member).read()
                if rel.name == "Cargo.toml":
                    data = data.replace(b"fearless_simd = { workspace = true, optional = true }",
                                        b'fearless_simd = { version = "=1.1.0", optional = true }')
                previous = file.read_bytes() if file.exists() else None
                if previous != data and (previous is None or b"\0" in data
                                         or previous.replace(b"\r\n", b"\n") != data):
                    file.parent.mkdir(parents=True, exist_ok=True)
                    file.write_bytes(data)
    tracked = git(REPO, "ls-files", "-z", *[f"vendor/{c}/" for c in CRATES])
    for name in filter(None, tracked.decode().split("\0")):
        file = REPO / name
        if file not in expected:
            file.unlink(missing_ok=True)
    (REPO / "vendor/BMCBL-revision.json").write_text(json.dumps({
        "repository": "https://github.com/Chlna6666/Better-Minecraft-Bedrock-Launcher",
        "commit": revision, "crates": CRATES
    }, indent=2) + "\n", encoding="utf-8")
    print(f"Synchronized {len(expected)} files from {revision}.")


if __name__ == "__main__":
    main(*sys.argv[1:])
