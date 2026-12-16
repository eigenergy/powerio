# AGENTS.md

Guidance for agents working in this repo.

## Purpose

A Cargo workspace of Rust crates plus a Python package. PowerIO parses power
system data into typed values, converts between formats, and emits sparse
matrices and graph data for downstream solvers. It feeds the GridFM ML
pipeline. The files under `docs/design/` record the design
work that led to the 0.10 beta and the 0.11 API. They are dated evidence, not
current API authority: read them for the reasoning behind a public name, then
check the current source, tests, and release notes.

- **`powerio-core`**: the shared foundation: `Source`, `FormatId`,
  `Diagnostic`, `Error`, `PioModule<T>`, common module records,
  `TimeSeries<T>`, `ScenarioSet<T>`, output destination types, and the
  `cim` vocabulary the CIM derived formats share (deterministic mRIDs, the
  phase letters, MG-RAVENS profile detection), and `crs`, the projected
  coordinate systems network files use, converted to longitude and latitude
  for maps. It has no electrical network,
  matrix, or solver dependencies.
- **`powerio-archive`**: bounded in-memory ZIP transport over core, with explicit
  limits, namespace validation, and lazy verified reads; no electrical types
  or case discovery.
- **`powerio-tx`**: the format neutral `BalancedNetwork`, the balanced format
  readers and writers, normalization, and derived indexed views.
- **`powerio-tnd`**: integrated transmission/distribution composition, explicit
  cross-model transforms, and format adapters that span both electrical models.
  It depends on core, tx, and dist. SINCAL lives under `formats::sincal` behind
  an opt-in feature; the facade enables it by default. `formats::ravens`
  reads an MG-RAVENS document into whichever network its profile states.
- **`powerio-dist`**: the multiconductor distribution model
  (`MulticonductorNetwork`) with the OpenDSS `.dss`, PMD JSON, BMOPF JSON, and
  distribution CIM (`cim-dist`) converters. It does **not** depend on the transmission crate; both share
  `powerio-core`. BMOPF network decoding lives here; construction of the
  resulting `McAcOpfInstance` lives in `powerio-prob`.
- **`powerio-water`**: water distribution networks: `WaterNetwork`, the
  lossless EPANET `.inp` reader and writer (`epanet-inp`), typed
  `[CONTROLS]` and `[ENERGY]`, and `hydraulics::HydraulicSnapshot`, the SI
  view a solver formulates over (demands from patterns, resistance and pump
  laws, tank geometry, pump efficiency and price, an operating state). It
  depends on `powerio-core` only; the facade re-exports it as
  `powerio::water`. Water solvers live downstream (tellegen-water).
- **`powerio-prob`**: operating points, updates, calculation instances, and
  solutions over both network families. It stays matrix free; sparse
  operators and the DC OPF bundle writer live in `powerio-matrix`.
- **`powerio-study` (consumer prototype only)**: experimental deterministic
  study-DAG validation and execution tests. It is `publish = false`, is not
  re-exported by the facade, and does not define source/outage/solver
  provenance or a portable calculation contract.
- **`powerio-matrix`**: sparse matrices and graph data built on the component
  crates. It must not depend on or re-export the `powerio` facade, which
  would create a dependency cycle.
- **`powerio`**: the facade. It owns `PioValue`, `parse`, `emit`,
  `serialize`, `deserialize`, format dispatch, the PowerIO IR document, and
  the public re-exports. The retired `powerio-pkg` and `powerio-diag`
  boundaries must not be recreated.
- **`powerio-cli`**: the `powerio` binary: the clap CLI and the ratatui TUI
  over the facade and its component crates.
- **`powerio-py`**: the PyO3 extension behind the `powerio` Python package
  (`python/powerio/`); it hands back COO triplets that SciPy assembles.
