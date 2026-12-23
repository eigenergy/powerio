# powerio-gas

The typed gas network records junctions, directed equipment, receipts, and an
optional schedule. Rates are kg/s in case orientation, pressure is bar absolute,
and inventory is kg. The explicit JSON reader retains source provenance in a
typed PowerIO module. Gas case handling stays separate from the electrical
facade and its portable value registry.

Use `GasCase::new` with the node, link, and receipt constructors to build a
snapshot from Rust. Use `Period::new` and `Schedule::default` to assemble a
schedule. Validate the completed case before solving. Both JSON entry points
use the same checks. Errors identify the field or reference and carry a code
from `powerio_gas::diagnostics::registry()`.

Period withdrawals are nonnegative. Receipt nominations and compressor ratios
respect the corresponding equipment bounds. A numerical start is a guess:
flows may be signed and guesses may be outside operating bounds. Pressures
must still be positive, receipt guesses nonnegative, and all values finite.

## Fixed-topology MATGAS snapshots

`read_matgas` reads literal SI tables and explicitly based per-unit cases.
It retains the source bytes. Positive flow follows the source endpoints.
For missing sound speed it uses the GasModels convention: squared speed
equals R T / M, with source `R` or 8.314 J/(mol K).

* Active resistors, storage and expansion candidates cause a refusal with the
  table and element ID. A junction must have positive minimum absolute pressure.
* Named columns on standard projected tables are refused. Named `pipe_data`
  extensions can supply `flow_min`, `flow_max`, and `flow_direction`. Rows
  align with source pipes, including inactive pipes. Each missing bound stays
  unspecified. Explicit zero and direction restrictions are preserved.
* Deliveries and signed transfers keep their ranges, dispatch flags, nominations,
  bids and offers. Positive terminal flow withdraws gas. SI bid and offer values
  are currency/kg. Explicit per-unit prices are divided by the mass-flow base.
  Compressor operating cost is retained in the source with a diagnostic because
  it prices compression power. Shaft power, valve control and regulator directionality are
  reported per device. A regulator's reverse bypass currently follows its
  signed lower flow limit.
* Pressure adjustments identify the affected junction. A zero equipment limit
  leaves that side of the junction interval unconstrained by the equipment.
  An out-of-range fixed pressure is refused.

The [pinned test case and reference calculation](tests/data/gasmodels/README.md)
exercise the parser independently of a gas flow solver.
