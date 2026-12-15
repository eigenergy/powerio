# powerio-water

Water distribution networks for PowerIO: a typed `WaterNetwork`, a lossless
EPANET `.inp` reader and writer, and an SI hydraulic view for solvers. The
crate depends on `powerio-core` only; it has no electrical network, matrix,
or solver dependency.

- `parse` reads an `.inp` file into a `PioModule<WaterNetwork>` that keeps
  the source bytes, so `emit_inp` of an unedited module returns them
  exactly. An edited module is written canonically: comments dropped,
  whitespace normalised, every value kept, and the sections the model does
  not type (rules, quality, reporting, and the rest) written back line for
  line.
- `[CONTROLS]` and `[ENERGY]` read as typed data.
- A comment in `[COORDINATES]` that starts with an EPSG code
  (`;EPSG:7855 GDA2020 / MGA zone 55`) sets `coordinate_system`; EPANET has
  no field for it. `powerio_core::crs` converts the common codes.
- `hydraulics::HydraulicSnapshot` converts the network at one instant to SI
  units: junction demands from their patterns, Hazen–Williams,
  Darcy–Weisbach, or Chezy–Manning resistances, pump head curves at their
  speed, tank geometry, and each pump's efficiency and energy price.
  `build_with` applies an operating state (link statuses and settings, tank
  levels) on top of the file's.

## Example

```rust,no_run
let module = powerio_water::parse(powerio_core::Source::open("Net1.inp")?)?;
let snapshot = powerio_water::hydraulics::HydraulicSnapshot::build(
    module.value(),
    0,
    Default::default(),
)?;
println!("{} nodes, {} links", snapshot.nodes.len(), snapshot.links.len());
# Ok::<(), powerio_core::Error>(())
```

## Coverage

General purpose valves and valves whose setting is a curve parse and
write, but a hydraulic snapshot reports them as unsupported. Water quality
sections are retained, not typed. [tellegen](https://github.com/eigenergy/tellegen)'s
`tellegen-water` solves snapshots (EPANET's global gradient algorithm, a
convex content model, and complementarity formulations) and simulates and
schedules over them.