- **`powerio-capi`**: the C ABI over `powerio` (`pio_*`, header `powerio.h`)
  for C, C++, Julia, and other FFI users. `pio_parse` returns a module
  handle, `pio_module_value` an owner rooted value handle, and the typed
  accessors return borrowed views. The header states the release it was
  generated from (`PIO_VERSION_MAJOR`, `_MINOR`, `_PATCH`), and
  `pio_version_numbers` returns the library's. The C ABI exports one fixed
  symbol set; only the `gridfm` cargo feature changes the build, and the
  other feature names the release build passes gate nothing.

`BalancedNetwork` and `MulticonductorNetwork` are the two electrical network
types. The normalized solver tables and dense row arrays are internal
compiler data. `IndexedNetwork` stays a public derived index view in 0.11
because the matrix builders and downstream consumers take it directly.

Formats. MATPOWER `.m`, PSS/E `.raw` (revisions 32 to 35 in, 33 to 35 out),
PSS/E RAWX 35, PowSybl XIIDM and JIIDM (1.0 to 1.17 in, 1.17 out), CIM CGMES
(2.4.15 and 3.0 in, 3.0 out), ENTSO-E UCTE-DEF, PowerWorld `.aux`, PSLF
`.epc`, PowerModels JSON, Egret JSON, pandapower JSON, PyPSA CSV directories,
Surge JSON, and the balanced MG-RAVENS JSON profile parse and write. The IEEE Common Data Format, DOE GO Challenge
3 problem data, DeepMind OPFData JSON, and PowerWorld `.pwb` are read only;
a complete `AcScucSolution` writes the official GO Challenge 3 solution
file. A PowerWorld `.pwd` display parses to `PioValue::GeoLayer`. GridFM
Parquet directories parse and write behind the `gridfm` feature. OpenDSS
`.dss`, PMD ENGINEERING and MATHEMATICAL JSON (`pmd-json`, `pmd-math-json`),
BMOPF JSON, the multiconductor MG-RAVENS profile, and distribution CIM
(`cim-dist`, CIM100 RDF/XML) meet at `MulticonductorNetwork`. MG-RAVENS has
one token, `ravens-json`, for its two profiles: the balanced profile is a
`powerio-tx` format, the multiconductor profile a `powerio-dist` one, and
`powerio_tnd::formats::ravens` (which the facade routes through) picks the
reader from the document's classes. The PSS/E contingency,
subsystem, and monitored element files (`.con`, `.sub`, `.mon`) parse and
write as `ContingencySet`, `SubsystemSet`, and `MonitoredSet`. EPANET `.inp`
(`epanet-inp`, aliases `epanet` and `inp`) parses to `PioValue::WaterNetwork`
and writes back byte exact when unedited; it is not a grid format, so
`grid_formats` does not list it, and the PowerIO IR has no layout for it
(`serialize` refuses it with `EMIT.MODULE.UNSUPPORTED_VALUE`). The C ABI and
the Python and Julia bindings do not expose water networks yet.
PowerIO IR moves through `serialize` and `deserialize` and is not a grid
exchange format; `parse` refuses it. Every balanced format maps to
`BalancedNetwork`, so a new format needs one reader and one writer rather
than pairwise converters. PyPSA support is the documented CSV electrical
profile: a directory parses to `BalancedNetwork`,
`TimeSeries<BalancedNetwork>`, or, when only a complete electrical state
varies, `TimeSeries<OperatingPoint<BalancedNetwork>>`; components,
intertemporal data, and stochastic data outside that profile are retained
for same format writing and reported before cross format projection.

Matrix outputs (`powerio-matrix`):
- MATPOWER FDPF `Bp` (`bprime`): `-Im(Y_bus)` after clearing bus shunts and
  line charging and setting tap magnitudes to one. XB clears resistance.
  Phase shifts remain, matching MATPOWER `makeB`.
- MATPOWER FDPF `Bpp` (`bdoubleprime`): `-Im(Y_bus)` after clearing phase
  shifts. BX clears resistance. Line charging, bus shunts, and tap magnitudes
  remain.
