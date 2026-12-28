# Block data

Everything in `mappings/data/` is generated. Do not edit it by hand; edit the
generator and re-run it.

## Where the data comes from

| Directory | Source | Licence |
| --- | --- | --- |
| `data/java/<version>/` | Chunker's `cli/data/java/<version>/blocks.json` | MIT |
| `data/bedrock/<version>/` | Chunker's `cli/data/bedrock/<version>/block_states.json` | MIT |

Both come from [HiveGamesOSS/Chunker](https://github.com/HiveGamesOSS/Chunker),
which extracts the registries from the game itself: the Java side by running each
server release, the Bedrock side from each client build. That makes it the
authoritative name list for a version rather than a reconstruction.

`scripts/sync_chunker_data.py` downloads Chunker's source tarball and keeps only
`cli/data/{java,bedrock}`, so refreshing 111 registries is one command. The
scheduled workflow `.github/workflows/sync-data.yml` runs it weekly.

## How it is regenerated

```
python -I scripts/sync_chunker_data.py
python -I scripts/gen_bedrock_catalogs.py
python -I scripts/gen_je_catalogs_from_chunker.py <versions...>
```

Then `core/build.rs` bakes the result at compile time. The runtime never parses
JSON.

`gen_je_catalogs_from_chunker.py` reads the local Chunker data, which is the
offline counterpart to `fetch_je_catalogs.py` (misode/mcmeta over the network) and
the only path for versions mcmeta does not summarise. Three releases (1.13, 1.13.1,
1.13.2) have no `version.json` in Chunker's tree; their DataVersions come from a
small table in the generator.

## Why one blob

59 Bedrock catalogs share almost all of their block, property and value names.
Storing each separately paid for that vocabulary once per catalog, and LZ4 cannot
compress across blobs. `build.rs` interns every string once into a pool, references
them by index, and compresses the single resulting stream: 1.32 MiB of per-catalog
data becomes 116 KiB embedded.

The format is documented above `bake_bedrock` in `core/build.rs`. It is an internal
artifact of one build, so it carries a version byte and a magic header but no
compatibility promise beyond the build that wrote it.

## What this replaced

The Bedrock side used to read the block schema `bedrock-world` embeds. That is a
single snapshot of one release, captured from one reference world, so it:

- could not describe any release other than the one it came from, which made every
  older save read against a catalog that never contained its ids;
- listed only the states that reference world happened to contain, so whole blocks
  were missing from it (wool and concrete slabs among them).

The Java side still uses `mappings/data/java/`; both editions now read generated
catalogs and nothing reads `bedrock-world`'s block table.

## Coverage

`coverage_baseline.json` pins the conversion result for every catalog pair.
`core/tests/palette_coverage.rs` fails on a regression and passes an improvement,
so a refresh that would lose blocks fails the scheduled job instead of landing.

## Launcher runtime and verification

`scripts/sync-vendor.ps1 -BmcblRoot <launcher-checkout> -Revision <commit>`
synchronizes the three Bedrock Rust libraries and the compact runtime palette.
`vendor/BMCBL-revision.json` records the immutable launcher revision; raw research
captures and local build artifacts are not copied. The presence of a per-version
registry is not a claim that the writer targets that Bedrock release.

`scripts/headless_roundtrip.py --help` describes the optional vanilla integration
test. Supply your server JAR, Java and a previously accepted EULA. The test uses a
new temporary world, a loopback-only server and real block assertions, including
a non-default log axis. Pass the native ABI test executable for the launcher's
converter path, or the CLI executable for the command-line path.

Pass `--bedrock-fixture <bedrock_spawn integration-test executable>` to start
with an independent raw Bedrock v9 LevelDB instead of a Java-generated world.
The vanilla server verifies the spawn-relative block and five absolute block
probes (including a negative vertical section and a region boundary).

### Release boundaries verified in vanilla

Java 1.21.9 switched to a compound world spawn, 26.3 switched block palette
entries to lowercase keys, and 26.4 requires lowercase chunk `status`. The 26.4
catalog was checked against the official release JAR (DataVersion **5136**,
1,311 block IDs); the Chunker directory bearing that name still identified
Snapshot 8 (5128). A stale registry must not downgrade a verified release.

Use `--bedrock-subchunk 8` or `9` with `--bedrock-fixture` to generate
independent fixtures (v8 stores height in the key; v9 also embeds a signed Y).
Use `--source-jar` with a different target `--jar` for cross-release tests;
`--copper-bars preserved|absent` checks a post-1.21.8 block on upgrade/downgrade.

Release 0.0.16 was verified with actual vanilla 1.21.8, 1.21.9, 26.3 and
26.4 dedicated servers. The Bedrock-first cases exercised v8 and v9 LevelDB
terrain, world spawn, region/chunk boundaries and two vertical sections.
1.21.8 → Bedrock → 26.4 retained all four control blocks; 26.4 → Bedrock →
1.21.8 retained the common controls and correctly dropped unsupported copper
bars. Synthetic CI checks additionally cover the six upgrade/downgrade
directions in `version_matrix.rs`. These fixtures do not certify every block,
player, entity, modded world or corruption case.
