# Formats and fidelity

The [format catalog](format-catalog.md) lists each format token and its read
and write support. Use the conventions below to interpret units, signs,
source retention and conversion diagnostics. The
[conversion evidence](conversion-evidence.md) lists the independent checks.

## Conventions

PowerIO's numeric conventions follow MATPOWER and PowerModels.jl. For each
quantity the table gives the reference implementation and the matching PowerIO
code:

| Quantity | Convention | Reference | powerio |
| --- | --- | --- | --- |
| Bus type codes | \\(1 = \mathrm{PQ}\\), \\(2 = \mathrm{PV}\\), \\(3 = \mathrm{ref}\\), \\(4 = \mathrm{isolated}\\) | MATPOWER `idx_bus` | `network::BusType` |
| Impedance, susceptance | per unit on `baseMVA`, never rescaled | MATPOWER `idx_brch` (`BR_B` already per unit) | `matpower` |
| Branch terminal admittance | MATPOWER `BR_B` splits half to each end; richer sources use canonical `g_fr`/`b_fr`/`g_to`/`b_to`; one-value targets receive the total susceptance projection | PowerModels `matpower.jl`; MATPOWER `idx_brch` | `network::BranchCharging`, `Branch::calc_terminal_charging` |
| Tap ratio | `0` means a line (treated as `1`); nonzero is a transformer | MATPOWER `idx_brch` `TAP` | `Branch::calc_effective_tap` |
| Phase shift, angle | degrees in the model; PowerModels JSON carries radians | PowerModels `make_per_unit!` | `powermodels-json` |
| Angle limits | `angmin`/`angmax` default ±360 (unconstrained) | MATPOWER `idx_brch` `ANGMIN`/`ANGMAX` | `Branch::has_angle_limits` |
| pandapower/PyPSA impedance | line `r/x` are converted between per unit and ohms with \\(Z_{\mathrm{base}} = V_{\mathrm{kV}}^2 / \mathrm{baseMVA}\\); pandapower line charging is capacitance per km (`c_nf_per_km`, converted via \\(2\pi f \ell Z_{\mathrm{base}}\\)); PyPSA line `b` is siemens | pandapower PPC conversion, PyPSA static components | `pandapower-json`, `pypsa-csv` |
| dcline `Pt`/`Qf`/`Qt` | sign flips vs MATPOWER | PowerModels `matpower.jl` | `powermodels-json` |
| Generator cost | \\(c_2 p^2 + c_1 p\\) maps to \\(q = 2c_2\\), \\(c = c_1\\); coefficients high order first | MATPOWER `idx_cost`, egret `matpower_parser` | `GenCost::calc_quadratic` |
| `source_id` | `["bus", id]` for bus-tied elements | PowerModels `matpower.jl` | `powermodels-json` |
| PSLF shunts | EPC `pu_mw`/`pu_mvar` are per unit on `sbase`; `Shunt` stores MW/MVAr at \\(V = 1\\) | paired EPC/RAW case checks | `pslf` |
| DOE GO Challenge 3 | an input/problem data file parses to `AcScucInstance`; one `Source` containing that file and its matching output/solution data file parses to `AcScucSolution`; `instance.network()` returns the shared `BalancedNetwork` | pinned GO-3 data model, C3DataUtilities, and GOC3Benchmark.jl D1/D2/D3 files | `powerio::parse`, `powerio::emit` |
| Surge angles | Surge JSON carries voltage angles, phase shifts, and angle limits in radians; `BalancedNetwork` stores degrees | Rust Surge round trip tests | `surge-json` |
| DeepMind OPFData JSON | DeepMind OPFData carries p.u. powers and radian angles; `BalancedNetwork` stores the solved snapshot in MW/MVAr and degrees, with zero based links mapped to one based bus IDs | Paper Appendix A, the PyG loader, the smallest complete official fixture, and size independent FullTop and N-1 property tests | `opfdata-json` |
| UCTE-DEF units and signs | ohm, microsiemens, kV, MW, MVAr, and ampere on the node voltage level; generation and its limits are negative for an injection and the reader negates them; a current limit becomes `rate_a` as \\(\sqrt{3}\, U I / 1000\\) MVA; no system base, so the balanced view uses 100 MVA at 50 Hz | PowSybl Core [`UcteImporter`](https://github.com/powsybl/powsybl-core/blob/0939bfcc2c0c094de907dc818dd688b4cbfb7281/ucte/ucte-converter/src/main/java/com/powsybl/ucte/converter/UcteImporter.java) and [`UcteNode.fix`](https://github.com/powsybl/powsybl-core/blob/0939bfcc2c0c094de907dc818dd688b4cbfb7281/ucte/ucte-network/src/main/java/com/powsybl/ucte/network/UcteNode.java#L413-L444) | `ucte` |
| IEEE CDF shunts and taps | bus `G`/`B` are per unit on the title card MVA base and `Shunt` stores MW/MVAr at \\(V = 1\\); the tap bus is the from bus and the final turns ratio is the MATPOWER `TAP`; the phase shifter angle keeps its sign | MATPOWER `cdf2mpc`, PowSybl [`IeeeCdfBusReader`](https://github.com/powsybl/powsybl-core/blob/0939bfcc2c0c094de907dc818dd688b4cbfb7281/ieee-cdf/ieee-cdf-model/src/main/java/com/powsybl/ieeecdf/model/reader/IeeeCdfBusReader.java#L26-L51) and [`IeeeCdfBranchReader`](https://github.com/powsybl/powsybl-core/blob/0939bfcc2c0c094de907dc818dd688b4cbfb7281/ieee-cdf/ieee-cdf-model/src/main/java/com/powsybl/ieeecdf/model/reader/IeeeCdfBranchReader.java#L27-L62), the vendored 14 and 30 bus cases against `case14.m` and `case30.m` | `ieee-cdf` |

egret's own MATPOWER parser uses the same reductions (bus type as
`matpower_bustype`, polynomial coefficients reversed to a `{degree: coefficient}`
map, piecewise to `[[mw, cost], ...]`, impedances left per unit), which is why a
MATPOWER case taken through powerio to egret JSON matches egret's direct import.

PowerModels branch currents `c_rating_a`, `c_rating_b` and `c_rating_c`
and switch and storage `current_rating` use the document's unit system.
With `per_unit=false` a value of 50 denotes 50 MVA at nominal voltage.
The same current is 0.5 per unit on a 100 MVA base. Fresh PowerModels
output uses per-unit values. A zero branch current in this format
means no current limit. The neutral model's numeric `rate_a`, `rate_b`
and `rate_c` are separate MVA limits. A numeric zero binds in the model.
PowerModels validation removes zero ratings, so PowerIO reports a loss
when projecting a binding zero.

The 0.12 typed current fields keep the source numbers in Rust, C, Python
and Julia. The suffix in a field such as `current_rating_a` does not
guarantee amperes. Keep the source unit system with these values.

For a newly read PowerModels row, its `extras` carry the current base under
`org.eigenergy.powerio.powermodels.current` through IR. A writer uses
this base without changing the source numbers. A subset or normalized
network also records native ampere units when the new network loses the
source format. These markers survive IR and stay out of PowerModels
output. An older IR row can lack that information. PowerIO reports the
loss and omits a rating that cannot be converted safely. Reparse the
original PowerModels file when the older IR lacks the base.

Folding line sections through a passthrough bus keeps the current base
of the rated section. If both PowerModels sections state currents,
reduction requires a common known base before comparing their limits.

Balanced SINCAL lines carry amperes after the reader scales the kA rating
by the parallel circuit count and derating factor. As with other ampere
limits, one compact rating can be converted
when both nominal line-to-line voltages are known, positive and equal.
At voltage `V` kV, `I` A corresponds to `√3 × V × I / 1000` MVA at
nominal voltage. Unequal voltage levels need separate terminal limits.
PowerIO keeps an independent apparent-power bound if present and
diagnoses an unrepresentable current limit.

PowerIO can retain unqualified branch and storage currents in Surge
JSON. Surge 0.1.9 drops the branch fields `current_rating_a` and
`c_rating_a` and the storage field `current_rating` on native readback.
A fresh write warns about these extensions. When converting
between Surge and an ampere or PowerModels limit, PowerIO omits the
unverified current with a diagnostic and keeps the separate branch MVA
rating. Clearing a storage current also removes its retained Surge
extension from fresh output.

The MATPOWER, PyPSA, XIIDM, JIIDM and Sienna writers report omitted
storage current limits. Both Sienna JSON and PowerSystems JSON also
report omitted branch current limits. An apparent power rating only
bounds current at a specified voltage.

PowerModels uses `status` for switch availability and `state` for
contact position. PowerIO joins the buses only when both are 1. An
unavailable switch stays electrically open even if its contacts are
closed. PowerIO keeps the original pair in the switch extras for IR
and fresh PowerModels output. Setting the typed switch to closed
explicitly enables it. Writers that can keep only the electrical
position report the loss of availability.

If `status` is missing, PowerIO assumes the switch is available.
If `state` is missing, PowerIO uses `status`, or closed if both are
missing. A fresh PowerModels write supplies both fields.

The PowerIO PowerModels JSON profile accepts an optional top-level
`base_frequency` in Hz as a PowerIO metadata extension, not a standard
PowerModels field. Its value must be a positive finite JSON number; omission
defaults to 60 Hz, while `null`, strings and invalid numbers are rejected. Fresh
PowerIO output includes the field. Formats without frequency support, including
MATPOWER, still report the loss of a non-default frequency.

PowerModels JSON and egret JSON documents are open dictionaries: PowerModels.jl
and egret keep keys they do not know. PowerIO writes these extension keys
there, and reads them back, for data the standard fields cannot hold:

| Data | PowerModels JSON | egret JSON |
|---|---|---|
| area records | top-level `areas` table: `area_i`, `price_ref_bus`, and `name`, `net_interchange_mw`, `tolerance_mw`, `area_type`, `uid`; the reader also takes the `col_1`/`col_2` rows PowerModels.jl writes for `mpc.areas` | one `elements.area` entry per area number: `slack_bus`, `net_interchange_mw`, `tolerance_mw`, `name`, `area_type`, `uid`; egret's own name-keyed areas are skipped |
| case metadata from a grid exchange format | top-level `case_metadata` | `system.case_metadata` |
| system frequency | top-level `base_frequency` | `system.base_frequency` |
| a source-assigned element identity | `uid` in the element row | `uid` in the element entry |
| branch rating sets beyond the three ratings | `rating_sets` (`name`, `rate_mva`) | `rating_sets` (`name`, `rate_mva`) |
| fields no typed slot holds (`extras`) | the element row's own keys | the element entry's own keys |
| MATPOWER generator capability and ramp columns | standard PowerModels fields | the MATPOWER column names |
| a dcline cost | standard PowerModels fields | `p_cost`, as a generator states it |
| detailed connectivity (substations, voltage levels, node breaker topology) | top-level `detailed_connectivity` | `system.detailed_connectivity` |
| the coordinate reference of locations and routes | top-level `geo` | `system.geo` |
| bus location; branch name, route, and transformer `control`; switched shunt `section_count` and `control` | the element row, under the PowerIO IR name | the element entry, under the PowerIO IR name |
| generator `energy_source`, `voltage_regulation_on`, `regulating_terminal`, `regulated_bus`, `active_power_control` | the generator row | the generator entry |
| HVDC `resistance_ohm`, `nominal_voltage_kv`, `converters_mode`, `converter1`, `converter2` | the dcline row | the `dc_branch` entry |
| storage `active_power_control` | the storage row | egret states no storage |

The typed values use the PowerIO IR's field names and units, as the
[PowerIO IR reference](ir-reference.md) gives them, and leave out an absent
optional field. A standard field always wins a key collision with an extra. A
key whose value does not have the PowerIO shape is kept as an extra, so a
document another tool wrote with a key of the same name still reads.
PowerModels and egret compute with their own fields only: a transformer or
switched shunt control, a remote regulated bus, and an HVDC converter's detail
ride along for PowerIO and do not change what either tool solves.

PowerModels.jl also checks a document as `parse_file` reads it, and its
`correct_bus_types!` sets bus types from the in-service generators. A PQ bus
with one becomes PV, where MATPOWER keeps the generator as a fixed injection,
and a reference bus with none becomes PQ. The writer keeps the stated types and
reports each such bus as `EMIT.POWERMODELS.BUS_RETYPED`. A PyPSA `PQ`
generator or a pandapower static generator on a PQ bus is the common case: its
`voltage_regulation_on = false` rides along, and PowerModels still holds the
bus voltage.

### Pandapower DC line direction

PowerIO keeps the original buses, voltage setpoints and reactive limits. The
signed transfer selects the sending terminal. With a 1 MW fixed loss and a 2%
proportional loss, the powers **into** the link at the from and to buses are
100 and −97 MW for a +100 MW transfer, −97 and 100 MW for −100 MW, and
1 and 0 MW for zero. In the stored convention these powers are `pf` and `-pt`.

For a nonpositive setpoint, `pt` is the signed transfer and
`pf = (1 - rate) * pt + fixed`, with the rate expressed as a fraction.
Solving for `pt` preserves the stored affine law. A reverse rate of 100%
or higher falls back to the stated point with a diagnostic. The native
`max_p_mw` limits the selected sending end. The power flow mapping preserves
neither the native OPF equation nor two independent directional caps.

## Element maps

An emission to one of nine balanced targets returns an element map: for each
bus, branch, and generator `uid`, in module order, the row the writer wrote
for it. The writers that record one are `matpower`, `psse`, `pandapower-json`,
`pypsa-csv`, `surge-json`, `egret-json`, `powersystems-json`, `xiidm` and
`jiidm`. The `serialize` function
returns the identity map over the PowerIO IR network. Rust reads it with
`EmitResult::element_map()` (its sections through `bus()`, `branch()`, and
`generator()`), C with `pio_emit_result_element_map`, the CLI with
`convert --id-map PATH`, and Python as `EmitResult.id_map`. The JSON is the
same everywhere:

```json
{"format": "surge-json", "powerio": "0.12.5",
 "bus":    {"10": {"table": "buses", "index": 0, "key": "10"}},
 "branch": {"10-20": {"table": "branches", "index": 0, "flip": false}},
 "gen":    {"bus-10": {"table": "generators", "index": 0, "key": "gen_10_1"}}}
```

The generator section is `"gen"` in JSON and `generator()` in Rust. `index`
is the 0-based row position in `table` as written, and `key` is the target's
own name for the row where it has one; `key` is always a JSON string, even
when it spells a number. `flip`, on branches only, is true when the row's
first end is the element's `to` bus; no writer in this release flips a row,
so it is always `false`. An element the target writes no row for maps to
`null` with an `EMIT.ELEMENT_MAP.UNMAPPED` diagnostic. Rows a writer adds
with no element behind them (a pandapower `ext_grid`, a Surge generator
written for a storage unit) are absent. No two elements share a `(table, index)` or a
`(table, key)`.

| Target | Tables (bus, branch, generator) | What `index` counts | `key` |
| --- | --- | --- | --- |
| `matpower` | `bus`, `branch`, `gen` | rows of the matrix | bus: `BUS_I`; branch and generator: none |
| `psse` | `bus`, `branch` or `transformer`, `generator` | records of the section; a two winding transformer record spans four lines and counts once | bus: `I`; branch and transformer: `I,J,CKT`; generator: `I,ID` |
| `pandapower-json` | `bus`, `line` or `trafo`, `gen` | rows of the frame as written | bus: the frame's index label (the bus number less one), omitted when two buses share a label; others: none |
| `pypsa-csv` | `buses`, `lines` or `transformers`, `generators` (the CSV file stems) | data rows of the CSV | the `name` column: the bus name when it is unique, else the bus number; `line_N`, `transformer_N`, `gen_N` |
| `surge-json` | `buses`, `branches`, `generators` | entries of the `network` array | bus: its number; generator: its `id`; branch: none |
| `egret-json` | `bus`, `branch`, `generator` | position in the written key order, which sorts keys as strings (`"10"` before `"2"`) | the `elements` dictionary key: the bus number, or a 1-based ordinal for branches and generators |
| `powersystems-json` | the component's `__metadata__.type` (`ACBus`, `Line`, `TapTransformer`, `ThermalStandard`, ...) | components of that type in `data.components` | the component `name`, omitted when another component of the type has the same name |
| `xiidm` and `jiidm` | `bus`, `line` or `twoWindingsTransformer`, `generator` | elements of the same tag across all voltage levels and subnetworks in document order | the written `id`, absent on node-breaker buses |
| PowerIO IR (`serialize`) | `buses`, `branches`, `generators` | the element's own position | none |

In IIDM, a closed switch can join several configured buses into one
calculation bus. That bus maps to `null` because it has no unique row.
Each configured bus still counts toward the next index.

Look an egret or pandapower row up by its key: an egret `index` follows the
sorted key order, not the module order, and a pandapower bus row is addressed
by its index label. PSS/E keys follow the circuit id the writer allocates,
which can repeat for a reversed parallel branch or for a line and a
transformer on one bus pair; that allocation is tracked separately.

An emission that returns the retained source bytes (an unchanged module
written to its own format) runs no writer and has no map, because the source
file's row order is not known in general. Emitting to another format, or
emitting a changed module, runs a writer and returns a map. Other targets
return no map.

## Validation

The harness script `evals/validation/run_validation.sh` checks powerio against
five independent tools, and each classic text reader and writer runs under an
oracle. The conversion matrix covers MATPOWER, PSS/E, and egret sources against
all five legacy text targets, each PowerWorld output is read back and bridged
to PowerModels JSON, and the PMread leg covers the PowerModels JSON read side.
pandapower JSON and PyPSA CSV folders have dedicated import validators, because
pandapower has its own JSON schema and PyPSA is a directory format. The
general validators check the write direction. For balanced pandapower DC
lines, `validate_pandapower_dcline.py` checks both directions against native
`runpp`, including a fresh solve after IR restoration. The three-phase
pandapower reader has a separate oracle.
`validate_pandapower_3ph.py` solves each case with pandapower `runpp_3ph`. It
compares the phase voltages with OpenDSS solving PowerIO's converted deck. It
runs by hand with pandapower 3.5.6 from `requirements.txt`. DOE GO Challenge 3
has a separate pinned reference job, described below. Surge JSON and the
remaining source and target pairs (PowerModels JSON and PowerWorld sources into
the targets other than PowerModels) rest on the Rust round trip suite.

- **PowerModels.jl** (`validate_powermodels.jl`, `validate_psse.jl`,
  `core_json.jl`) reads MATPOWER, PowerModels JSON, and PSS/E. The MATPOWER to
  PowerModels JSON path is checked field by field after per unit normalization,
  and the others by element counts and demand, generation, and shunt totals.
- **egret** (`validate_egret.py`) is the oracle for egret output, which
  PowerModels cannot read. It loads powerio's egret JSON with
  `egret.data.model_data.ModelData` and compares counts, totals, and generator
  cost curves.
- **ExaPowerIO.jl** (`validate_exapowerio.jl`) reads MATPOWER through powerio's
  C ABI and compares value for value.
- **pandapower** (`validate_pandapower.py`, `validate_pandapower_converter.py`)
  cross checks the MATPOWER parse and \\(Y_{\mathrm{bus}}\\), then imports
  powerio's pandapower JSON output back into pandapower and compares counts and
  \\(Y_{\mathrm{bus}}\\). `validate_pandapower_3ph.py` checks the three-phase
  reader per phase against `runpp_3ph`.
- **PyPSA** (`validate_pypsa.py`) imports powerio's PyPSA CSV folder output and
  checks counts, totals, line r/x/b rebased from ohms on the bus0 voltage, and
  transformer r/x/tap_ratio/s_nom rebased from the transformer `s_nom` base. A
  mismatch in the line and transformer split fails the case.

### The conversion matrix

`evals/validation/validate_matrix.py` converts each source to each legacy text
target and checks the electrical core of the output (bus, branch, and generator
counts and the per unit demand, generation, and shunt totals) against the
source's own core as an independent oracle reads it. The diagonal is checked
byte exact, meaning that writing a case back to its own format reproduces the
file. Sources are the real native files where they exist (the vendored PSS/E
`.raw` and egret `.json`) and representative MATPOWER cases otherwise: basic
(`case9`), shunts and transformers (`case14`, `case30`), size (`case118`,
`case2869pegase`), HVDC with a mixed piecewise and polynomial gencost
(`t_case9_dcline`), and a piecewise cost case (`pglib_opf_case5_pjm`).

All 65 legacy text cells pass (13 source cases × 5 targets). Each writer
preserves the core regardless of fidelity tier, which is why the core is the
invariant checked across the whole matrix; cost, HVDC, and angle limits are
tier specific and are covered by the dedicated checks above and the Rust suite.
The pandapower JSON and PyPSA CSV validators run alongside this matrix and are
reported as separate legs.

### Running it

```sh
cargo build --release -p powerio-capi
python3.11 -m venv .venv
.venv/bin/python -m pip install --upgrade pip maturin -r evals/validation/requirements.txt
env VIRTUAL_ENV=$PWD/.venv .venv/bin/maturin develop --release
julia --project=evals/validation -e 'using Pkg; Pkg.instantiate()'
bash evals/validation/run_validation.sh
```

The oracle tools (PowerModels.jl, egret, ExaPowerIO.jl, pandapower, PyPSA) are
declared only in `evals/validation/Project.toml` and
`evals/validation/requirements.txt`, and no PowerIO release artifact depends on
them. `evals/validation/run_validation.sh` expects the Python oracles to import
in the selected Python 3.11+ environment, so a missing PyPSA, pandapower, or
egret import is a setup failure.

## Format notes

Each loss produces a coded diagnostic. A reader itemizes what it keeps only in
the retained source, with the table and the count of affected rows; a writer
reports what the target cannot represent, and `emit` returns those findings
with the result. A code spells out the format and the reason, as in
`READ.CGMES.RECORD_UNMAPPED`, `READ.CGMES.FIELD_UNMAPPED`,
`READ.XIIDM.FIELD_UNMAPPED`, or `EMIT.PSSE.FIELD_DROPPED` for RAW and RAWX, so
there is no generic parse warning that hides the cause.

### XIIDM and JIIDM

PowerIO reads PowSybl IIDM 1.0 through 1.17 in the XML (`xiidm`) and JSON
(`jiidm`) encodings and writes 1.17 in either; the
[IIDM versions](#iidm-versions) table lists what each version changed. One
element mapping serves both encodings, so a JIIDM document reads to the same
network as the XIIDM document of the same network, and fresh JIIDM follows
PowSybl's JSON layout: plural array fields for repeated elements, typed
scalars, and each element's attributes in the order PowSybl's sequential JSON
reader consumes them.

A PSS/E two-terminal DC record with a positive scheduled voltage can
supply two LCC stations. The writer uses `VSCHD` as the DC nominal voltage,
keeps `RDC` when the terminal powers agree with the IIDM circuit and keeps
the resistance of a disconnected line. An inverter-side schedule or a power
edit may require an equivalent resistance at the stated transfer. A diagnostic
identifies that substitution. The fixed power factors describe the AC terminal
powers, with unity for absent or zero reactive demand. The writer reports
the loss of the control model. These factors do not predict the firing
angles, commutation overlap or reactive demand at another operating point.
A missing voltage or an incompatible schedule produces a diagnostic naming
the VSC defaults used for missing stations. Explicit IIDM converter stations
take precedence over PSS/E metadata.

The mapping covers substations, voltage levels, bus breaker and node breaker
topology, busbar sections, switches, lines, tie and boundary lines, loads,
generators, batteries, shunts, static VAR compensators, two and three winding
transformers, tap changers and controls, operational limits, reactive limits,
HVDC converters, aliases, properties, and PowSybl active power control. Areas,
one level of nested XIIDM networks, nonlinear shunt section models, physical DC
equipment, and VSC/LCC converters also parse and survive fresh emission. An
unknown extension subtree stays available for byte exact same format emission
and produces a diagnostic, but it does not become an unnamed field on the
network. Fresh emission preserves detailed connectivity when the source has it
and allocates any missing local node numbers without changing stable PowerIO
identities. A three winding transformer whose `ratedU0` differs from `ratedU1`
keeps that leg impedance base for fresh emission.

XIIDM gives electrical quantities in physical units and has no system MVA base,
so the balanced calculation view uses 100 MVA as its internal normalization and
does not report a missing source value. Fresh XIIDM or JIIDM emission reports a
network base other than 100 MVA, because the target has nowhere to put that
normalization; impedance and admittance conversion still uses the network's
actual base, so the physical electrical values come out unchanged.

### CGMES

PowerIO reads CGMES 2.4.15 on CIM16 and CGMES 3.0 on CIM100. CGMES 2.4.15 uses
the namespace `http://iec.ch/TC57/2013/CIM-schema-cim16#` with the ENTSO-E
extension namespace `http://entsoe.eu/CIM/SchemaExtension/3/1#` (IEC TS
61970-600-1/-2:2017); CGMES 3.0 uses `http://iec.ch/TC57/CIM100#` and
`http://iec.ch/TC57/CIM100-European#` (IEC 61970-600-1/-2:2021). Both use the
IEC 61970-552 CIMXML instance syntax, in which `rdf:ID` defines a record,
`rdf:about` extends one, and `md:FullModel` heads each profile document. A
CIM100 document with no `md:FullModel` header and with per phase distribution
classes (`ACLineSegmentPhase`, `EnergyConsumerPhase`, …), or a header-less
document with the IEC 61968 customer classes (`ServiceLocation`,
`UsagePoint`), is distribution CIM and routes to `cim-dist` instead; see
[Distribution networks](distribution.md#distribution-cim). EQ is
required, and SSH, SV, and boundary profile data are used when present. SSH
assignments take precedence over SV observations, so an SV shunt section count
that differs from the SSH assignment is reported and not kept. A set with
TopologicalNode data reads one bus per `TopologicalNode`, and that data wins
even for node breaker equipment, so source TopologicalNode identities survive.

A set without TopologicalNode data still reads when its declared profile URIs
describe node breaker equipment, using the same test PowSybl makes in
[`CgmesModelTripleStore.computeIsNodeBreaker`](https://github.com/powsybl/powsybl-core/blob/0939bfcc2c0c094de907dc818dd688b4cbfb7281/cgmes/cgmes-model/src/main/java/com/powsybl/cgmes/model/triplestore/CgmesModelTripleStore.java#L168-L184):
each CGMES 2.4.15 document that declares EquipmentCore also declares
EquipmentOperation (and each EquipmentBoundary document declares
EquipmentBoundaryOperation), or the EQ is CGMES 3.0 CoreEquipment with
ConnectivityNode records. The buses are then the connected components of the
ConnectivityNode graph joined by switches that are closed and in service, which
is the graph PowSybl's
[`NodeMapping`](https://github.com/powsybl/powsybl-core/blob/0939bfcc2c0c094de907dc818dd688b4cbfb7281/cgmes/cgmes-conversion/src/main/java/com/powsybl/cgmes/conversion/NodeMapping.java)
and
[`SwitchConversion`](https://github.com/powsybl/powsybl-core/blob/0939bfcc2c0c094de907dc818dd688b4cbfb7281/cgmes/cgmes-conversion/src/main/java/com/powsybl/cgmes/conversion/elements/SwitchConversion.java)
hand to IIDM.

A switch is open when SSH `Switch.open` says so, otherwise when EQ
`Switch.normalOpen` says so, and otherwise closed. SV `SvStatus.inService`, or
failing that SSH `Equipment.inService`, decides service status, which CGMES
defines as availability for topology processing (PowSybl 7.3 reads only the
switch position, and since the official sets contain no closed switch out of
service, both rules agree there). A terminal is connected unless SSH
`ACDCTerminal.connected` is false; a disconnected terminal leaves its equipment
on the bus of its ConnectivityNode with the equipment out of service, which is
where PowSybl inserts a fictitious open switch. Each bus takes the nominal
voltage of its nodes' VoltageLevel (a Bay resolves to its VoltageLevel), a node
in a Line container takes the base voltage of attached conducting equipment or
transformer ends, and a node no terminal references gets no bus. A bus is named
after a BusbarSection on it, or else after its first ConnectivityNode. Its mRID
is the UUIDv5, under PowerIO's CGMES namespace, of the sorted ConnectivityNode
mRIDs it joins, so the same nodes always yield the same mRID and no source
TopologicalNode mRID is invented; the `bus_breaker_buses` table stays empty and
`calculated_buses` lists the nodes of each bus.
`READ.CGMES.TOPOLOGY_CALCULATED`, a remark, gives the bus, node, and switch
counts and the identity rule; `READ.CGMES.CONNECTIVITY_INSUFFICIENT`, an error,
says which data is missing when a set has neither TopologicalNode records nor
calculable connectivity, such as a bus branch EQ without TP.

CGMES angle references belong to individual AC islands. A fresh SV file
states the buses and angle reference of each island. A closed AC tie joins
components. A DC transfer does not. When an island has several references,
the writer names the lowest bus ID and reports the others. With none, it
omits that SV island record and reports the omission. The reader keeps
stated references. On each component lacking one it considers only local
in-service equipment in priority order, then external injections, then the
largest synchronous machine. It reports the choice or the missing reference.
This does not assign balancing participation.

The calculated topology has limits. SvVoltage observations reference
TopologicalNodes, so bus voltages keep their defaults and
`READ.CGMES.RECORD_UNMAPPED` counts the observations. No TopologicalIsland
supplies an angle reference, so the reference bus comes from
`referencePriority`, an external injection, or the largest machine. A closed
switch between two voltage levels joins its nodes into one bus placed in the
first node's level, as PowSybl merges those levels. A 2.4.15 junction terminal
in EQ_BD has no ConnectivityNode and is read as disconnected when there is no
TP_BD. Finally, PowSybl's bus view omits a component with no busbar section and
fewer than two feeders while PowerIO keeps each component as a bus, so bus
counts differ by those components. Each document's `Model.modelingAuthoritySet`
is read for the boundary and state variable authority checks, reported, and not
kept; fresh output writes PowerIO's own modeling authority.

A source can be an XML profile directory, a directory of profile ZIP files, or
one ZIP containing the profiles. The mapping covers hierarchy, AC and DC
equipment, detailed connectivity, current, active power, and apparent power
operating limits, tap changers and controls, reactive limits, and the operating
and solution values in SSH and SV. Diagram, geography, dynamics, and
unrecognized CIM classes are counted in diagnostics. A field on a recognized
class that the mapping does not consume gets a grouped
`READ.CGMES.FIELD_UNMAPPED` diagnostic with the class, field, count, and sample
identities.

Fresh output is a deterministic CGMES 3.0 EQ, TP, SSH, and SV profile set.
Imported UUID mRIDs survive for mapped equipment, terminals, tap changers,
operational limit sets, hierarchy, and topology records, and a missing mRID
becomes a UUIDv5 derived from the component type and stable identity. Tap
changer tables, tap controls and table points, reactive curve points, and
individual limit values keep their electrical values and relationships but get
deterministic subordinate mRIDs on fresh emission. Operational limit helper
objects that PowerIO generates do not become source metadata on readback. Limit
type objects keep the PATL or TATL name common CGMES importers require, while
generated limit set objects omit an unrepresented display name. A third party
subordinate identity or field without a typed record still gets a diagnostic.
The source neutral limit model keeps permanent and temporary limits, so fresh
output uses PATL and TATL; parsing reports a PATLT or TCT substitution and any
fractional duration rounded to whole seconds.

CGMES input keeps each source `Substation`, including distinct substations
joined by a transformer. XIIDM and JIIDM emission joins output container groups
only when the IIDM rule that a transformer belongs to one substation requires
it, and it reports that hierarchy change; the transformer stays a transformer
with the same electrical data. Distinct `BaseVoltage` identities at the same kV
also get a precise collapse diagnostic before fresh output uses one record
keyed by voltage. Busbar `VoltageLimit` records are combined with the enclosing
voltage level into the most restrictive valid low and high voltage range; an
inconsistent pair is diagnosed and ignored, and fresh emission writes the
resulting `VoltageLevel` fields instead of recreating the individual
`VoltageLimit` records. CGMES uses physical units and has no system MVA base,
so the balanced calculation view uses 100 MVA as its internal normalization and
does not report a missing source value.

#### Querying source profiles

Use `powerio.CimProfiles` in Python or `powerio_tx::format::CimProfiles`
in Rust when you need the individual CIM statements. For example, the number
of consumers reporting active power in SSH can differ from the number of
loads in the converted electrical network.

```python
import powerio

profiles = powerio.CimProfiles.read("input-profiles")
print(profiles.count_property("EnergyConsumer.p"))
for machine in profiles.ids("SynchronousMachine"):
    print(machine, profiles.values(machine, "IdentifiedObject.name"))
profiles.write("new-directory")
```

This read-only view joins descriptions by identifier across all XML files
and includes model headers. `ids` gives normalized identifiers in first
appearance order. Pass those identifiers to `values` to retrieve decoded
literals and original resource strings in file and document order.
`count_type` counts distinct subjects explicitly described with that class.
`count_property` counts distinct subjects with the named property across
classes. Use unprefixed names for CIM and retain `md:`, `eu:` and `entsoe:`
for other namespaces.

Supply a directory of unpacked, flat UTF-8 XML 1.0 files with the standard
namespace prefixes and a single CIM version. Objects have one double-quoted
`rdf:ID` or `rdf:about` attribute. Properties contain text or a self-closing
`rdf:resource` reference. The reader decodes XML references before joining
identifiers. It rejects a model header and an object that would share the
same normalized query key. Unsupported forms such as nested elements, CDATA,
comments and local namespace changes raise an error. The view does no schema
validation or electrical conversion. Use `powerio.parse` with `format="cgmes"`
for the electrical model, ZIP inputs and broader XML syntax.

Writing requires a new directory. The writer regenerates XML from the
statements, keeping the profile files, identifiers and CIM version. Whitespace,
namespace declarations and escaping can change.

### PSS/E

PowerIO reads RAW revisions 32 through 35 and RAWX revision 35, and RAW and
RAWX share one electrical mapping. RAW 32 records end before the bus voltage
limits (`NVHI`, `NVLO`, `EVHI`, `EVLO`), the load `INTRPT` field, the
transformer `VECGRP` field, and the winding `CNXA` field that revision 33
added, so the reader lays each record out by the header revision, defaults
those fields, and reports a revision 32 record that ends before its last typed
field as `READ.PSSE.VALUE_DEFAULTED` with the record's byte range. RAW 34 maps
its substation section, and RAW 34 and 35 both carry a system switching device
section between branch and transformer data, which fresh output writes at
either revision. The two revisions place their node columns differently: PSS/E
34 appends the transformer winding `NOD` after `CNXA`, the generator `NREG`
after `WPF`, the switched shunt `NREG` after the eighth step pair, and the
two-terminal DC converter `NDR`/`NDI` after `XCAPR`, and revision 35 moves
each next to the bus it qualifies. The reader and fresh output follow each
revision's layout, and fresh revision 34 output keeps a switched shunt to the
eight step pairs before `NREG` and reports the rest. RAW 35 and RAWX 35 map and freshly emit
substations, nodes, switches, busbar sections, and equipment terminal
references. Fresh RAW 34/35 and RAWX output preserves AC line and transformer
names, and RAWX terminal rows use the exact type, buses, and local identifier
chosen for their electrical equipment row. When a source neutral connectivity
node has no PSS/E number, fresh RAWX allocates a positive number within its
substation before resolving exact regulation targets, and reports the default.

An explicit RAW revision outside 32 through 35, an invalid system base or
frequency, or a nonfinite record value is rejected. Fresh output accepts only
revisions 33 through 35 and returns an error when detailed connectivity cannot
form valid RAWX tables. A RAW 32 module keeps its source text like any other
revision, but no emission target names revision 32, so writing it back as PSS/E
produces fresh revision 33 text and its unmodeled sections survive only in the
retained source.

The three text files a PSS/E contingency analysis reads beside the case are
values of their own: a `.con` parses to a `ContingencySet`, a `.sub` to a
`SubsystemSet`, and a `.mon` to a `MonitoredSet`. Each reader keeps a statement
outside its grammar as the trimmed line and reports it, so a file written for
another solver reads completely, and each writes back with `to_con`, `to_sub`,
or `to_mon`. A kept statement is written where it was read: inside the case,
the selector group, or the monitored block it was stated in, and a statement
read after the file `END` is written after the `END` the writer states, in all
three files. Binding a set to a network is the separate step that reports, per
case, which elements each statement named and which named nothing. [PSS/E contingency analysis files](contingency-files.md) has
the readers, the binding, the tokens, and the command line.

Generator `IREG`/`NREG`, switched shunt `SWREG`/`NREG`, and transformer
`CONT`/`NODE` resolve to exact terminal references, including an explicit
target on the same bus. Each winding of a three winding transformer keeps its
control mode, regulated terminal, limits, tap position and range, and number of
tap positions. A positive `COD` enables automatic adjustment, a negative `COD`
keeps the same mode with automatic adjustment disabled, and zero is fixed;
`|COD| = 4` controls a DC line quantity on a two winding transformer, and
`|COD| = 5` controls asymmetric active power flow. A shunt FACTS device
(`J = 0`) reads as a static var compensator: `SHMX` bounds its susceptance at
the device bus base kV. `VSET` uses the regulated bus base kV (the device bus
when `FCREG`/`REMOT` is zero), including remote terminals on another voltage
level. `MODE 0` takes it out of service, and PSS/E output writes each static
var compensator back as one. RAW/RAWX detailed FACTS terminals and `NREG` map
to typed equipment and regulation references. Revision 34 puts `NREG` after
`MNAME`; revision 35 puts it before. Revision 33 drops the node with a
diagnostic. Retained names are reserved before generated names; sanitation
collisions receive unique names and a diagnostic, and detailed terminals use
those same allocated names.
`SHMX` is a current limit, MVA at unity voltage, so the susceptance bound
matches the PSS/E reactive limit at 1 p.u. and is slightly tighter below it
and looser above it. Both reading into the fixed susceptance model and fresh
PSS/E/RAWX writing report this approximation; same format retained-source
emission stays byte exact. Series FACTS
devices are not modeled. Unsupported RAWX tables, including multiterminal DC,
GNE, induction machine, multisection line, zone, owner, and interarea transfer
records, and series FACTS devices, remain only in byte exact same
format emission and produce counted diagnostics. Unknown RAWX tables and
`caseid` fields get the same retained source diagnostic, and fresh output
diagnoses detailed records and fields that RAWX cannot carry. Three winding
transformers with declared endpoints stay typed. The indexed view lowers
each one to a star for admittance and connectivity calculations.

When `STAT` opens a single winding (2 opens J, 3 opens K, 4 opens I) and
that bus is undeclared, PowerIO can read the two live windings as one
transformer branch. It uses their pair impedance referred through the
second live tap, the tap ratio, the phase difference and the lower rating
for each limit. Magnetizing admittance stays at I when I is live.
`READ.PSSE.VALUE_SUBSTITUTED` reports the projection. The branch retains
the original bus number, winding number and status in
`extras["psse_open_terminal"]`. PowerIO IR stores that branch. Fresh RAW
and RAWX writes emit a two-winding transformer. Use unchanged source replay
to recover the original record.

This projection requires `CW=1`, `CM=1`, supported impedance data, two
distinct live buses and usable taps. PowerIO refuses missing live buses,
missing buses on fully disabled transformers, winding controls, correction
tables and detailed terminal links on an unresolved transformer. It never
guesses a missing bus voltage base.

Two-terminal DC lines map to the neutral HVDC model. VSC DC lines (RAW section and RAWX `vscdc` table) map
to it too: the MW-controlling converter (`TYPE 2`) states the schedule, the DC
voltage-controlling converter (`TYPE 1`) takes the remainder after both
converters' `ALOSS`/`BLOSS`/`MINLOSS` losses and the `RDC` drop, a fixed power
factor converter (`MODE 2`) injects the reactive power its factor implies
(a positive factor injects and a negative one absorbs, at a rectifier as at an
inverter, as PowSybl's PSS/E importer reads it), and an AC voltage-controlling
one (`MODE 1`) records its regulation and states no
reactive power. An `RMPCT` outside \\((0, 100]\\) reads as 100 with a
diagnostic. The converter control fields ride in extras, and PSS/E and RAWX
output restate the record in its own section. A switched shunt keeps its steady state susceptance
`BINIT` as the shunt `b` along with its mode, voltage band, regulated bus, and
step blocks. `MODSW` 0 reads as locked, 1 as discrete, and 2 as continuous
voltage control; 3 to 6 adjust in discrete steps to control another quantity,
read as discrete, and keep their code for PSS/E output. PSS/E connects a two
winding transformer's magnetizing admittance `MAG1 + jMAG2` from bus I to
ground, outside winding 1's ratio, while the neutral branch charging sits
inside the tap. The reader therefore stores the admittance times the square of
the tap, so bus I sees exactly the stated admittance, and the writer divides
the square of the tap back out as the shortest decimal that reads back to
the same charging, so the admittance survives a round trip through
`MAG1`/`MAG2`. A transformer with a nonzero admittance records that factor
as `psse_magnetizing_referral` in its extras. The writer divides by the
recorded factor, so a tap moved after reading leaves `MAG1`/`MAG2` as the
source stated them, and a consumer that moves the tap keeps bus I's
admittance at the charging divided by this factor. The indexed view still places a three winding transformer's
magnetizing admittance at its star bus. The reader converts `CW` 1/2/3, `CZ`
1/2/3, and `CM` 1/2 into the neutral tap ratio, system base impedance, and
magnetizing admittance, and fresh output uses the electrically equivalent
canonical `CW = CZ = CM = 1` representation. A two winding transformer whose
winding 2 ratio on its bus base is not one records that ratio as
`psse_winding2_ratio`: the branch `tap` is winding 1 divided by it and
`r + jx` already includes its squared referral, so a consumer can separate the
two again. Fresh two-winding output
usually puts winding 2 at one; if that would change a retained correction
table from ratio to angle, it writes equivalent nonunit winding ratios and
impedance instead. A two
winding transformer's branch tap is the winding 1 ratio over the winding 2
ratio \\(t_1 / t_2\\), each in per unit of its bus base voltage, and its series
impedance and tap control range are referred across \\(t_2\\): the impedance
scales by \\(t_2^2\\) and the range divides by \\(t_2\\), so the branch states
the same two port admittance as the PSS/E circuit.

Because the transformer record states its one magnetizing admittance at
winding 1's bus, fresh output writes a branch with a tap of exactly 1, no
phase shift, no tap control, no impedance correction table, and charging at
its to end (MATPOWER's `b` included) as a BRANCH record, which states the
charging at both ends, and lists those branches under
`EMIT.PSSE.ELEMENT_RELABELED`. A transformer with any other ratio or a phase
shift that states charging at its to end keeps the total at winding 1's bus,
which moves the to end's part to the from bus; `EMIT.PSSE.VALUE_COLLAPSED`
lists those transformers.

PSS/E names a non-transformer branch and a two winding transformer alike by
`(I, J, CKT)`, with the two buses in either order. Fresh output therefore
allocates circuit ids per unordered bus pair across the BRANCH and
TRANSFORMER sections. Every retained id is reserved on its pair first, so a
branch without one never takes it; when two records retain one id, the one
written first keeps it and `EMIT.PSSE.VALUE_SUBSTITUTED` names the other,
its retained id, and the id it was written with. Every other branch then takes the lowest free number
in the order the records are written, and RAWX states a detailed source id
only where the record kept it. Two MATPOWER branches listed in opposite directions, or
a line beside a transformer, become circuits `1` and `2`. The contingency and
monitored element binding reads the same ids.

### PSS/E DYR dynamics

PSS/E `.dyr` is parsed separately from `.raw`/RAWX because it describes
transient-stability models, not the steady-state electrical network. Use
`parse_dyr` (or `parse_dyr_bytes`) to obtain a `DynamicCase`; the parser
keeps original source text for exact write-back and retains unknown/custom
model names and ordered parameter tokens. `DynamicStudy::new(network,
dynamics)` explicitly pairs that data with a parsed `BalancedNetwork`.

The generic study link check only reports DYR bus IDs absent from the static
case. It does not infer that a record's second key is a generator ID.
`typed_model` reads the machine, exciter, governor and stabilizer models in
`SUPPORTED_MODELS` through their PSS/E parameter schemas, and
`DynamicStudy::machines()` attaches those records to generators by
`(bus, machine id)`; other records stay raw and are reported, not dropped.
Typed views for further models, load and dc-line model linking,
DYR-to-AUX/DYD/SWI conversion, and transient simulation are not provided yet.
See [Dynamics and DYR](dynamics.md) for the API definition.

### UCTE-DEF

PowerIO reads UCTE-DEF revisions 2003.09.01 and 2007.05.01 and writes
2007.05.01 under the token `ucte` (alias `uct`, extension `.uct`). The column
layout is the one PowSybl Core's
[`UcteRecordParser`](https://github.com/powsybl/powsybl-core/blob/0939bfcc2c0c094de907dc818dd688b4cbfb7281/ucte/ucte-network/src/main/java/com/powsybl/ucte/network/io/UcteRecordParser.java)
reads for both revisions; a 2003 file leaves the element name columns blank.
The reader maps the `##N` nodes to buses named by their 8 character node code,
with a bus id equal to the node's position in the block and the base kV taken
from the voltage level digit (750, 380, 220, 150, 120, 110, 70, 27, 330, or 500
kV). Each `##Z` country is a `ControlArea` area named by its ISO code, and the
cross border nodes (country letter `X`) form one `CrossBorder` area named `XX`,
so a tie line keeps both ends and the cross border node's own load and
generation. Node types PQ, PU, and UT map to PQ, PV, and reference; type QT (Q
and angle constant) reads as PQ with a warning. A node's load and generation
become one load and one generator, with the PowSybl consistency rules applied
and reported: a missing set point reads as zero, a missing limit as 9999,
inverted limits are swapped, a set point outside its limits moves the limit,
and a voltage regulating node with no voltage reference reads as PQ.

`##L` lines are branches on the voltage level base with the total susceptance
split evenly. Busbar couplers (status 2 and 7) are switches, an equivalent
element (status 1 and 9) keeps that mark in its extras, and a reactance under
0.05 ohm reads as 0.05 ohm, as PowSybl reads it. A coupler whose two node codes
are equal is ignored with a diagnostic, following PowSybl Core's
[`UcteImporter`](https://github.com/powsybl/powsybl-core/blob/0939bfcc2c0c094de907dc818dd688b4cbfb7281/ucte/ucte-converter/src/main/java/com/powsybl/ucte/converter/UcteImporter.java#L350-L363),
and a line joining two voltage levels is refused, as PowSybl refuses it. `##T`
transformers are branches from the regulated winding (node 2) to the non
regulated winding (node 1), whose voltage level carries the impedance; the
rated voltages set the tap, and the magnetizing admittance sits on the
regulated side. `##R` phase regulation multiplies the tap by
\\(1 + n' \delta u / 100\\) and becomes a voltage control when it has a target,
while angle regulation applies the PowSybl asymmetrical or symmetrical formulas
to the tap and the phase shift and becomes a disabled active flow control. A
record with both folds the phase regulation's ratio into the angle formula, as
PowSybl does, instead of multiplying the two results. Both regulations stay in
the branch extras so that fresh UCTE output can write them back as they were
read. `##TT` special descriptions stay in the transformer extras and `##E`
exchange schedules stay in the retained source only; both are reported with
`READ.UCTE.RETAINED_SOURCE_ONLY`. UCTE uses physical quantities and has no
system MVA base, so the balanced calculation view uses 100 MVA as its internal
normalization and does not report a missing source value. Each finding points
at its record through a source span.

Fresh output groups nodes by country in bus order. A bus keeps a valid UCTE
node code. Otherwise PowerIO uses the country letter of the area's ISO name,
the bus ID in base 36 as a five character spot, the nearest voltage level digit
(380 kV when the bus has none) and busbar `1`, bumped on collision. Each
derived code is reported with `EMIT.UCTE.VALUE_SUBSTITUTED`.

Without an ISO name, the area number selects a country in ISO order.
PyPowSyBl 1.16.1 accepts prefix `4` as RU. Version 1.17.0 reads it as IE
and rejects the file. If the numeric fallback would select `4`, PowerIO
uses the first unused country in ISO order when available. It preserves
explicit node codes and ISO names, including RU. If all other prefixes
are in use, PowerIO retains the numeric choice to keep areas distinct.

PowerIO rounds an unsupported base kV to the nearest level with a warning.
Ohm, kV, MW and ampere values stay physical, so reading the file back expresses them
per unit on that level. A phase shift becomes a one step symmetrical angle
regulation, its step solved against the phase regulation written beside it, and
a voltage control with a tap range becomes a phase regulation; a line joining
two voltage levels is written as a transformer. UCTE requires a node's
generation bounds to contain its dispatch, so the writer widens an inconsistent
interval and reports the substituted bounds. An out of service generator
contributes no dispatch but still supplies the node's plant type letter, which
keeps that source classification stable on readback. Shunts, HVDC, storage,
static VAR compensators, three winding transformers, costs, capability columns,
angle limits, voltage bands and angles, rate B and C, remote regulation, and a
frequency other than 50 Hz are reported as dropped.

### PowerWorld

`.aux` is read and written, `.pwb` binary cases are read (the Python package
writes them through Simulator, see [PowerWorld binary
cases](python.md#powerworld-binary-cases)), and a `.pwd`
display file parses to a `GeoLayer`
([Geographic and display data](geo-and-display.md)). The writer states the
system base as Simulator's `SBase` solution option, which the reader reads
back; an `.aux` that states no base reads at 100 MVA. The writer uses the
field names Simulator defines and requires to create each object, so
Simulator loads every bus, load, shunt, generator, and branch it writes.
Simulator refuses a blank bus name, so an unnamed bus is written under its
number, and both PowerWorld readers read a name equal to the bus number as no
name. Simulator's device IDs are two characters, so loads, shunts, and
generators are numbered per bus. A case with a near zero impedance branch
states Simulator's lowest zero impedance threshold, so Simulator does not
merge the voltage control of the buses it joins. Simulator substitutes 138 kV
for a nominal voltage that is not positive and area or zone 1 for 0, and the
writer reports both. Simulator is the writer's oracle:
`evals/validation/validate_powerworld_simauto.py` loads each written case
through SimAuto and checks Simulator's load log, the object counts, every
written field, and a power flow against PowerIO's own network.
The `.pwb` layouts are reverse engineered; the decode evidence and coverage
matrix are maintainer notes at
[`powerio-tx/src/format/powerworld/FORMAT.md`](https://github.com/eigenergy/powerio/blob/main/powerio-tx/src/format/powerworld/FORMAT.md).

### PSLF

`.epc` is read and written. The reader maps the static power flow core: buses,
lines, two and three winding transformers, generators, loads, fixed shunts,
controlled shunts at their initial `g/b`, and limited two terminal DC records.
Three winding transformers are kept as typed records, and the indexed view
lowers each one as a star into \\(Y_{\mathrm{bus}}\\)/connectivity. Unsupported
sections stay in the retained source text and produce diagnostics.

### MATPOWER

A solved case's branch matrix states the flows `PF`, `QF`, `PT`, and `QT`
(MW and MVAr, columns 14 to 17 of `idx_brch`) after `ANGMAX`. The reader reads
them as the branch solution, and the writer states them when every branch
has one; a matrix states the columns for every row or none, so a partial set
is dropped and reported.

The reader applies a bounded, straight-line unit-conversion profile after the
numeric literals. This covers MATPOWER's `case33bw.m`: demand columns `PD`/`QD`
are divided by 1000, and branch `BR_R`/`BR_X` by `Vbase^2 / Sbase`. Its interpreted
network contains 3.715 MW / 2.300 MVAr of demand and first-branch impedance
0.005752591161723931 + j0.002932448856844086 per unit, rather than the raw
kW/kVAr and ohm values.

Supported statements are all-row, same-selection self-scaling of bus columns
3/4 or branch columns 3/4 by a finite, positive scalar. Columns may be stated
numerically or through earlier scalar definitions or positional output bindings
from `idx_bus` / `idx_brch`. Scalar expressions may use finite numeric literals,
earlier scalar locals, `mpc.baseMVA`, `mpc.bus(1, BASE_KV)` (or column 10),
parentheses, multiplication/division, and squaring. `.*`, `./`, and `.^2` are
accepted for scalar arithmetic; the scale operand itself must be one atom or a
parenthesized expression. Scalars and repeated conversions follow source order.
The voltage lookup is the first matrix row, not the bus whose ID equals one.
Only constant scalar definitions and these two known index functions are
interpreted; no MATLAB code or arbitrary function is executed.

This is not general MATLAB support. Control flow, arbitrary calls, partial-row
indexing, mismatched or duplicate selected columns, other mutations, nonliteral
matrix expressions, unresolved symbols, nonpositive scales, and nonfinite
results are unsupported. The entire conversion plan is discarded if any
executable statement is outside the profile, even if earlier conversions were
recognized. Original literal values remain available with span-bearing
`READ.MATPOWER.INDEXED_ASSIGNMENT` warnings; these cases must not be treated as
fully interpreted networks. The profile is bounded to 128 tokens per executable
statement, 128 scalar bindings, 128 scaling statements, and 16 nested scalar
parentheses.

Unchanged same-format emission still returns the exact source bytes, including
the original literals and conversion statements. Edited/canonical MATPOWER
output and cross-format writers use the interpreted network values and do not
append the original conversions, so the conversions are not applied twice.

Canonical MATPOWER output writes aggregate HVDC terminal data as
`mpc.dcline`, including powers, voltage setpoints, limits, and affine loss
coefficients. When any line carries a cost, `mpc.dclinecost` covers every
line, with zero-cost rows for lines without a stated cost. Storage is written
as an `mpc.storage` block. These aggregate terminal records do not represent
a physical DC network or the PowerModelsACDC extension's converter model.

### egret

egret output writes HVDC as `dc_branch`, the element its reader already reads,
so the power, voltage, and loss fields survive a round trip, and a dcline cost
travels as the `p_cost` extension above; storage is dropped. The reader takes the power flow
ModelData subset (numeric bus ids, scalar values). A document whose
`system.time_keys` vary the scalar profile parses to
`TimeSeries<BalancedNetwork>` through `powerio::parse`, whereas the component
crate's `powerio_tx::parse` reads only the static profile and refuses it.

### pandapower JSON

The pandapower JSON writer lays the power flow core out as split oriented
`pandapowerNet` tables. Line ohms are referred to the from bus voltage, as
pandapower's `build_branch` reads them, and a bus with baseKV 0 writes `vn_kv`
set to \\(1\\) (warned) so the per unit impedances survive. A branch with a
tap, a shift, or terminals on two voltage levels becomes a `trafo` row with
`tap_changer_type = "Ratio"`; because pandapower's magnetizing model is
inductive only, its MATPOWER charging b goes out as one bus shunt per terminal
(warned, \\(Y_{\mathrm{bus}}\\) exact). The file states the network's
`base_frequency` as `f_hz`, and computes `c_nf_per_km` at that frequency.
A reference bus without a generator gets an `ext_grid`
row, which reads back as a Ref generator. The writer also warns on dropped
storage, capability columns, angle limits, rate B/C, nonfinite values
(written as JSON null), and costs outside the supported polynomial and
piecewise-linear mappings. The reader maps ZIP load composition, line shunt
conductance, transformer magnetizing parameters, ratio/ideal and pandapower
2.x tap changers, off-nominal `vn_hv_kv`/`vn_lv_kv`, lv-side taps, and shunt
`vn_kv` scaling. Tabular or unrecognized tap changers, reactive cost
coefficients, and unsupported nonempty tables are diagnosed with row counts.
The three-phase profile is described in
[Distribution networks](distribution.md#pandapower-three-phase-json). When the
balanced reader reads a three-phase document, it warns that it drops the
per-phase detail.

The writer emits aggregate HVDC links in a `dcline` table. It reports
unmapped sending-power floors, reactive flows, received powers that disagree
with the affine loss model, and DC-line costs; conflicting terminal voltage
targets are aligned with the bus controller and diagnosed. This is not full
AC/DC support: native DC buses, lines, and converter-station tables are not
mapped. Reverse and zero-transfer terminal errors, and the difference between
native pandapower PF and OPF loss equations, remain tracked in
[#843](https://github.com/eigenergy/powerio/issues/843); successful self-round
trips do not establish native equivalence for those cases.

### PyPSA CSV folders

PyPSA CSV folders are canonicalized directory outputs rather than byte exact
text conversions. The mapping covers static buses, generators, loads, lines
(ohms on the bus0 voltage, as PyPSA computes them), transformers (rebased
between the system base and the transformer `s_nom`), shunts, storage units,
and base MVA. A line with a `type` takes r, x and b from that type, its
`length` and `num_parallel`, as PyPSA's `apply_line_types` does. The types are
PyPSA 1.2.4's standard ones and those of `line_types.csv`, which wins where
both state a name. A transformer with a `type` takes its impedance, shunt,
`s_nom`, tap ratio, tap side and phase shift from that type and its
`tap_position`, as `apply_transformer_types` does. An unknown type is reported
as `READ.PYPSA.TYPE_UNRESOLVED` and the row keeps its values, and a stated
value that the type replaces is reported as
`READ.PYPSA.TYPE_OVERRIDES_VALUE`. A typed row with `num_parallel = 0` is read
as out of service.
A transformer is read as the pi model that PyPSA's `calculate_Y` builds: half
of `b` and `g` at each end, the T model (`model = t`, PyPSA's default)
converted, and a tap at bus1 (`tap_side = 1`) moved to bus0. The writer states
the sum of both ends, and reports a shunt that is not symmetric.
The reader maps links to HVDC with a warning, requires `v_nom`
and balanced CSV quoting, and warns on stores, nonzero `g`, and each CSV it
does not read (time series, carriers). The writer keys tables by bus name,
falling back to the numeric id when names collide (warned), and warns on
dropped HVDC, q limits, mbase, transformer angle limits, rate B/C, isolated
buses, nonfinite p limits, and slackless or normalized networks. Nonnumeric bus
names read back as dense synthetic ids with the originals on `Bus.name`.
A PV or slack bus's `v_mag_pu_set` is its first in service generator's Vg,
because PyPSA holds those buses at the bus setpoint; a bus with a zero base
voltage is written at `v_nom = 1` kV with its lines and shunts rebased on it
(`EMIT.PYPSA.VALUE_SUBSTITUTED`); transformers state `model = pi`. The bus
voltage state of the one snapshot goes to `buses-v_mag_pu.csv` and
`buses-v_ang.csv` (radians), and the reader takes bus voltages and angles from
them. A folder with one snapshot whose only series files are those two reads as
one network rather than a sequence.

### DOE GO Challenge 3 JSON

DOE GO Challenge 3 JSON is a grid exchange format “for Challenge 3 and beyond,”
so the format name is broader than any one calculation type. PowerIO recognizes
its Challenge 3 input/problem data file and returns `AcScucInstance`. The
instance has the declared time points and durations, initial commitment and
dispatch, time varying bounds, costs and reserves, energy windows,
contingencies, and one shared `BalancedNetwork`, which `instance.network()`
returns. One directory or memory `Source` containing both the input/problem
data file and its matching output/solution data file returns `AcScucSolution`;
an output/solution data file on its own is rejected, because it has neither the
component definitions nor the time axis. Problem data is parse only. A complete
`AcScucSolution` emits the official output/solution data file, including bus
voltage, shunt step, device commitment, dispatch and reserves, AC line status,
transformer tap, phase shift and status, and DC line terminal power fields. The
pinned GO-3 model validates PowerIO's small problem and output documents and
all of the D1/D2/D3 input/problem data files, and C3DataUtilities reports no
data, ignored, or solution errors for those documents. The older pinned GO-3
model and D1/D2/D3 files still have `network.bus.con_loss_factor`, a field that
version 1.1.1 of the data format removed; PowerIO keeps the original source and
reports one bounded diagnostic instead of treating it as an electrical network
or AC SCUC field. Optional bus location labels and incomplete coordinate pairs
stay in `Bus.extras`, and optional consumer descriptions, voltage setpoints,
and nameplate capacities stay in `Load.extras`; each reports
`READ.GOC3.OPTIONAL_FIELD_UNTYPED`. A producer description has no generator
metadata field to go to and reports `READ.GOC3.RETAINED_SOURCE_ONLY`.

### Surge JSON

PowerIO reads and writes the versioned `surge-json` network document. The
reader maps buses, loads, fixed shunts, branches, generators, storage, and HVDC
links into `BalancedNetwork`, keeps the original source for same format echo,
and warns about source sections that stay only in the retained document. The
writer emits a canonical Surge network body for the supported power flow core,
and richer MATPOWER generator capability or ramp columns and unsupported cost
shapes are reported in the emission diagnostics. An HVDC link has the terminal
voltage setpoints, the reactive limits, and the loss model on its converter
terminals; a Surge link has no terminal reactive flow, no cost curve, and no
received power (the reader derives it from the setpoint and the loss model), so
those are warned. A link with converter or control detail beyond the neutral
converter this writer emits (firing angles, converter transformer taps,
commutation impedance, a DC voltage schedule) is warned on the way in.

Shunts and branch charging follow Surge's own model. A bus record states the
bus's whole in service shunt admittance; a `fixed_shunts` record names
equipment whose admittance is already in that total (a shunt with its own id,
switching control, or out of service status, a second shunt on one bus, or
any shunt on a bus whose shunts cancel to zero), and the reader keeps it as its
own shunt with the bus holding the rest. A
branch states its total charging as `b` and `g_pi`, half at each end, and
`b_shunt_*` / `g_shunt_*` add any asymmetry on top, so a plain pi branch writes
zero end shunts. Every branch has a circuit; parallel branches get distinct
ones. PowerIO 0.12.4 and earlier wrote every bus shunt only as a
`fixed_shunts` record and each end's whole charging in `b_shunt_*`. A document
in that layout (all bus shunts zero with in service `fixed_shunts`, or every
charged branch with `b_shunt_from + b_shunt_to == b`) reads with its old
meaning and `READ.SURGE.LEGACY_LAYOUT`. A Surge document whose end shunt
additions happen to sum to `b` on every charged branch reads the same way. A
fresh file whose only shunts cancel on their buses also states every bus at
zero and reports the warning, but each such shunt has its own record, so both
readings give the same shunts.

### DeepMind OPFData JSON

The DeepMind OPFData reader takes one raw JSON document from a FullTop or N-1
release into the balanced transmission model. Topology, limits, loads, shunts,
and quadratic costs come from `grid`; solved bus voltages, generator dispatch,
and branch flows come from `solution`. Powers and ratings are converted from
per unit, angles from radians, link indices from zero based to one based, and
flow columns from `[pt, qt, pf, qf]` into the canonical terminal order.
Original bus IDs and names, areas and zones, and frequency are absent, and the
solver's initial generator values differ from the solved snapshot, so a
conversion to another format reports those facts. The adapter works from the
feature widths and the row and link counts in each file rather than from a case
name registry or expected element counts, so the same path covers all published
grid families (14 through 13,659 buses) and both FullTop and N-1 examples;
generator and branch outages appear as absent rows and links and are validated
against that example's solution topology. The published releases are derived
from PGLib-OPF cases, but the reader does not use PGLib case names or a case
registry, so a document from another source is accepted when it follows the
same object layout, feature column order, units, and link rules. The paper's
Appendix A is the published format definition and the PyTorch Geometric loader
is the executable reference. No separate JSON Schema or format version marker
is published, so a document that departs from that layout is rejected by the
reader's shape and topology checks. An unrecognized object field stays in the
retained source and produces a projection warning, so same format echo still
works. The raw source echoes byte exactly; there is no canonical writer, `.pt`
cache reader, archive reader, downloader, or batch directory API.

### IEEE Common Data Format

IEEE Common Data Format (`ieee-cdf`, alias `cdf`) is read only. The reader
takes the title card MVA base and date; the bus records (number, name, area,
loss zone, type, solved voltage and angle, load, generation, base kV, desired
voltage, MVAr or voltage limits, shunt G and B, remote controlled bus); the
branch records (tap and Z bus, circuit, type, R, X, B, the three MVA ratings,
control bus and side, turns ratio, phase shift angle, tap limits, step size,
and the controlled quantity limits); and the interchange records (area number,
slack bus, export, tolerance, code, and name). The tap bus is the from bus and
a nonzero turns ratio marks a transformer. A blank branch type reads as a
transmission line, as the PowSybl reader reads it; a type 1 through 4 branch
without a ratio reads as unity; and types 2, 3, and 4 get a regulating
transformer control block whose `ntp` derives from the step size. A type 1 bus
reads as PQ with a fixed reactive generator and the limit columns as its
voltage band, and every type 2 or 3 bus, along with any bus with nonzero
generation, gets a generator. The format has no active power limits, no machine
base, and no voltage limits, so `pmin` 0 MW, `pmax` 9999 MW, `mbase` equal to
the system base, and `vmax`/`vmin` 1.1/0.9 p.u. are assumed and reported as
`READ.IEEE_CDF.VALUE_DEFAULTED`. Loss zone names, tie lines, the branch area
and loss zone columns, alternate swing bus names, and the title originator,
year, and season survive in the retained source only
(`READ.IEEE_CDF.RETAINED_SOURCE_ONLY`).

A record cut before a mandatory field reads that field as zero and reports
`READ.IEEE_CDF.RECORD_TRUNCATED` with the record's span. A header item count,
terminator, misplaced record, zero impedance branch, or undeclared bus
reference is `READ.IEEE_CDF.SOURCE_MALFORMED`, and a type or side code outside
the documented set is `READ.IEEE_CDF.VALUE_SUBSTITUTED`. A title card without a
positive MVA base, or a record whose bus numbers or numeric fields cannot be
decoded, ends the read with a spanned `PARSE.IEEE_CDF.MALFORMED`. The column
ranges follow PowSybl Core's
[`IeeeCdfBusReader`](https://github.com/powsybl/powsybl-core/blob/0939bfcc2c0c094de907dc818dd688b4cbfb7281/ieee-cdf/ieee-cdf-model/src/main/java/com/powsybl/ieeecdf/model/reader/IeeeCdfBusReader.java#L26-L51)
and
[`IeeeCdfBranchReader`](https://github.com/powsybl/powsybl-core/blob/0939bfcc2c0c094de907dc818dd688b4cbfb7281/ieee-cdf/ieee-cdf-model/src/main/java/com/powsybl/ieeecdf/model/reader/IeeeCdfBranchReader.java#L27-L62),
which read the public archive files; those files place the last two branch
limits one column to the left of the 1973 table, and the reader accepts both
layouts. A `.txt` or `.cdf` file whose first card is a CDF title card is
detected without a declared format. Fresh output of this format is not
required, so there is no writer; `emit` to `ieee-cdf` is refused as read only,
and a case converts to any writable format instead. The PowSybl gate reads
every public IEEE case with PyPowSybl's own CDF importer, compares its bus,
branch, generator, load, and shunt counts and its load and generation totals
with the PowerIO parse, then reloads fresh MATPOWER written from each case.

### GridFM Parquet datasets

GridFM Parquet datasets (behind the `gridfm` feature, following the
[GridFM data kit output schema](https://gridfm.github.io/gridfm-datakit/manual/outputs/))
parse to a scenario set of balanced networks over one shared element identity
map. Each scenario recovers the complete native balanced table data: bus types,
voltages, and limits; nodal load and shunt totals; generator dispatch, bounds,
and the `cp0`/`cp1`/`cp2` polynomial as given; branch
`r/x/b/tap/shift/rate_a`/angle limits and `pf/qf/pt/qt` terminal flows; and
`baseMVA`. Dense bus indices, nodal demand records, and line classification for
a unit tap with zero shift are GridFM source facts and do not produce reader
diagnostics.

Writing a richer network reports the projections into GridFM's fixed tables:
source bus renumbering, several loads or shunts combined at one bus, metadata
and equipment with no column, and costs outside the fixed quadratic
representation. If a branch has no solution in the source, the writer evaluates
`pf/qf/pt/qt` from the stored bus voltages and reports that derived value.
Generated component identities give PowerIO stable references and are not
treated as source metadata. A native GridFM network writes without findings.
[Matrices and graphs](matrices.md) describes the dataset the writer produces.
Both directions need the `gridfm` cargo feature, which the CLI and the Python
wheel include.

### MG-RAVENS JSON

One token, two profiles, picked from the document's classes (see
[Distribution networks](distribution.md#mg-ravens-json)). The balanced
profile follows the upstream MATPOWER converter's conventions, and a bus
with `base_kv` 0 is reported: the SI conversions use 1 kV for it, so the
per unit values round trip and the volt and ohm magnitudes are not
physical. The multiconductor profile follows `opendss2xml`. Identifiers are
deterministic mRIDs, so a canonical write is byte stable. What the schema
has no supported slot for is reported and dropped: passthrough extras,
generation costs in the multiconductor profile, a
segment with a conductor outside the CIM phase identities, and a bus whose
grounded terminals have no phase letter. An unbalanced source becomes one
single phase `EnergySource` per conductor, reported as `SOURCE_SPLIT`; one
shared explicit branch preserves its coupled Thevenin impedance. A split
source whose matrix is malformed or asymmetric is refused. Voltage limits
are converted between the upstream line-to-line convention and the typed
phase-to-ground bounds. Wire/cable asset impedance import remains unsupported
and diagnosed; linecode-based segments have a typed projection.

The external schema gate uses the pinned upstream schema unchanged for the
distribution profile. The balanced converter profile adds strict definitions
for `ConnectivityNode.SvVoltage` and `MySettings`, which the upstream MATPOWER
converter emits but its own schema omits. The supplement preserves every other
upstream constraint; it does not make otherwise unknown properties acceptable.
The report identifies this distinction and validates fresh output through IR;
it does not equate schema acceptance with electrical equivalence.

### PMD MATHEMATICAL JSON

The writer reproduces PMD's `transform_data_model` (see
[Distribution networks](distribution.md#powermodelsdistribution-mathematical-model)),
and the tests hold it to PMD v0.16 exports of PMD's own cases. PowerIO
passes each winding's `sm_nom` through the corresponding virtual transformer.
It reports a missing nameplate and the base used to recover the impedance.
Other findings cover load voltage band transitions and dropout,
regulator controls, a load without a nominal
voltage (the bus base stands in), and an island no stated base reaches.
Storage and objects no `map` entry claims are kept untyped.

### IIDM versions

PowerIO reads every IIDM serialization version PowSybl has published and writes
1.17. A document of an older version is read with that version's rules and
reported with `READ.XIIDM.VERSION_COMPATIBILITY`, and a namespace naming a
version outside this table is refused with `PARSE.XIIDM.VERSION_UNSUPPORTED`.
The table lists, per version, what the reader does differently from 1.17, and
each row is checked against the PowSybl fixture of the same network in
`tests/data/xiidm/powsybl`.

| Version | Read | What the version states differently |
| --- | --- | --- |
| 1.0 | XIIDM | iTesla namespace. Busbar sections carry the calculated bus `v` and `angle`. Three winding transformers have no `ratedU0` (leg 1 rated voltage is the impedance base), no leg 1 tap changer, and no phase tap changers. Tie lines state both half lines inline with `_1`/`_2` suffixes and `ucteXnodeCode`. Shunts state `bPerSection`, `maximumSectionCount`, and `currentSectionCount` and never regulate. Static VAR compensators spell `voltageSetPoint` and `reactivePowerSetPoint`. Batteries spell `p0` and `q0`. Ratio tap changers state `targetV`. Loading limits sit directly on the equipment as the selected `DEFAULT` group. A switch closing a bus or node onto itself is discarded, as PowSybl does. No `minimumValidationLevel`. |
| 1.1 | XIIDM | PowSybl namespace. Calculated buses under node breaker topology. Three winding transformer `ratedU0`, leg 1 tap changers, and phase tap changers. |
| 1.2 | XIIDM | `fictitious` on every identifiable, `targetDeadband` on tap changers, `ratedS`, and shunt voltage regulation. |
| 1.3 | XIIDM | Shunt linear and nonlinear models with `sectionCount`, aliases, and boundary line generation. |
| 1.4 | XIIDM | Alias types. |
| 1.5 | XIIDM | Active and apparent power limits. |
| 1.6 | XIIDM | Voltage levels outside substations and VSC regulating terminals. |
| 1.7 | XIIDM | `minimumValidationLevel` and the equipment validation namespace. |
| 1.8 | XIIDM | Batteries spell `targetP` and `targetQ`. Fictitious bus injections (reported, not retained). Self connected switches are refused. |
| 1.9 | XIIDM | Shunt `p`. |
| 1.10 | XIIDM | Tie lines reference two dangling lines. Load models. |
| 1.11 | XIIDM, JIIDM | `pairingKey` replaces `ucteXnodeCode`. Subnetworks. Voltage angle limits (reported, not retained). |
| 1.12 | XIIDM, JIIDM | Operational limits groups and ratio tap changer `regulationMode`/`regulationValue`. |
| 1.13 | XIIDM, JIIDM | Areas, `isCondenser`, and active power control 1.2. |
| 1.14 | XIIDM, JIIDM | Solved tap positions and section counts, `regulating` on static VAR compensators and phase tap changers. |
| 1.15 | XIIDM, JIIDM | DC nodes, grounds, lines, switches, and AC/DC converters. |
| 1.16 | XIIDM, JIIDM | `shuntCompensator` and `boundaryLine` element names and multiple selected limit groups. |
| 1.17 | XIIDM, JIIDM | Optional zero conductance and susceptance, `retained` and `lowTapPosition` defaults, DC switch resistance. Writers use this version. |

JIIDM has no namespace, so the document's `version` field selects the same
rules and `minimumValidationLevel` selects the validation level. PowSybl ships
JIIDM fixtures from 1.11 on; an older `version` value reads with that version's
XML rules.

## Missing generator costs

PSS/E `.raw` files have no generator cost curves. Converting a PSS/E case to
MATPOWER writes `mpc.gen` and omits `mpc.gencost` with a warning, because
powerio does not invent zero costs. If your workflow needs costs, pick a policy
explicitly:

```sh
powerio convert case.raw --from psse --to matpower --missing-gen-cost zero -o case.m
powerio dcopf case.m -o out --missing-gen-cost quadratic --default-gen-cost 0.01,2.0,0.0
powerio gridfm case.raw --from psse -o out --missing-gen-cost zero
```

- `preserve`: leave missing costs absent (default for conversion and GridFM export);
- `require`: fail on an in service generator without cost (default for DC OPF export);
- `zero`: fill missing rows with a MATPOWER polynomial cost `[0, 0, 0]`;
- `quadratic`: fill missing rows with `--default-gen-cost C2,C1,C0`.

`--gen-cost-csv` overrides costs by generator row before the missing cost
policy runs. The header is `gen_index,bus,c2,c1,c0,startup,shutdown`:
`gen_index` is zero based in the current generator table, `bus` must match that
generator's bus id (which catches a stale table after reordering), and
`startup`/`shutdown` default to zero. GridFM stores `cp0/cp1/cp2` columns;
missing or unsupported costs still write zero columns, and the manifest
separates `missing_cost_gens`, `unsupported_cost_gens`, `zeroed_cost_gens`, and
`synthesized_gen_costs`.