- `Re(Y_bus)`, `-Im(Y_bus)` (full); the AC power flow Jacobian.
- LACPF block `[[G, -B], [-B, -G]]` (linear AC power flow, flat start,
  2n×2n, indefinite).
- Adjacency (`MatrixKind::Adjacency`); PTDF and LODF (`sensitivities`).
- DC matrix data follows PowerModels: incidence `A` is branches by buses with
  `+1` at the from bus and `-1` at the to bus, `B = A' * Diagonal(b) * A`,
  and `Bf = Diagonal(b) * A`. Phase shift injection stays separate.
- Graph data as `IndexedNetwork::branch_edges()` (branch, from, to) over dense
  bus indices, plus connectivity and radial diagnostics.
- GridFM Parquet directory writing through `gridfm-datakit` compatible
  tables; GridFM parsing reuses one balanced network identity set across
  scenarios rather than cloning one network per scenario.

## Commands

```
cargo build --release        # default workspace members except powerio-py and powerio-capi
cargo test                   # default workspace members
cargo test -p powerio-study  # experimental study graph prototype
cargo test -p powerio-capi   # the C ABI tests (not in default-members)
bash scripts/ci-clippy.sh    # full CI clippy matrix; run before pushing Rust/C ABI changes
cargo fmt --all --check      # rustfmt is enforced (edition 2024)

# CLI (the binary is `powerio`):
powerio                                                   # TUI
powerio convert tests/data/case14.m --to psse -o case14.raw
powerio summary tests/data/case14.m
powerio serialize tests/data/case14.m -o case14.pio.json
powerio verify tests/data/case30.m --kind bdoubleprime
powerio batch -i tests/data -o out --matrices bprime,bdoubleprime
powerio dcopf tests/data/case30.m -o out
powerio sensitivities tests/data/case30.m -o out
powerio gridfm tests/data/case14.m -o out      # GridFM Parquet directory
powerio gen --topology lattice --n 1024 -o out
powerio geo extract case.aux -o layer.geo.json

# C ABI (cdylib + staticlib; header powerio-capi/include/powerio.h):
cargo build -p powerio-capi
cargo build -p powerio-capi --features gridfm  # the one build option

# Python (the PyO3 crate needs libpython, so it is NOT in default-members):
cargo build -p powerio-py                      # plain cargo build of the extension
maturin build --release -o dist                # a wheel, from the repository root
pip install dist/*.whl && pytest python/tests  # an editable install is shadowed by powerio/
```

## Release flow

PowerIO releases are tag driven, and PowerIO.jl follows each published
release on its own.

1. Merge the version bump with a `CHANGELOG.md` section headed exactly
   `## X.Y.Z` and release notes at `docs/release-notes/X.Y.Z.md` titled
   `# PowerIO X.Y.Z release notes`, and wait for `main` CI to pass on that
   merge commit. The tag workflow copies the section into the draft release
   body and fails without it. The bump also sets `IR_VERSION` to the release
   and commits its schema file unless it already names it
   (`docs/schema/README.md`), sets `PIO_VERSION_MAJOR`, `_MINOR`, and
   `_PATCH` in `powerio-capi/src/lib.rs`, and regenerates `powerio.h`.
   `bash scripts/release-preflight.sh` fails on anything that still states
   the old version. PowerIO.jl refuses a library from another release
   series, so a bump that starts a new series also needs a PowerIO.jl
   companion branch of the same name that regenerates `src/LibPowerIO.jl`
   from the new header, merged before the tag.
2. Create a release tag only when the maintainer asks for the release.
   Check that the tag does not exist, then create an annotated tag on
   `origin/main` and push it:

   ```
   git fetch origin main --tags
   git ls-remote --tags origin refs/tags/vX.Y.Z
   git tag -a vX.Y.Z origin/main -m vX.Y.Z
   git push origin vX.Y.Z
   ```

