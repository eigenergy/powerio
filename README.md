# PowerIO

[![Rust](https://github.com/eigenergy/powerio/actions/workflows/rust.yml/badge.svg?branch=main)](https://github.com/eigenergy/powerio/actions/workflows/rust.yml)
[![Python](https://github.com/eigenergy/powerio/actions/workflows/python.yml/badge.svg?branch=main)](https://github.com/eigenergy/powerio/actions/workflows/python.yml)
[![Julia binding](https://github.com/eigenergy/powerio/actions/workflows/julia-binding.yml/badge.svg?branch=main)](https://github.com/eigenergy/powerio/actions/workflows/julia-binding.yml)
[![crates.io](https://img.shields.io/crates/v/powerio)](https://crates.io/crates/powerio)
[![docs.rs](https://docs.rs/powerio/badge.svg)](https://docs.rs/powerio)
[![PyPI](https://img.shields.io/pypi/v/powerio)](https://pypi.org/project/powerio/)
[![MSRV 1.89](https://img.shields.io/badge/MSRV-1.89-blue.svg)](https://github.com/eigenergy/powerio/blob/main/Cargo.toml)
[![License: MIT OR Apache-2.0](https://img.shields.io/badge/license-MIT%20OR%20Apache--2.0-blue.svg)](https://github.com/eigenergy/powerio/blob/main/LICENSE-MIT)

<p align="center">
  <img
    src="https://raw.githubusercontent.com/eigenergy/powerio/60e0126c/docs/src/assets/powerio-hero.png"
    alt="PowerIO format and matrix flow"
    width="720"
  >
</p>

PowerIO reads power system data into typed values, writes those values back
out in the formats other tools read, and builds the sparse matrices and graph
data that solvers consume. The core is Rust, and the Python package, the
Julia package [PowerIO.jl](https://github.com/eigenergy/PowerIO.jl), and the
C ABI expose the same operations under the same names.

A parse returns a `PioModule`, which is one typed value together with its
sources, diagnostics, source map, and history. Depending on what the source
declares, the value is a network, an operating point, a calculation instance,
a solution, a time series, a scenario set, a geographic layer, or a PSS/E
contingency analysis file.

[Convert files in the browser](https://powerio.dev/convert/), including mixed
transmission and distribution batches. Files stay on the computer.

## Install

```sh
cargo add powerio                 # parsing, emission, PowerIO IR
cargo add powerio -F matrix       # and sparse matrices, sensitivities, graph data
pip install powerio               # pip install 'powerio[all]' adds SciPy, NetworkX, Polars
julia -e 'using Pkg; Pkg.add("PowerIO")'
cargo install powerio-cli         # the powerio command
```

## Convert a file

Pass a filename or a `pathlib.Path` directly. For this example, download
[case9.m](https://github.com/eigenergy/powerio/blob/main/tests/data/case9.m). PowerIO detects MATPOWER from
the input and writes the requested format to the destination.

```python
import powerio

src = powerio.parse("case9.m")
result = powerio.emit(src, "powersystems-json", "case9.ps.json")
print(result.id_map["bus"])
```

## Convert a two-bus case

Install `powerio` with Python 3.11 or newer. Run this example without
downloading a case or installing any optional packages. The two source
bus IDs are 10 and 20. PowerIO first returns the unchanged input bytes,
then writes a PowerModels document and reads it back.

<!-- ANCHOR: quickstart -->
```python
import powerio

case = b"""function mpc = two_bus
mpc.version = '2';
mpc.baseMVA = 100;
mpc.bus = [
  10 3  0  0 0 0 1 1 0 110 1 1.1 0.9;
  20 1 25  5 0 0 1 1 0 110 1 1.1 0.9;
];
mpc.gen = [10 25 5 30 -30 1 100 1 50 0];
mpc.branch = [10 20 0.01 0.1 0 50 50 50 0 0 1 -360 360];
"""
module = powerio.parse(case, format="matpower")
assert module.value.n_buses == 2
assert powerio.emit(module, "matpower").text.encode() == case

result = powerio.emit(module, "powermodels-json")
for diagnostic in (*module.diagnostics, *result.diagnostics):
    print(diagnostic.code, diagnostic.message)
converted = powerio.parse(result.text.encode(), format="powermodels-json")
print(converted.value.n_buses, "buses")
```
<!-- ANCHOR_END: quickstart -->

The last line prints `2 buses`. Inspect the diagnostic codes before
relying on a conversion. A successful parse can include warnings about
equipment or controls the target cannot represent.

## Run the nine-bus example

Save [case9.m](https://raw.githubusercontent.com/eigenergy/powerio/main/tests/data/case9.m)
in your working directory or copy it from `tests/data/case9.m`.
Choose one example to inspect the network and convert it to PSS/E RAW.
The Rust, Python and Julia examples also reproduce the MATPOWER file
byte for byte.

### Rust

<!-- ANCHOR: case9-rust -->
```rust,ignore
use powerio::{PioValue, emit, parse};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let module = parse("case9.m")?;
    let PioValue::BalancedNetwork(network) = module.value() else {
        panic!("expected a balanced network");
    };
    println!("{} buses", network.buses().len());
    for finding in module.diagnostics() {
        eprintln!("{}: {}", finding.code(), finding.message());
    }
    emit(&module, "matpower", "copy.m")?;      // the source bytes, unchanged
    let result = emit(&module, "psse", "case9.raw")?;
    for finding in result.diagnostics() {
        eprintln!("{}", finding.code());       // what PSS/E cannot carry
    }
    Ok(())
}
```
<!-- ANCHOR_END: case9-rust -->

### Python

<!-- ANCHOR: case9-python -->
```python
import powerio

module = powerio.parse("case9.m")
network = module.value
assert network.n_buses == 9
for finding in module.diagnostics:
    print(finding.code, finding.message)
powerio.emit(module, "matpower", "copy.m")   # the source bytes, unchanged
result = powerio.emit(module, "psse")        # text in memory
print(result.text.splitlines()[0])
for finding in result.diagnostics:
    print(finding.code, finding.message)
```
<!-- ANCHOR_END: case9-python -->

### Julia

<!-- ANCHOR: case9-julia -->
```julia
using PowerIO

module_ = parse("case9.m")
net = module_.value                          # BalancedNetwork
@assert length(net.buses) == 9
for finding in module_.diagnostics
    println(finding.code, " ", finding.message)
end
emit(module_, "matpower", "copy.m")          # the source bytes, unchanged
result = emit(module_, "psse")               # text in memory
@assert length(result.text) > 0
for finding in result.diagnostics
    println(finding.code, " ", finding.message)
end
```
<!-- ANCHOR_END: case9-julia -->

### Command line

```sh
powerio summary case9.m
powerio convert case9.m --to psse -o case9.raw
powerio serialize case9.m -o case9.pio.json
```

## Formats

Use the [format catalog](https://eigenergy.github.io/powerio/guide/format-catalog.html)
for reader and writer versions, feature flags and links to profile limits.
The [getting started guide](https://eigenergy.github.io/powerio/guide/getting-started.html)
runs a MATPOWER conversion in Rust, Python, Julia and the CLI.

For byte-exact replay, keep the unchanged module and request the original
format. For reuse in another process, save a supported value with
`serialize` and restore it with `deserialize`. PowerIO IR carries typed
data and history. The original file bytes remain in the live module.
Check [conversion evidence](https://eigenergy.github.io/powerio/guide/conversion-evidence.html)
for the electrical quantities verified on each case.

## Packages

Start with `powerio` in an application. The component crates let libraries
depend on just the layer they use.

| Crate | Provides |
|---|---|
| `powerio` | `PioValue`, `parse`, `emit`, `serialize`, `deserialize` |
| `powerio-core` | `Source`, `PioModule`, diagnostics, collections, destinations |
| `powerio-archive` | Bounded ZIP indexing and verified member reads |
| `powerio-tx` | `BalancedNetwork` and balanced format readers and writers |
| `powerio-dist` | `MulticonductorNetwork` and OpenDSS, PMD, BMOPF, CIM converters |
| `powerio-tnd` | Integrated transmission/distribution models, cross-model transforms, SINCAL, MG-RAVENS and pandapower three-phase dispatch |
| `powerio-prob` | Operating points, updates, calculation instances and solutions |
| `powerio-matrix` | Sparse matrices, sensitivities, DC OPF bundles and graph data |
| `powerio-synth` | Synthetic network generators for tests and benchmarks |
| `powerio-water` | `WaterNetwork`, the EPANET `.inp` reader and writer, and hydraulic snapshots |
| `powerio-cli` | The `powerio` command and its terminal interface |
| `powerio-py` | The native extension used by the Python package |
| `powerio-capi` | The C ABI, used by Julia and other FFI bindings |

`powerio-tx` and `powerio-dist` share `powerio-core` and nothing else, so a
distribution consumer pulls in no transmission code. `powerio-prob` is matrix
free. The `powerio` facade re-exports the component crates, with
`powerio-matrix` behind its `matrix` feature. Native SINCAL support is the
`sincal` feature, on by default; it brings in SQLite, so a
`wasm32-unknown-unknown` build with it needs a C compiler with a WebAssembly
backend, and `default-features = false` leaves it out.

## Documentation

- [Guide](https://eigenergy.github.io/powerio/guide/)
- [Core concepts](https://eigenergy.github.io/powerio/guide/concepts.html)
- [Formats and fidelity](https://eigenergy.github.io/powerio/guide/format-fidelity.html)
- [Matrices and graphs](https://eigenergy.github.io/powerio/guide/matrices.html)
- [Rust, Python, Julia, and C](https://eigenergy.github.io/powerio/guide/languages.html)
- [Migrating from 0.11](https://eigenergy.github.io/powerio/guide/migration-0.12.html)
- [Known limits and versions](https://eigenergy.github.io/powerio/guide/known-limits.html)
- [Rust API reference](https://eigenergy.github.io/powerio/powerio/)
- [PowerIO.jl](https://eigenergy.github.io/PowerIO.jl)
- [Contributing](https://github.com/eigenergy/powerio/blob/main/CONTRIBUTING.md)

## License

Apache License 2.0 or MIT License, at your option.
