# Crate graph and architecture map

The balanced, multiconductor, water and gas models share source handling,
diagnostics and provenance in `powerio-core`. Each has its own types and
readers. `powerio-tnd` connects the two electrical models. `powerio-prob`
defines calculation instances and solutions without a sparse matrix
dependency. `powerio-matrix` builds operators for solvers downstream.

## Workspace dependencies

Read each row from the crate to its direct workspace dependencies.
The table includes optional edges even when a feature is disabled.
It excludes build and test dependencies. `facade-only` is the consumer
test that imports just `powerio`.

<!-- crate-graph:start -->

| Crate | Required dependencies | Optional dependencies |
| --- | --- | --- |
| `facade-only` | `powerio` | — |
| `powerio` | `powerio-archive`, `powerio-core`, `powerio-dist`, `powerio-prob`, `powerio-tnd`, `powerio-tx`, `powerio-water` | `powerio-matrix` |
| `powerio-archive` | `powerio-core` | — |
| `powerio-capi` | `powerio`, `powerio-core`, `powerio-dist`, `powerio-matrix`, `powerio-prob`, `powerio-tnd`, `powerio-tx` | — |
| `powerio-cli` | `powerio`, `powerio-core`, `powerio-dist`, `powerio-matrix`, `powerio-prob`, `powerio-synth`, `powerio-tx` | — |
| `powerio-core` | — | — |
| `powerio-dist` | `powerio-core` | — |
| `powerio-gas` | `powerio-core` | — |
| `powerio-matrix` | `powerio-core`, `powerio-dist`, `powerio-prob`, `powerio-synth`, `powerio-tx` | — |
| `powerio-prob` | `powerio-core`, `powerio-dist`, `powerio-tx` | — |
| `powerio-py` | `powerio`, `powerio-core`, `powerio-dist`, `powerio-matrix`, `powerio-prob`, `powerio-tnd`, `powerio-tx` | — |
| `powerio-synth` | `powerio-tx` | — |
| `powerio-tnd` | `powerio-core`, `powerio-dist`, `powerio-tx` | `powerio-archive` |
| `powerio-tx` | `powerio-archive`, `powerio-core` | — |
| `powerio-wasm` | `powerio` | — |
| `powerio-water` | `powerio-core` | — |

<!-- crate-graph:end -->

The `matrix` feature adds sparse operators to the facade. The `sincal`
feature adds the archive transport and SQLite adapter to `powerio-tnd`.
The facade enables `sincal` by default. Consumers can disable it without
losing the models or their composition interfaces. See [Integrated
transmission/distribution modeling](tnd.md) for the cross-model rules.

The [architecture tests](https://github.com/eigenergy/powerio/blob/main/powerio/tests/crate_graph.rs)
check the model boundaries and compare the table with `cargo metadata`.
After reviewing a manifest change, refresh the table with

```sh
POWERIO_UPDATE_CRATE_GRAPH=1 cargo test -p powerio --test crate_graph
```

## Components

![The PowerIO component map: powerio-core at the bottom; powerio-tx and powerio-dist as independent siblings above it; powerio-prob over both networks; powerio-matrix over the networks and prob; the powerio facade over the component crates with an optional matrix feature edge; powerio-cli, powerio-capi, powerio-py, and powerio-wasm over the facade; solvers consume instances from powerio-prob and the GridFM pipeline reads Parquet datasets from powerio-matrix.](assets/architecture.svg)

The facade does not force a consumer to depend on every component crate, and
the two network crates are siblings with no edge between them. Solvers consume
instances but sit outside PowerIO, and their workspaces and numerical caches
stay outside with them.

## Preparing independent line outages

The [DC contingency example](https://github.com/eigenergy/powerio/blob/main/powerio/examples/dc_contingency.rs)
prepares one input per opening at fixed dispatch. Run it from the workspace
with `cargo run -p powerio --example dc_contingency`.

Set equipment powers before building the DC instance. Use one
[PSS/E equipment index](https://github.com/eigenergy/powerio/blob/main/powerio-tx/src/contingency/resolve.rs)
for expansion, outage resolution and monitor resolution on that network.
Apply each opening to a fresh clone. A
[calculation update](https://github.com/eigenergy/powerio/blob/main/powerio-prob/src/update.rs)
rebuilds bus specifications from equipment. The example checks that DC IR
can represent the specifications before applying updates.

The application keeps the original selections and diagnostics, including
rules that expand to no cases. It associates each outcome with the effective
input and expanded position because names can repeat. It also chooses how
to handle islands and when to reuse numerical work.

## Data flow

![The PowerIO data flow: a Source of named immutable bytes enters parse, which produces a PioModule holding the typed value, retained source, diagnostics, and history; time series and scenario sets expose owner rooted typed entries through indexing and iteration; to_balanced derives a balanced module from a multiconductor module with reported assumptions and losses; calc operations return matrices and vectors with element mappings; emit produces grid exchange formats; serialize and deserialize connect the module to PowerIO IR.](assets/dataflow.svg)

Every arrow out of the module is an explicit call that returns diagnostics;
nothing is transformed as a side effect of something else.

The diagram sources are in `docs/diagrams/*.dot`.
`scripts/check-architecture-map.py` checks the drawn crate edges against
`cargo metadata` and, with `--render`, regenerates the images.

## Why `powerio-archive` is separate

The shared-collection plan [#774](https://github.com/eigenergy/powerio/issues/774)
introduced this boundary in [#776](https://github.com/eigenergy/powerio/pull/776).
It owns model-neutral ZIP transport: bounded metadata indexing, normalized
entry names, overlap and descriptor checks, and size/CRC-verified entry reads.
It never extracts files or decides which electrical model a file contains.
The facade owns case discovery, manifests, dependency observations, and nested
collection selection. CGMES and SINCAL also reuse the crate's bounded reading
primitives; they do not yet use its complete collection inventory.

This separation keeps ZIP dependencies out of `powerio-core`, and lets lower
format adapters share the same transport primitives without depending on the
facade. It also makes the hostile-input tests usable independently of network
parsing. Moving these functions into the facade would introduce a dependency
cycle; moving them into core would add archive concerns to every core consumer.
A separate crate is not a requirement of the file format, but it is a useful
boundary for the current dependency graph. Its cost is another published crate
and release bootstrap step. An inventory is not a certificate that every
unread entry has passed CRC validation, nor a bound on subsequent electrical
model allocations; callers still inspect diagnostics and apply model limits.