3. `.github/workflows/release-binaries.yml` runs on the tag. Its binding
   gate tests PowerIO.jl `main` against the tagged library before it builds
   the `powerio-capi` tarballs for `aarch64-apple-darwin`,
   `aarch64-linux-gnu`, `x86_64-apple-darwin`, `x86_64-linux-gnu`, and
   `x86_64-w64-mingw32` with the release features
   `matrix,gridfm,dist,prob`. It runs PowerIO.jl's
   `gen/update_artifacts.jl` on the tarballs, installs each one as the
   artifact PowerIO.jl will pin, and runs the PowerIO.jl tests against it on
   its platform. Only then does it stage a **draft** GitHub release with the
   five assets.
4. A human inspects and publishes the draft. Publishing starts `python.yml`
   (PyPI), `crates.yml` (crates.io: `powerio-core`, `powerio-water`,
   `powerio-archive`, `powerio-tx`, `powerio-dist`, `powerio-tnd`, `powerio-prob`,
   `powerio-synth`, `powerio-matrix`, `powerio`, and
   `powerio-cli`, in dependency order), and `npm.yml` (npm: the
   `wasm-pack --target web` build of `powerio-wasm` as the `powerio-wasm`
   package, after `cargo test -p powerio-wasm` and a check that the package
   states the release version). They deploy through the `pypi`,
   `crates-io`, and `npm` environments, which wait for the maintainer's
   approval. A rerun skips files and versions already published. A crate's first
   version cannot use trusted publishing, so a release that adds a crate
   runs `scripts/release-verified.py` with `--bootstrap-crate <name>`: after
   `crates.yml` fails at the new crate, it publishes that crate with the
   maintainer's local Cargo credentials and reruns the job. Then configure
   the crate's trusted publisher (repository `eigenergy/powerio`, workflow
   `crates.yml`, environment `crates-io`). npm likewise accepts a trusted
   publisher only for an existing package, and `npm.yml` publishes with no
   token, so until `powerio-wasm` exists its publish job fails and names
   `scripts/npm-bootstrap.sh vX.Y.Z`. The maintainer runs that once with a
   local `npm login`: it publishes the tarball the workflow built (or, with
   `--build`, one built from the tag) and prints the trusted publisher to
   configure (repository `eigenergy/powerio`, workflow `npm.yml`,
   environment `npm`).
5. Publishing also runs `.github/workflows/notify-powerio-jl.yml`, which
   starts PowerIO.jl's Release workflow; its hourly schedule is the backstop.
   That workflow sets the Julia version, pins the release tarballs in
   `Artifacts.toml`, runs the Julia tests against them, pushes the release
   commit to PowerIO.jl `main`, and asks JuliaRegistrator to register it.
   Within a release series, releasing needs no PowerIO.jl change. The
   PowerIO.jl repository variable `RELEASE_HOLD=true` pauses it.

## Layout

