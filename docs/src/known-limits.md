# Known limits and versions

## Known limits

- Format profiles are bounded. PyPSA support covers the CSV electrical
  profile; multi carrier components, investment periods, and stochastic data
  are retained and reported rather than typed. Optional Python NetCDF/HDF5
  transports use this same profile; see [Sienna and pipeline exchange](sienna.md).
  Egret support is the scalar network profile with time series, with
  unit commitment fields outside it. OpenDSS support is the static circuit;
  load shapes and solve instructions are retained and reported. Distribution
  CIM support is the CIM100 node breaker profile with per phase equipment and
  the CIM16 LV feeder profile; controls, distributed energy resources, wire
  geometry, and limits are reported rather than mapped. A ZIP archive or a
  folder of related files is read through an [input collection](collections.md).
- DOE GO Challenge 3 problem data, DeepMind OPFData, PowerWorld PWB, and the
  IEEE Common Data Format are parse only, though a complete `AcScucSolution`
  does emit the official GO Challenge 3 solution file.
- PowerIO does not solve anything; instances feed external solvers.
- Rust preserves PSS/E `.dyr` records in a `DynamicCase`.
  `DynamicStudy::unresolved_buses()` checks bus numbers only.
  `DynamicStudy::machines()` matches supported machine and control models
  to generators by bus and machine ID and reports records it cannot link.
  Other models remain available as raw records. PowerIO does not simulate
  dynamics or convert them to DYD, SWI or PowerWorld AUX. See
  [the supported models and linking rules](dynamics.md#typed-model-views-and-generator-linking).
- Balanced to multiconductor construction, load linearized multiconductor
  admittance from an operating point, and a general multi period planning
  instance are not part of 0.12.
- The multiconductor to balanced transformation is Rust and Python only.
  Multiconductor admittance assembly,
  `powerio_matrix::calc_multiconductor_admittance_matrix`, is Rust only.
- Only the MATPOWER, PSS/E RAW, UCTE-DEF, and IEEE CDF readers attach source
  spans, marking the record each finding is about. Findings from the other readers, from
  transformations, and from writers have no byte range, and the text rendering
  of a diagnostic is still `CODE: message`.
- There is no one call `convert` in the library; you compose `parse` with
  `emit`. The command line does have `powerio convert`.
- The MATPOWER, PSS/E, and PowerWorld AUX readers tokenize without owned
  strings. PyPSA CSV, PSLF, and OpenDSS tokenize through owned strings, and
  the Egret, GO Challenge 3, OPFData, and pandapower readers decode through a
  generic JSON value tree first.
- Two sets of field names coexist, one per kind of binding. Rust records,
  Python dict rows, and PowerIO IR use the data model's names, derived from
  MATPOWER (`vm`, `pg`, `rate_a`, `tap`); the C ABI and Julia spell out the
  quantity and unit (`vm_pu`, `active_power_mw`, `rate_a_mva`, `tap_ratio`).
  Both are stable through 0.12.x.
- Python tables return dict rows; typed element views like Julia's are not
  offered yet.
- `serialize_diagnostics` returns the JSON text of a diagnostics array, where
  `serialize` returns an `EmitResult`: a diagnostics array is not a module
  document and has no artifacts or findings of its own.

## Third-party Rust types

A consumer can name the exact type returned by a PowerIO function, passed
as an argument or stored in a public field. It can also rely on a trait
implementation. For example, `SparseMatrix` is `sprs::CsMat<f64>`,
`PiModel::calc_block` returns four `num_complex::Complex64` values, and
`GridfmTables` exposes Arrow `RecordBatch` fields with `gridfm` enabled.

<!-- public-dependencies:start -->
| Rustdoc crate | Cargo series | Public paths | Defining PowerIO libraries |
| --- | --- | --- | --- |
| `anyhow` | 1 | `Result` | `powerio-cli` |
| `arrow_array` | 60 | `record_batch::RecordBatch` | `powerio-matrix` |
| `num_complex` | 0.4 | `Complex64` | `powerio-core`, `powerio-dist`, `powerio-matrix`, `powerio-tnd`, `powerio-tx` |
| `schemars` | 1 | `schema::Schema` | `powerio`, `powerio-core`, `powerio-dist`, `powerio-prob`, `powerio-tnd`, `powerio-tx`, `powerio-water` |
| `schemars` | 1 | `JsonSchema`, `generate::SchemaGenerator` | `powerio-core`, `powerio-dist`, `powerio-prob`, `powerio-tnd`, `powerio-tx`, `powerio-water` |
| `serde_core` | 1 | `de::Deserialize`, `de::Deserializer`, `ser::Serialize`, `ser::Serializer` | `powerio`, `powerio-cli`, `powerio-core`, `powerio-dist`, `powerio-matrix`, `powerio-prob`, `powerio-synth`, `powerio-tnd`, `powerio-tx`, `powerio-water` |
| `serde_core` | 1 | `de::DeserializeSeed`, `de::Error`, `de::MapAccess`, `de::Visitor`, `de::value::MapAccessDeserializer` | `powerio-core` |
| `serde_json` | 1 | `value::Value` | `powerio-cli`, `powerio-core`, `powerio-dist`, `powerio-tx` |
| `serde_json` | 1 | `map::Map` | `powerio-core`, `powerio-tx` |
| `sprs` | 0.11 | `sparse::CsMat` | `powerio-matrix` |
<!-- public-dependencies:end -->

These are the paths rustdoc resolves for each library with all features
enabled, including optional `schema` and `gridfm`. A path may name a
defining crate behind a re-export, such as `serde_core` behind `serde` or
`arrow_array` behind `arrow`. Consumers can use the public re-exports.
The inventory groups paths by the PowerIO libraries that name them
directly. Public re-exports of those libraries inherit the same obligations.

For the 1.0 review, the proposed default keeps the numerical types in these
compatible series throughout 1.x. Changing their identities would require a
breaking release or a parallel interface with explicit conversions. Review
the remaining traits, JSON values and error types before making the same
commitment. [Track the decisions in #1029](https://github.com/eigenergy/powerio/issues/1029).

Run the inventory from the repository root with Python 3.11 or newer and
the indicated Rust nightly. Review the diff before adding `--write` to
refresh this table. The standalone consumer checks the numerical types
against its own dependency versions.

```sh
rustup run nightly-2026-12-21 python3 scripts/check-public-dependencies.py
cargo check --manifest-path evals/public-api/Cargo.toml
```

## Path to 1.0

Keep the source and provenance in `PioModule`, the two electrical models
independent, and matrices and problem instances derived explicitly. New
formats can use those models. C and Julia handles keep their owner alive,
and Python exposes typed views lazily.

The 1.0 gates cover terminal powers, angle references, balancing and ratings
([#700](https://github.com/eigenergy/powerio/issues/700),
[#713](https://github.com/eigenergy/powerio/issues/713),
[#841](https://github.com/eigenergy/powerio/issues/841)). Require safe
edits, validated derived data, a reviewed public API diff, binding parity,
archived-schema reads and independently verified electrical agreement on
each supported profile. Report limitations explicitly.

CGMES difference models, multi-authority assembly and the DGS reader are
scheduled after 1.0 ([#459](https://github.com/eigenergy/powerio/issues/459),
[#457](https://github.com/eigenergy/powerio/issues/457),
[#150](https://github.com/eigenergy/powerio/issues/150)).

The C ABI and IR use the same compatibility boundary as the release.
Each published schema names its release, even if the layout is unchanged.
Published snapshots remain immutable. The release check compares the
schema identifier with the core version. Prerelease suffixes remain in
producer metadata. At 1.0 the stable series becomes 1.x.

## Versions

One PowerIO release version covers the Rust crates, the Python distribution,
and PowerIO.jl. The boundaries checked independently are:

| Boundary | Value in 0.12.x | Checked where | Moves when |
|---|---|---|---|
| PowerIO release | 0.12.z | the manifests, `powerio::VERSION`, `powerio.versions()`, `pio_version` | every release |
| C ABI | the release series, 0.12.x | `pio_version_numbers` against the header's `PIO_VERSION_*` at load | a release removes or changes a C symbol, which starts a new series |
| PowerIO IR | the release whose schema a document follows, `"0.12.0"` | the document header, `powerio::IR_VERSION` | every published release; supported types read within the same series, plus 0.11's `2` |
| Rust toolchain | 1.89 | `rust-version` in the workspace manifest, checked by CI | a dependency in the locked graph requires a newer compiler |
| Python | 3.11 or later | `pyproject.toml` | a dependency drops a version |

Within the 0.12.x series, releases are compatible: the public Rust, Python,
and Julia APIs only gain items, the C ABI only gains symbols, and a release
reads older documents in the series. An older reader can read newer documents
of types it supports and explicitly refuses unknown structural types. A break
to an existing type waits for the next series. Before 1.0 a series is one minor release, as Cargo defines it.
CI checks the publishable crates against the latest release tag with
cargo-semver-checks (`scripts/check-semver.sh`), and the C header against the
latest release header (`scripts/check-capi-header.py`); a pull request that
carries a break is labeled `semver-major`. See [PowerIO IR](pio-json-schema.md)
for the document rule and [From 0.11 to 0.12](migration-0.12.md) for what
changed.
