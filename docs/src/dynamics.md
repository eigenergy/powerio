# Dynamics and DYR

## Representation decision

PSS/E `.dyr` is a dynamic-model file, not a power-flow network. PowerIO keeps
that distinction explicit: `.raw` is parsed by `powerio::parse` to a
`PioValue::BalancedNetwork`, while `.dyr` is parsed by `powerio::parse_dyr`
to a standalone `DynamicCase`. Pair the two with `DynamicStudy`; do not insert
dynamic records into `BalancedNetwork` or treat the raw model key as a typed
generator reference.

This separate Rust API is intentional. It establishes a stable boundary for
loss-preserving DYR records and generic bus association without prematurely
committing the cross-language `PioValue`, PowerIO IR, C ABI, Julia, or Python
representations to an incomplete dynamic-model schema.

## Parse and pair

The example below is compiled as the `dynamic_study` Cargo example. Run it in
a directory containing `case.raw` and `case.dyr` with
`cargo run -p powerio --example dynamic_study`.

```rust,ignore
{{#include ../../powerio/examples/dynamic_study.rs}}
```

`DynamicCase::records()` returns records in source order. Each record exposes
its first-field `key`, raw model name, optional device key, ordered parameter
tokens, source line, and record spelling. An unquoted key is a bus number,
returned by `bus_id()`; a quoted key names a device, as dc line models do
(`'DC1' 'CDC4T' ... /`), and `bus_id()` returns `None` for it. `DynamicCase::to_dyr_string()` returns the
original text exactly, including comments and formatting. `parse_dyr_bytes`
rejects invalid UTF-8 rather than replacing bytes.

## Linking guarantees and limitations

`DynamicStudy::unresolved_buses()` verifies only whether each generic DYR
bus ID occurs in the paired network, and skips records keyed by a device
name. Load models keyed by area, zone, or owner (for example `CLODAR`) state
that number where a bus would be, so the check can report them as unresolved
buses. It does **not** assert that the optional
`device_id` refers to a generator, load, or other particular equipment: the
meaning of that field and the association rule depend on the model family.
Unknown and user-defined models are preserved rather than rejected or
silently dropped. Parameters remain strings on the record; the typed views and
model-aware generator linking below read the models with a PSS/E schema.

## Typed model views and generator linking

`powerio::typed_model` reads these PSS/E Model Library records. The count
is the number of parameters after the device ID. Rust callers can inspect
the same list in `powerio::SUPPORTED_MODELS`.

| DYR model | Parameters |
| --- | ---: |
| `GENCLS` | 2 |
| `GENROU` | 14 |
| `GENROE` | 14 |
| `GENSAL` | 12 |
| `GENSAE` | 12 |
| `SEXS` | 6 |
| `ESAC1A` | 19 |
| `EXST1` | 12 |
| `TGOV1` | 7 |
| `GAST` | 9 |
| `HYGOV` | 12 |
| `IEEEST` | 19 |

Parameters keep PSS/E names, order and the
machine base; a Fortran `D` exponent (`1.0D0`) reads as `E`. A record of
another model, with the wrong parameter count, a non-numeric token, or an
integer code (`IEEEST` `ICS` and `IB`) that is not an integer in range returns
a `ModelError` and stays available raw. Other parameter values pass through
without range checks, and some zeros carry PSS/E meaning: a zero time
constant bypasses its block, and `GENCLS` with `H = 0` is an infinite bus.
The typed view never changes the retained records, so `to_dyr_string()` still
writes the source back byte for byte.

`DynamicStudy::machines()` (or `powerio::link_machines`) attaches the typed
records to the generators they name by `(bus, machine id)`. The PSS/E reader
keeps a machine id only when it differs from the positional default, so
`powerio::psse_machine_ids` rebuilds every generator's id with the writer's
allocation rule, and `powerio::generator_source_impedance` returns `ZSORCE`.
A machine id matches exactly; when no generator on the bus has it, the one
generator whose id matches ignoring ASCII case is used, and several such are
reported as ambiguous. Each generator gets at most one machine, exciter,
governor and stabilizer. As in PSS/E, which replaces a model of the same
category for a machine when a later DYR record states one, the last record of
a role wins and the replacement is reported. Every record that does not
attach is reported as a `LinkIssue`: untyped (naming the generator only for a
model known to attach to one), no such generator, out of service, ambiguous
id, or replaced.

Not implemented yet: typed views for further models, load and dc-line
models, DYR-to-DYD/SWI/PowerWorld AUX conversion, transient simulation
(tellegen's `rms` module consumes these views), and dynamics exposure through
PowerIO IR, C ABI, Julia, or Python. This is the initial public API boundary,
not a claim that those features are complete.