```
powerio-archive/src           lib.rs (ZIP index/cache/limits), preflight.rs, local.rs
powerio-core/src              module.rs (PioModule<T>), source.rs, output.rs,
                              diagnostic.rs, codes.rs, error.rs, records.rs,
                              time_series.rs, scenario.rs, component_id.rs,
                              validation.rs (limits), bounded.rs, nonfinite.rs,
                              cim.rs (shared CIM vocabulary, MG-RAVENS profiles),
                              element_map.rs (emit's element map and builder)
powerio-tx/src                network.rs (BalancedNetwork and its tables),
                              indexed.rs, hvdc.rs, lcc.rs, normalize.rs,
                              operations.rs, dc.rs, gen_cost.rs,
                              geo/ (layer.rs, pwd.rs),
                              contingency/ (.con, .sub, .mon: mod.rs, lexer.rs,
                              resolve.rs, expand.rs, sub.rs, mon.rs),
                              collect.rs, diagnostics.rs, error.rs, version.rs
powerio-tx/src/format         mod.rs (parse, emit, TargetFormat, EmitOptions),
                              routing.rs (tokens, JSON classification), xml.rs,
                              decode.rs, union_find.rs,
                              matpower/, psse.rs, rawx.rs, xiidm.rs, cgmes/,
                              ucte/, ieee_cdf.rs, powerworld/ (auxiliary, pwb,
                              pwd, map, objects),
                              pslf.rs, powermodels.rs, egret.rs, pandapower.rs,
                              pypsa.rs, surge.rs, goc3.rs, opfdata.rs,
                              ravens.rs (balanced MG-RAVENS profile)
powerio-tnd/src               integrated.rs, transform.rs, formats/sincal/,
                              formats/ravens.rs (profile dispatch)
powerio-dist/src              model.rs, convert.rs, dss/, pmd/ (read, write,
                              math/ for the MATHEMATICAL model), bmopf/, cim/,
                              ravens/ (multiconductor MG-RAVENS), graph.rs,
                              geo.rs, kron.rs, lindist3flow.rs, readiness.rs,
                              collect.rs, diagnostics.rs, error.rs
powerio-water/src             model.rs (WaterNetwork), inp.rs (reader, writer),
                              hydraulics.rs (HydraulicSnapshot), controls.rs,
                              energy.rs, map.rs (coordinates, backdrop),
                              diagnostics.rs
powerio-study/src             experimental typed study DAG, validation,
                              deterministic compilation, and test execution
powerio-prob/src              operating/, instance/, solution/, update.rs,
                              reference.rs, goc3/, formats/ (goc3, opfdata, pypsa),
                              diagnostics.rs, error.rs
powerio-matrix/src            matrix/ (bprime, bdoubleprime, ybus, lacpf,
                              incidence, adjacency, laplacian, sensitivity,
                              multiconductor, triplet), dc_operators.rs,
                              ac_jacobian.rs, dcopf/ (prep, nodal, limits, bundle),
                              acopf.rs, opf.rs, io/ (mtx, meta, sensitivity, gridfm),
                              lindist3flow*.rs (LinDist3Flow OPF and PF),
                              pipeline.rs, stated_state.rs, synth/, diagnostics.rs,
                              error.rs
powerio/src                   lib.rs (parse, emit), value.rs (PioValue), ir.rs,
                              stored/ (dto.rs, convert.rs), formats.rs, transform.rs,
                              write.rs, gridfm.rs, dist_geo.rs, collect.rs, codes.rs
powerio-cli/src               main.rs (clap), lib.rs, cases.rs, module_io.rs, codes.rs,
                              invariants.rs, corpus/, tui/
powerio-py/src/lib.rs         the PyO3 extension, module `powerio._powerio`
python/powerio                the package (__init__.py, dist.py, mcp/, stubs)
powerio-capi/src              lib.rs (pio_*), diagnostics.rs; include/powerio.h
scripts/                      CI gates (ci-mirror.sh, ci-clippy.sh, check-*),
                              header checks, release checks
tests/data                    shared fixtures
evals/                        validation, PowSybl, performance, and allocation harnesses
fuzz/                         libFuzzer targets (detached workspace)
docs/                         the mdBook guide, the schema archive, release notes
```

## Things to know before editing

- **How a change reaches review.** Follow CONTRIBUTING.md: an agreed plan in
  an issue before a design decision (a small fix that restores documented
  behavior goes straight to a pull request), one change per pull request
  against `main`, by default at most three pull requests awaiting review per
  author, the checks for the change run locally, and a description that
  covers the whole diff. Agent-written pull requests follow it the same way.
- **Workspace split.** `powerio-matrix` depends on `powerio-core`,
  `powerio-tx`, `powerio-dist`, and `powerio-prob`; the `powerio` facade
  re-exports matrix types behind the `matrix` feature. Do not introduce a
  facade cycle.
- **Clippy must match CI.** Root `cargo clippy --all-targets` skips feature
  combinations and the PyO3 extension. Run `bash scripts/ci-clippy.sh` before
  pushing Rust, C ABI, matrix, feature, or Python extension changes.
