# Getting started

## Install

Rust:

```sh
cargo add powerio             # parsing, emission, PowerIO IR
cargo add powerio -F matrix   # and sparse matrices, sensitivities, graph data
```

Use Rust 1.89 or newer. Add the `gridfm` feature when your application reads
or writes GridFM Parquet directories: `cargo add powerio -F gridfm`.

Native SINCAL projects are the `sincal` feature, on by default. It compiles
SQLite, which a `wasm32-unknown-unknown` build needs a C compiler with a
WebAssembly backend for. A browser build that never reads SINCAL leaves it out:

```toml
powerio = { version = "0.11", default-features = false, features = ["matrix"] }
```

Such a build lists no SINCAL format and refuses a SINCAL source or target with
`REQUEST.SINCAL.FEATURE_DISABLED`.

Python:

```sh
pip install powerio           # parsing, emission, PowerIO IR
pip install 'powerio[all]'    # and SciPy matrices, NetworkX graphs, Polars for GridFM
```

Julia:

```julia
using Pkg; Pkg.add("PowerIO")
```

The `powerio` command:

```sh
cargo install powerio-cli
```

For C and C++, build the shared library from a checkout and include the
checked in header.

```sh
git clone https://github.com/eigenergy/powerio
cd powerio
cargo build -p powerio-capi --release --features gridfm
# target/release/libpowerio_capi.so (Linux), libpowerio_capi.dylib (macOS),
# or powerio_capi.dll (Windows); header powerio-capi/include/powerio.h
```

## Parse, inspect, emit

Download [case9.m](https://github.com/eigenergy/powerio/blob/main/tests/data/case9.m)
to your working directory for these examples. In a repository checkout, the
same file is `tests/data/case9.m`; pass that path when running from the root.

Rust. The example is a complete program; it imports only `parse`, `emit`, and
the `PioValue` enum, and `?` hands any failure to `main`.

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

Python:

```python
import powerio

module = powerio.parse("case9.m")
network = module.value                       # BalancedNetwork
for finding in module.diagnostics:
    print(finding.code, finding.message)
powerio.emit(module, "matpower", "copy.m")   # the source bytes, unchanged
result = powerio.emit(module, "psse")        # text in memory
result.text
result.diagnostics
```

Julia:

```julia
using PowerIO

module_ = parse("case9.m")
net = module_.value                          # BalancedNetwork
length(net.buses)                            # 9
module_.diagnostics
emit(module_, "matpower", "copy.m")          # the source bytes, unchanged
result = emit(module_, "psse")               # text in memory
result.diagnostics
```

Command line:

```sh
powerio convert case9.m --to psse -o case9.raw   # findings on stderr
powerio summary case9.m                          # counts, bases, and findings as JSON
```

## Edit a load and write a fresh MATPOWER file

Call `value_mut()` before changing the network. It discards the retained
bytes and the old source map. This example changes the load at bus 5 in
`case9.m` from 90 MW to 107 MW.

```rust,ignore
use powerio::{BusId, PioValue, emit, parse};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut module = parse("case9.m")?;
    let PioValue::BalancedNetwork(net) = module.value_mut() else {
        return Err("expected a balanced network".into());
    };
    let load = net.loads_mut().iter_mut()
        .find(|load| load.bus == BusId(5))
        .ok_or("missing load at bus 5")?;
    load.p = 107.0;
    emit(&module, "matpower", "edited.m")?;
    Ok(())
}
```

Use `stage_edit()` to try changes and commit them together with a history
entry. Dropping the candidate leaves the original module and replay intact.
For a transformation that produces a new value, `derive_value` and
`try_derive_value` record the operation and discard stale source bytes.

Reserve `map_value` and `try_map_value` for a change of representation,
such as wrapping an unchanged network in `PioValue`. They keep the source
bytes. Editing the load inside either closure can leave the output at
90 MW even when the in-memory load reads 107 MW.

## Keep a module for later

Use `serialize` to save the value with its diagnostics and history, then
`deserialize` to restore it in any PowerIO binding:

```rust,ignore
powerio::serialize(&module, "case9.pio.json")?;
let restored = powerio::deserialize("case9.pio.json")?;
```

```python
powerio.serialize(module, "case9.pio.json")
restored = powerio.deserialize("case9.pio.json")
```

```julia
serialize(module_, "case9.pio.json")
restored = deserialize("case9.pio.json")
```

PowerIO IR stores the typed data and source metadata. Original input bytes
stay in memory, so an unchanged parsed module can echo them, while a restored
module produces fresh output. Inspect the returned emission diagnostics when
exporting to another tool.

## Where next

- What each source parses to and what a module contains: [Core concepts](concepts.md).
- Balanced transmission cases: [Transmission networks](transmission.md).
- Conductor level distribution cases: [Distribution networks](distribution.md).
- Matrices, signs, units, and index mappings: [Matrices and graphs](matrices.md).
- What each reader keeps and each writer reports: [Formats and fidelity](format-fidelity.md).
- The same operations in each language: [Rust, Python, Julia, and C](languages.md).
