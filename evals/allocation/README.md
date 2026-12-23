# Parser and matrix allocation baseline

The 0.10.0 candidate measurement for the 1.0 allocation work: PowerIO #293 (reader peak memory), #294 (dense sensitivity buffers), #421 (parser allocation and peak memory), and the cheap-clone network handles. The pre-rework "before" lived at revision b4a1ee6a; this table is the matching "after" at the release candidate, from the same cases, build profile, and tool. The dense sensitivity rows trade peak memory up (about 3x on the 2000 to 3000 bus band) for the sparse direct factorization's 8 to 10x wall time win; the network_clone rows are zero allocation.

Not a workspace member: `evals` is in the root manifest's `exclude`, so it never enters `cargo test`, `cargo publish`, or the release archives. It links the library crates by path.

## Method

A counting global allocator wraps `System` and records, per measured call:

- **allocs** — `alloc` and `realloc` calls. `realloc` counts once, and its size delta is what moves the live total.
- **alloc_bytes** — bytes requested. Growth from a `realloc` counts; a shrink does not.
- **peak_live_bytes** — high water mark of bytes in flight during the call, measured relative to whatever the caller already had live, so one row does not inherit the previous row's residue.
- **wall_micros** — wall time of the call.

Allocation counts, byte totals, and the peak are deterministic: three consecutive runs at the recorded revision produced byte-identical values for those three columns. Wall time is not deterministic and is reported as an observation, never as a gate.

`Instant::now` brackets the call only; the allocator counters are plain relaxed atomics and the harness is single threaded, so the counts are exact rather than sampled.

## Sienna and PowerSystems retention

Measure the costs of retaining the native document independently of the
standard allocation report. From `evals/allocation`, run

```sh
cargo run --release --locked -- --sienna-retention
```

This builds the same 100 and 1,000 bus radial networks for each target,
with a generator at bus 1 and one load on each remaining bus. It checks exact source
replay, stores and restores the module through IR, edits one load from 1
to 7.5 MW and checks the fresh document with the reader. No external test
data or native tool is required.

Each TSV row reports the native input length, the sum of the compact JSON
lengths of the module extension values and the full serialized IR length.
The extension total excludes namespace keys, source bytes and the memory
used by the decoded JSON tree. Use it to compare retention
policies. Actual savings depend on the retained fields. The three operations measure parsing,
IR writing and fresh writing after the edit. They exclude input generation,
copying output bytes for the checks, IR reading and the checks themselves.
Compare sizes, allocation counts and peak live bytes within a build. Use
several runs for timings. This benchmark does not set a wall time gate.

## Reproducing

```bash
cd evals/allocation
cargo build --release
./target/release/powerio-eval-allocation > results-baseline.tsv
```

`POWERIO_ROOT` overrides the repository root; by default it is resolved from `CARGO_MANIFEST_DIR`, so the run does not depend on the working directory.

Output is TSV: `case`, `op`, `input_bytes`, `allocs`, `alloc_bytes`, `peak_live_bytes`, `wall_micros`.

## Recorded run

| | |
|---|---|
| Measured revision | `4cd9652244faa3a24eec8aab6e551bf3c6790c10` (branch `agent/v1-release`) |
| Toolchain | `rustc 1.95.0 (59807616e 2026-04-14)`, `cargo 1.95.0 (f2d3ce0bd 2026-03-21)` |
| Build profile | `release` with `debug = true` (this manifest's `[profile.release]`) |
| Host | aarch64-apple-darwin, macOS 25.5.0 |
| Repetitions | 3 full runs; allocs, alloc_bytes, and peak_live_bytes identical across all three |
| Results | `results-baseline.tsv` (one run at the candidate; counts and bytes are deterministic across runs) |

## Fixtures

Nothing is generated, so there is no seed. Identity is each file's SHA-256, listed in `fixtures.sha256`.

`tests/data/case{9,118}.m`, `case2869pegase.m`, and the OpenDSS, BMOPF, PSS/E, pandapower, and PyPSA inputs are committed fixtures the ordinary tests already use.

`tests/data/large/` is gitignored and not in the repository. Fetch it with `bash evals/validation/fetch_cases.sh`, which pulls the MATPOWER cases from the MATPOWER repository and `case99k` from `goghino/opf_benchmarks`. The digests in `fixtures.sha256` pin the exact bytes measured; a run without those files simply omits the large rows and says so on stderr.

The dense PTDF and LODF rows are limited to cases at or below 3000 buses, because the path is cubic and `case2869pegase` alone already takes about 20 seconds. That limit is in the harness, not a sampling decision, and it is why the larger cases have no `ptdf` row.