- **SINCAL is the `sincal` feature.** The facade enables `powerio-tnd/sincal`
  by default. Within the workspace, the dist crate depends only on core and
  the tx crate on core and `powerio-archive` (for CGMES ZIPs); they own
  neither SINCAL adapters nor SQLite. The tnd crate is format neutral
  by default. Keep the no-default-features and wasm32 checks green.
- **One Python wheel (maturin mixed layout).** `powerio-py/` compiles to the
  native module `powerio._powerio`; `python/powerio/` is the pure Python
  wrapper that turns COO triplets into `scipy.sparse` and NetworkX. The
  triplets cross as plain Python lists, so `import powerio` pulls in nothing
  but the interpreter; SciPy, NumPy, NetworkX, and Polars are extras.
- **Lossless same format emission.** A parse retains the source bytes on the
  module and emission returns them, so `parse` then `emit` keeps the exact
  bytes. The retained bytes do not belong to the network value. Do not
  reformat through `f64` round trips or drop fields the typed model ignores.
- **Two tier fidelity.** Same format round trip is byte exact. Cross format
  emission keeps maximal fidelity and reports anything the target cannot
  represent through a `Diagnostic`; never drop it silently. The conversion
  matrix test in `powerio-cli/tests/conversion_matrix_report.rs` grades each
  cell by its worst finding and pins every cell's level and finding codes in
  `powerio-cli/tests/conversion_matrix.baseline`; an intentional change
  regenerates that file with `POWERIO_MATRIX_BLESS=1` in the same PR.
- **Adding a format.** A reader produces the value its supported profile
  declares. Balanced formats meet at `BalancedNetwork`; conductor resolved
  formats meet at `MulticonductorNetwork`. Register the token in
  `powerio-tx/src/format/routing.rs`, the diagnostics family in
  `powerio-tx/src/diagnostics.rs` (or `powerio-dist/src/diagnostics.rs` for
  a distribution format), the facade metadata in `powerio/src/formats.rs`,
  and the CLI token in `FormatArg` in `powerio-cli/src/main.rs`. Format enums are nonexhaustive and bindings use
  stable names rather than integer positions.
- **Element maps.** A balanced writer records which row each bus, branch,
  and generator became as it writes the row: start a builder with
  `format::element_map::builder(net, target)`, call its `bus`, `branch` (with
  `flip`), or `generator` method with the element's module position and a
  `RowRef`, and attach it with `TextEmission::with_element_map`. The emit
  path finishes it and refuses two elements on one row or key. Each target's
  test lives in `powerio/tests/element_map_<format>.rs` over the shared
  harness in `powerio/tests/common/element_map.rs`.
- **PowerIO IR.** `serialize` and `deserialize` move `PioModule<PioValue>`.
  Retained source bytes are not serialized. The header is `"schema": "pio-ir"`
  with `"version"` naming the release whose schema the document follows;
  `IR_VERSION` in `powerio/src/lib.rs` is that release for this build. The
  reader accepts its own release series (one minor release before 1.0, such as
  0.12.x; one major release from 1.0 on) and the integer version `2` every
  0.11 release wrote. Within a
  series, releases add structural types and existing type layouts and
  meanings stay unchanged; older readers reject types they do not implement.
  The DTOs in `powerio/src/stored/dto.rs` define the document layout.
  Regenerate the schema named by `IR_SCHEMA_ID`, currently
  `docs/schema/pio-ir/0.12.7/schema.json`. Every release adds its own
  `pio-ir/<release>/schema.json`; `IR_VERSION` is at or after the workspace
  version and equals it in a release. Published schema files, including all
  of `pio-ir/2/`, remain byte-exact.
- **C ABI compatibility.** A program compiled against the header of release
  X.Y.Z works with any library from the same release series (the same major
  and minor numbers before 1.0, the same major number from 1.0 on) at X.Y.Z
  or newer. Within a release series the C ABI only gains symbols: never
  remove a `pio_*` function, struct, or `#define`, and never change a
  signature or struct layout. `scripts/check-capi-header.py` (in
  `semver.yml`) compares `powerio.h` with the latest release header; a break
  needs the `semver-major` label and lands in the next release series.
- **Bindings stay typed and lazy.** C calls `pio_module_value`, checks the
  structural type, and requests an owner rooted typed handle. Python reads
  `module.value`; Julia dispatches on `PioModule{T}`. Typed access does not
  serialize or clone a module value. A new `pio_*` entry point fails
  `julia-binding.yml` until the PowerIO.jl companion branch of the same name
  calls it or lists it in `gen/unbound_entry_points.txt` with a reason.
- **Bus IDs.** Source bus ids are the source's own; `IndexedNetwork::bus_index(id)`
  is the only mapping into dense `[0, n)`. Do not clamp out of range; return
  `Error::UnknownBus`.
- **`BR_B` is already per unit.** Never divide by `base_mva` again.
- **`tap == 0` means `tap = 1`.** Use `Branch::calc_effective_tap()`.
- **MATPOWER FDPF matrices.** `calc_bprime_matrix` follows MATPOWER `makeB`
  `Bp` and `calc_bdoubleprime_matrix` follows `Bpp`, as listed under matrix
  outputs above. `Y_bus` keeps taps and shifts.
- **Public DC matrices.** Match PowerModels exactly. `A` is branches by
  buses, `A[e, from] = +1`, `A[e, to] = -1`. `SeriesSusceptance` uses
  `imag(inv(r + im*x))`, `TapAdjustedReactance` uses `-1/(x*tap)`, and
  `ReactanceOnly` uses `-1/x`. `B = A' * Diagonal(b) * A`,
  `Bf = Diagonal(b) * A`, `p_shift = A' * (b .* shift)`,
  `p_bus = -B * va + p_shift`, `p_branch = -Bf * va + b .* shift`. The DC
  OPF bundle files use positive susceptance magnitudes and a bus by branch
  incidence; the sign conversion happens while filling the output.
- **DC OPF preparation lives in `powerio-matrix/src/dcopf/`.** `prep.rs`
  keeps generator space parameters, and `calc_nodal_generator_data()`
  scatters them to bus space through `C_g`. Cost map: MATPOWER
  `c2 p² + c1 p` becomes `q = 2c2`, `c = c1`, with `c0` retained. Per unit by
  default: `Units::PerUnit` scales `q` by `base²` and `c` by `base`.
- **A bus can host several generators.** `nodal.rs` sums the bounds, which
  is exact, and combines the cost curves by the parallel rule
  `q = 1/Σ(1/qᵢ)`, the curve of the least cost split, which is an
  approximation. One generator at a bus passes through unchanged.
- **A leading cost coefficient can be a rounding artifact.** A model 2 row
  that states a linear curve often carries a quadratic term near `1e-17`.
  `GenCost::LEADING_COEFF_TOL` (`1e-12`) is the tolerance the quadratic
  projections apply before counting the row's degree.
- **Thermal ratings are numeric.** `0.0` is a zero bound; `f64::INFINITY`
  imposes no thermal constraint. Neither changes equipment status. Readers and
  writers translate format-specific conventions. The opt in
  `synthesize_unrated_limits` build option replaces only infinity with
  `Branch::synthesize_rate_a`. `angmin` and
  `angmax` are degrees in the neutral model and radians after
  `to_normalized`; the builders convert so a raw case and its normalized form
  get the same bound.
- **`gen` and `gencost` are optional.** A power flow case with no `mpc.gen`
  parses with an empty generator table; the OPF builders return
  `Error::NoGenerators`.
- **Reference buses are a set, grounded one row and column each.**
  `IndexedNetwork::reference_bus_indices` returns every `BusType::Ref`; the
  builders ground the whole set, so a network needs one reference per
  connected component (`IndexedNetwork::check_reference_coverage`).
  `reference_bus_index` is the exactly one convenience query. Instances
  carry the set as `ReferenceBuses`, which has no `first()`: a consumer
  picks `iter()` or `single()` (`Error::ReferenceBusCount`).
- **PTDF and LODF need a solve.** `matrix::sensitivity` factors the
  reference grounded DC matrix; `SensitivitySolver` is `Auto`, `Dense`, or
  `Sparse`. Factor once and reuse scratch buffers.
- **MTX output is lower triangle, 1 based.** `sprs` writes the upper
  triangle, so `io::mtx::emit_mtx` ships its own emitter.
- **`CooBuilder`** in `matrix/triplet.rs` is HashMap COO: each insert
  deduplicates its `(i, j)` entry in O(1) amortized time.
- **The TUI lives in the CLI crate** under `powerio-cli/src/tui/` and is
  testable through `ratatui::backend::TestBackend`.
- **Graph data.** `IndexedNetwork::branch_edges()` yields `(branch, from, to)`
  for each in-service branch over dense bus indices, so a caller builds a graph
  with any library. No graph crate type is in the public API: a pre-1.0
  dependency in a public signature would hold PowerIO below 1.0.
- **Format validation needs Julia and Python oracles.** The harnesses under
  `evals/validation/` and `evals/powsybl/` check the readers and writers
  against PowerModels.jl, PowSybl, and the Python tools; they do not run in
  plain `cargo test`. The all pairs `powerio-tx/tests/roundtrip_formats.rs`
  does.

## Test fixtures

`tests/data/case{9,14,30,57,118}.m` and `case2869pegase.m` are vendored
verbatim from `https://github.com/MATPOWER/matpower/tree/master/data`
(BSD-3). Also `t_case9_dcline.m` and `t_case9_oos.m` (MATPOWER), `pglib/`
(PGLib OPF, MIT), the PowSybl Core files under `tests/data/xiidm/powsybl`,
`tests/data/ucte`, `tests/data/ieee-cdf`, and two revision 32 cases in
`tests/data/psse` (MPL-2.0), and the distribution fixtures under
`tests/data/dist`. The other `psse/*.raw` files and `tests/data/cgmes` are
hand written for this repository. `tests/data/README.md` and the README in
each directory record the source and license of every file. `tests/data/pandapower/example.json` was written by
pandapower 3.2.2 and `tests/data/pypsa/example/` by PyPSA 1.2.2; both are
committed byte exact as the tool wrote them.

Use the smallest fixture that exercises the behavior under test. Never add a
fixture larger than 100 KiB unless the user explicitly approves that exact
file after being told its byte count, line count, source, license, and
effect on the pull request. Approval of a broader implementation plan does
not authorize vendoring its test data. Do not commit a fixture without a
license that permits redistribution. Prefer synthetic fixtures unless byte
exact source fidelity is the behavior under test. Run `wc -lc` and inspect
`git diff --stat` before committing any new fixture.

## Relationship to GridFM

PowerIO is the Rust data layer beneath `gridfm-datakit` (Python, scenario
generation) and `gridfm-graphkit` (PyTorch Geometric, GNN training). The
`gridfm` subcommand (`io::gridfm`, `--features gridfm`) emits the
`bus_data`, `gen_data`, `branch_data`, and `y_bus_data` Parquet tables that
match gridfm-datakit's column schema, under `<out>/<case>/raw/`, so
gridfm-graphkit's `HeteroGridDatasetDisk` loads PowerIO output directly.
PowerIO has no solver, so a case is one snapshot: voltages and dispatch are
the case's stored values and branch flows are computed from them. A scenario
batch (`emit_gridfm_batch` and `GridfmSnapshot`, or several `gridfm` CLI
inputs) row stacks snapshots that share one base element set, keyed by the
`scenario` column.
