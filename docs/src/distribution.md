# Distribution networks

A multiconductor network is the conductor level distribution model, and
OpenDSS, GridLAB-D, PowerModelsDistribution ENGINEERING and MATHEMATICAL
JSON, BMOPF JSON, the multiconductor MG-RAVENS JSON profile, three-phase
pandapower JSON, and distribution CIM all parse to it. When you need a calculation, construct an
`McAcPfInstance`, `McAcOpfInstance`, `LinDist3FlowPfInstance`, or
`LinDist3FlowOpfInstance` from it explicitly (see
[Calculation instances and solutions](instances.md)).

The explicit [SINCAL multiconductor profile](sincal.md) also produces this
existing type, including when its selected powers happen to be symmetric.
Required unsupported SINCAL components reject the entire parse rather than
returning a partial network. Its balanced profile belongs to the separate
transmission backend; neither path silently falls back to the other.

```julia
using PowerIO
feeder = parse("IEEE13Nodeckt.dss")        # PioModule{MulticonductorNetwork}
net = feeder.value
net.lines[1]                               # terminal maps and the line code reference
net.linecodes[1]                           # per length impedance matrices, SI units
feeder.diagnostics                         # what the reader kept, assumed, or refused
```

The model identifies individual conductors throughout. Buses have ordered
terminals and explicit grounding, lines and switches map conductors between
terminal sets, transformers list their windings with connection kinds, and
loads and generators attach per terminal. Impedance and shunt matrices are in
SI units, per unit length, on line codes. An element the reader has no typed
slot for stays verbatim in the `untyped` table and is reported.

Rust `VoltageSource::with_reference_terminal` specifies phase voltages relative
to a declared terminal on the source bus. That terminal can float: it is not
implicitly connected to earth or an external neutral. The multiconductor
matrix builder retains the voltage differences and the equal opposite
reference currents. IR 2 uses a distinct tagged source record, so older readers
reject this new physics; ordinary earth-referenced records are unchanged.
`McAcPfInstance::source_boundary` borrows both voltage endpoints and their
phasor differences. The additive C `PioVoltageSourceBoundaryView` serves
network and PF instance callers without changing the existing C ABI layouts.
Legacy C source views reject references they cannot describe. The OpenDSS
writer preserves referenced constraints through exact equivalent circuits.
GridLAB-D and the JSON writers accept an already perfectly grounded reference;
floating references still need a qualified mapping for those targets.
Balanced/LinDist3Flow projections and neutral Kron reduction retain their
explicit reference-source restrictions.

The OpenDSS profile is the static circuit, meaning the element definitions
and their electrical data. Load shapes, solve commands, monitors, and other
calculation instructions are outside it; they stay in the retained source,
are reported as uninterpreted, and survive a same format write byte for byte.

OpenDSS imports represent source impedances as coupled branches with ideal
voltage constraints, and each ordinary line carries its effective matrices at
the snapshot frequency. LineCode assignment and later edits follow script
order. Lines that keep an assigned LineCode unchanged share one per meter
linecode named after it; a LineCode edited between assignments, or a line
that changes what it fetched, gets its own. Native `switch=yes` lines retain their finite impedance. Unknown length
units are reported; electrical equivalents do not invent a physical distance.
Canonical DSS output uses the typed frequency, snapshot mode and disabled
controls. It preserves unequal phase voltages, zero EMFs and floating source
returns using exact equivalent circuits. Reimport can introduce auxiliary
components, so canonical output is electrically equivalent rather than a text
fixed point. Unchanged source replay remains byte exact.

PowerIO starts each OpenDSS parse with a 60 Hz default. `New Circuit` creates
`Vsource.source` at the circuit's fundamental frequency. A later
`Set BaseFrequency=50` or `Set DefaultBaseFrequency=50` changes the active
circuit and solution to 50 Hz. The existing source keeps its own frequency.
When the two frequencies differ by more than 0.001 Hz, OpenDSS applies zero
source EMF. PowerIO reports `READ.DSS.SOURCE_FREQUENCY_MISMATCH` for each
enabled source whose nonzero EMF this suppresses. Its series impedance stays
in the network.

For a feeder that expects a 50 Hz OpenDSS session, put a master file in the
common parent of the feeder and its included files. Parse that file with
`PowerIO.parse`. Its directory is the default read root, so a feeder can
refer to sibling directories within it. The frequency default survives a
`Clear` inside the feeder.

```dss
Set DefaultBaseFrequency=50
Redirect feeder/Master.dss
```

To retune an existing source, use `Edit Vsource.source Frequency=50`.
Its `BaseFreq` property sets the reference frequency for its impedance.

Names from other formats can be free text (a CIM `IdentifiedObject.name`
such as `Cable type A`), but OpenDSS splits a token on whitespace, `,`, `=`,
quotes, and brackets, reads `!` and `//` as comment openers, and reads a `.`
in a bus reference as the node separator. Canonical DSS output replaces each
such character with `_` in the element, line code, bus, and circuit name and
in every typed reference to it, adds a numeric suffix when the result is
already taken in the same OpenDSS class, and reports each replacement
(`EMIT.DSS.VALUE_SUBSTITUTED`). The written deck reads back with every
element connected; the model keeps the original names.

Direct `Open` and `Close` commands on lines use the supported terminal
equivalents. Explicit `SwtControl.State` changes the line terminals even
when the control is disabled. PowerIO refuses this case with
`READ.DSS.LINE_UNRESOLVED`. PowerIO reports active controls without
executing their `Action` or `Normal` settings. Unsupported geometry blocks
numerical use or canonical conversion.

The static snapshot resolves `enabled`, `Enable` and `Disable` in script
order for loads, generators, PV systems, storage, capacitors, reactors,
transformers, autotransformers and inverter, switch and regulator controls.
A class wildcard affects existing elements. A successful `like=` copy
starts enabled. The target's later assignments still apply. A disabled
device stays in `untyped_objects()` with its class, name and a final
`enabled=no` property. It contributes no electrical device or bus.
Read diagnostics identify the inactive records. Fresh BMOPF output
reports each omission. Unchanged DSS replay preserves the original commands.
Sequential simulation keeps its separate load bindings and restricted
command set.

On fresh output the typed active and reactive load demands determine
the dispatch. The writer reuses a source `pf` while it still gives the
typed reactive demand. Otherwise it writes `kvar`, including after an IR edit.

OpenDSS load models 1, 5 and 8 carry a typed `BoundedZip` law, including
low-voltage current interpolation, upper-voltage impedance continuation and ZIP
dropout. Model 2 remains constant impedance. Models 3 and 4 carry a typed
`BoundedExponential` law: their middle-band P and Q exponents are respectively
`(0, 2)` and the native CVR exponents (default `(1, 2)`). Outside the band, both
powers follow the native fallback independently of those exponents. The Rust
`power_scale` method evaluates these per-branch multipliers. IR retains the
distinct tagged models; readers without a configuration reject it. Canonical DSS
writes the typed exponents and voltage limits ahead of stale extras or writer
defaults. Unequal per-branch parameters emit separate single-phase loads.
For a nominal exponential law, including one read from BMOPF, the writer
sets `model=4` and both CVR exponents. It reports that OpenDSS uses its
own continuation outside the voltage band. A BMOPF round trip cannot
recover the original band.

PowerModelsDistribution engineering JSON imports every component section the
typed model has a slot for. Its `time_series` section has none: the series
stay in the `untyped` table with a diagnostic, and a fresh PMD write restores
them together with each component's `time_series` references. A multinetwork
document, the output of PMD's `make_multinetwork` with one network per time
step under `nw`, parses to `PioModule{TimeSeries{MulticonductorNetwork}}`,
one network per step in `mn_lookup` time order. Each time point is labeled by
its `nw` key and carries the step's `time_elapsed` as its duration. Reading
such a document as a single network is refused with a message saying so.

BMOPF and PMD project voltage-bounded loads to their nominal laws with a
diagnostic; PMD also diagnoses its lack of exponential load fields. The
multiconductor IVR OPF and LinDist3Flow preparations refuse these loads by
default; each has an explicit opt-in that projects to the nominal law with a
diagnostic (`BoundedLoadLawPolicy::ProjectToNominal`, and the `approximate` or
`permissive` LinDist3Flow policy), described in the multiconductor IVR guide. Legacy C
load views cannot expose the voltage window and reject these loads; additive
binding views remain unfinished. Models 6 and 7 still need complete typed laws.

```julia
emit(feeder, "dss", "copy.dss")            # the source bytes, sidecars included
result = emit(feeder, "pmd")               # fresh PMD JSON
result.text
result.diagnostics
```

Nothing converts between the multiconductor and balanced models implicitly.
The balanced positive sequence equivalent is an explicit transformation that
reports its assumptions, such as voltage bases per zone, phase aggregation,
and switch merging, and refuses what it cannot represent:

```rust,ignore
use powerio::transform::{to_balanced, to_balanced_report};

let report = to_balanced_report(&feeder)?;   // readiness, assumptions, losses, diagnostics
let balanced = to_balanced(&feeder)?;        // PioModule<BalancedNetwork>
```

Python exposes the same pair as `module.to_balanced_report()` and
`module.to_balanced()`. The transformation has no C entry point in 0.11, so
PowerIO.jl does not bind it.

Multiconductor admittance matrices build directly from the multiconductor
network through `powerio_matrix::calc_multiconductor_admittance_matrix`,
which is Rust only in 0.11.

LinDist3Flow construction is likewise explicit. A module with an explicit
neutral first passes through the facade's `neutral_kron`; the returned network
records the projection provenance and the module records the transform and its
diagnostics. Instance construction then checks the supported radial model
slice, fixes the voltage reference, and creates the portable input:

```rust,ignore
use powerio::{neutral_kron, to_lindist3flow_opf_instance};

let (reduced, report) = neutral_kron(&feeder)?;
let instance = to_lindist3flow_opf_instance(&reduced)?;
```

`powerio_dist::neutral_kron_reduce` remains available when an application
needs the independently owned network projection without module records.
The projection rejects finite current limits on eliminated neutrals. Such limits
need a constraint on the recovered neutral current, which this reduced network
type cannot represent.

`powerio-matrix` compiles that instance to sparse affine rows, bounds, and
second-order cones. It does not select or invoke a solver, so the same bundle
can be handed to a native or WebAssembly-compatible conic backend.
The supported physical slice, rejected equipment and validation evidence are
recorded in the
[multiconductor LinDist3Flow design review](https://github.com/eigenergy/powerio/blob/main/docs/design/lindist3flow-multiconductor.md).

## MG-RAVENS JSON

MG-RAVENS is LANL's CIM derived microgrid interchange schema
(<https://github.com/lanl-ansi/MG-RAVENS>): one JSON document of name keyed
tables nested under the CIM class hierarchy. The format has one token,
`ravens-json`, and two profiles that share the top level shape and differ in
the classes they use. A document whose equipment is per phase
(`ACLineSegmentPhase`, `PerLengthPhaseImpedance`, `EnergyConsumerPhase`,
`TransformerTank`) is the multiconductor profile and parses here; a document
of balanced equipment (`PowerTransformer` ends with `PowerTransformerEnd`,
positive sequence line parameters, generating units with cost curves) is the
balanced profile and parses to a `BalancedNetwork` through the transmission
hub. The facade and the CLI pick the reader from the content, so
`powerio convert feeder.json --to dss` and `powerio convert case9.json --to
matpower` both work without a profile flag; `powerio_tnd::formats::ravens`
is that dispatch for library users, and a document mixing the two profiles
is refused.

| MG-RAVENS | Model |
|---|---|
| `ConnectivityNode`, `Terminal.phases` | buses, with the terminals the equipment uses; a `Ground` at a node grounds the conductors its phase code names |
| `ACLineSegment` with `ACLineSegmentPhase` | lines, every conductor in `sequenceNumber` order, the neutral included; each end's `Terminal.phases` is its own map, so a lateral landing on another phase keeps both |
| `PerLengthPhaseImpedance` | line codes in ohm/m and S/m |
| `EnergyConsumer` with `EnergyConsumerPhase` | Loads. A single-phase wye load connects between one phase and a neutral. PowerIO preserves the stated grounding and reports `READ.RAVENS_DIST.VALUE_CONFLICT` if the neutral connects only to other single-phase loads or ends at the load itself. |
| `LinearShuntCompensator` | shunt banks; `Yn` is a wye bank whose neutral is grounded, `Y` one on an ungrounded neutral |
| the `Switch` classes with `SwitchPhase` | switches with their state |
| `PowerTransformer`, `TransformerTank`, `TransformerTankEnd`, `TransformerEndInfo` with its tests | transformers, one tank per unit; each end's `phaseAngleClock` is the vector group shift, as in distribution CIM below (clock 11 on a delta–wye unit reads as `leadlag` euro), or the tank stays untyped with the represented clock named; the writer states each end's clock and the vector group (`Dyn1`, `Dyn11`) |
| `EnergySource` | voltage sources; a source whose phasors are not one balanced set is written as one single phase `EnergySource` per conductor with the same phasors |
| `RotatingMachine`, `PowerElectronicsConnection` | generators and inverter based resources |

PowerIO uses a segment’s stated `PerLengthPhaseImpedance` or calculates its
impedance from the conductor properties and positions. If a conductor
assignment is missing, MG-RAVENS output can preserve the original segment
and the records it references. A missing referenced record prevents that
export. Conversion to a format that requires the line impedance reports
`READINESS.RAVENS_DIST.EQUIPMENT_UNRESOLVED`. See
[Line impedance from conductor properties and spacing](#line-impedance-from-conductor-properties-and-spacing).

Voltage limits follow the upstream converter's line-to-line base, including
single-phase equipment. PowerIO converts them to phase-to-ground bounds in the
typed network. When an unbalanced source has a coupled Thevenin impedance,
emission writes one shared impedance branch ahead of the per-phase ideal
sources. Malformed or asymmetric source matrices are refused rather than
projected onto a different circuit.

Everything the schema cannot name is reported: a conductor outside the four
CIM phase identities (the fifth wire of a five wire code) has no
`ACLineSegmentPhase`, so such a segment is dropped with a finding, and a
network's generation costs, which belong to the balanced profile, are
dropped from the multiconductor one. Objects the reader has no typed slot
for stay untyped at their source paths and are written back there. Writing
is byte stable: a document written, read, and written again is identical.
`tests/data/dist/ravens/` holds the vendored example (Apache-2.0).

The RAVENS schema CI gate validates regenerated output after a PowerIO IR
round trip against the pinned upstream schema generator. Distribution output
uses the unmodified schema. The upstream balanced MATPOWER converter emits
two fields its own schema omits: `ConnectivityNode.SvVoltage` and `MySettings`.
Balanced output is checked against that schema with a strict supplement for
these two fields. The report distinguishes these profiles, lists every case
and diagnostic, and includes controls that reject malformed output. See
[`evals/validation/ravens/`](https://github.com/eigenergy/powerio/tree/main/evals/validation/ravens)
for the revision, commands, and scope; schema validity alone does not establish
electrical equivalence.

## pandapower three-phase JSON

pandapower JSON has one token, `pandapower-json`, for balanced and three-phase
networks. A document whose `asymmetric_load`, `asymmetric_sgen` or
`res_bus_3ph` table has rows is a network for pandapower's `runpp_3ph`, and
`powerio_tnd::formats::pandapower` reads it here. The facade and the CLI pick
the reader from the content. The reading follows the `runpp_3ph` model of
pandapower 3.5. Every bus has the phase terminals 1, 2 and 3 and a grounded
neutral 4, lines turn their sequence data into phase matrices, an external
grid is an ideal source, and loads and static generators are constant power,
balanced or per phase.

| pandapower | Model |
|---|---|
| `bus` | buses. A GeoJSON Point in `geo` is the bus location |
| `line` | lines. The sequence data become phase matrices per meter. `parallel` scales them |
| `trafo`, `trafo_characteristic_table` | transformers of vector group `Dyn` or `YNyn`, with ratio taps and a zero-sequence correction |
| `load`, `asymmetric_load` | constant power loads, wye or delta |
| `sgen`, `asymmetric_sgen` | generators, wye or delta |
| `shunt`, `shunt_characteristic_table` | shunts, with a step from `shunt_characteristic_table` when it applies |
| `switch` | bus-bus switches. A closed switch with `z_ohm` is a 1 m line. An open line or transformer switch moves the element end behind an open switch |
| `ext_grid` | ideal `VoltageSource`s |

`runpp_3ph` fixes only the positive sequence of an `ext_grid`. It puts the
short-circuit impedance in the negative and zero sequence.
`READ.DIST.PANDAPOWER_APPROXIMATED` reports the approximation. The same code
reports a shunt at an `ext_grid` bus. `runpp_3ph` puts the shunt's admittance
in place of the zero-sequence admittance of the `ext_grid`.

A transformer keeps the winding model. A zero-sequence correction then makes
its zero sequence match the T model of pandapower's `pd2ppc_zero.py`. For
`Dyn` this is one shunt `(Y/3) * ones(3, 3)` at the LV bus. For `YNyn` there
are shunts at both sides. The LV winding then has a neutral impedance on a
terminal of its own, which is not grounded.

The ratio changers `tap` and `tap2` of type `Ratio` or `Symmetrical` set the
winding taps. pandapower multiplies them. With `tap_dependency_table`,
`vk_percent` and `vkr_percent` come from the `trafo_characteristic_table` row
at `tap_pos`. The ratio and the angle of that row are not mapped. That
changer stays at the nominal ratio. So do a changer of another type and a
ratio changer with a phase step. `READ.DIST.PANDAPOWER_APPROXIMATED` reports
each one that pandapower moves off the nominal ratio.

A shunt draws `p_mw` and `q_mvar` times `step` at `vn_kv`. With
`step_dependency_table` it draws the `shunt_characteristic_table` row of its
step instead. A closed line or transformer switch changes nothing in the
solve. It remains only in the retained source. An open switch whose bus is no
end of its element opens the from end of a line or the LV winding of a
transformer, as in pandapower. A switch of a `trafo3w` (`et` `t3`) or of
another element type is not mapped.

This reading does not map the other element tables yet, and reports each one
it drops with `READ.DIST.PANDAPOWER_TABLE_UNSUPPORTED` or
`READ.DIST.PANDAPOWER_ELEMENT_UNSUPPORTED`. A document with rows only the
balanced reader maps keeps reading balanced, as in PowerIO 0.12.0, when that
reader accepts it. These are the rows of `gen`, `storage` and `dcline`, a
`trafo` row of a vector group other than `Dyn` or `YNyn` and a `shunt` row
whose step has no characteristic row. So does an in-service `shunt` row whose
step depends on a table it does not name. The balanced reader then warns that
it drops the per-phase detail. A transformer or an impedance that joins buses
changes the connectivity, so `powerio batch` skips a three-phase network read
without one. These are in-service rows of `trafo3w`, `impedance` and `trafo`
of a vector group other than `Dyn` or `YNyn`. An element out of service or on
an out-of-service bus is kept with `in_service` false in its extras. The
correction shunts of such a transformer carry it too.
`READ.DIST.PANDAPOWER_OUT_OF_SERVICE` reports the element once. Other formats
emit it in service. An out-of-service element whose data the reading cannot
map is dropped instead. `READ.DIST.PANDAPOWER_ELEMENT_UNSUPPORTED` reports
it. Writing a three-phase network to `pandapower-json` returns its unchanged
source; any other multiconductor network is refused with
`EMIT.DIST.PANDAPOWER_UNSUPPORTED`.

`tests/data/dist/pandapower/tiny_3ph.json` is a synthetic fixture.
`evals/validation/validate_pandapower_3ph.py` is the oracle. It solves each
case with `runpp_3ph` and compares the phase voltages with OpenDSS solving
PowerIO's converted deck.

## PowerModelsDistribution MATHEMATICAL model

`pmd-math-json` is the PowerModelsDistribution MATHEMATICAL model, the per
unit, index keyed form that PMD builds its JuMP models from. The writer
follows `transform_data_model`: it lowers each transformer into PMD's loss
model (one virtual bus and resistance branch per winding, star reactances
between windings, the no load admittance at the first winding's internal
bus, and an ideal two winding unit per winding), lowers sources into
generators behind their Thevenin impedance, floods `settings.vbases_default`
across lines and switches and through the ideal units' ratios as
`calc_voltage_bases` does, and rebases every object as `make_per_unit!`
does. A grounded neutral is Kron reduced by default
(`PmdMathEmitOptions::kron_reduce`), and the document says
`is_kron_reduced`. The `map` entries PMD writes are written too, and the
reader folds through them: a load's ZIP parts, a transformer's virtual buses
and branches, and a source's generator and virtual bus come back as one
element each; a wye load that lists as many connections as powers returns
on the neutral the reduction eliminated, restored at its bus as a grounded
terminal. Each virtual transformer carries its winding nameplate in
`sm_nom` in engineering power units, including in a per-unit file. The
emergency limit `sm_ub` scales with the system power base. If a nameplate
is absent or invalid, the reader reports the substitute base and restates
the impedance on it. A load without a nominal voltage and an island no stated base
reaches are written with a stated default and a finding where PMD's own
functions would stop. `tests/data/dist/pmd/math/` holds PMD v0.16 exports of
five of its own cases, ENGINEERING and MATHEMATICAL side by side, which the
tests compare the writer against field by field.

## Distribution CIM

The `cim-dist` format reads and writes CIM RDF/XML for unbalanced feeders in
the profile the GridAPPS-D and CIMHub tools exchange: one document in the
`http://iec.ch/TC57/CIM100#` namespace, the iec61970cim17v40 and
iec61968cim13v13 release that CGMES 3.0 also uses, with `ConnectivityNode`
connectivity and per phase equipment. The reader also accepts the older
versioned `CIM-schema-cimNN` namespaces and refuses a document set that mixes
CIM16 and CIM100. Input is one document, or a directory whose top level `.xml`
documents read as one case, with `rdf:about` records extending the ones
another document defines. Files in subdirectories are not part of the case,
and ZIP archives are not read yet. A `.xml` document, a nameless source, or a
directory routes here when it carries per phase classes or the IEC 61968
customer classes (`ServiceLocation`, `UsagePoint`) and no CGMES
`md:FullModel` header.

| CIM | Model |
|---|---|
| `ConnectivityNode`, `Terminal` | buses, with the terminals the equipment uses |
| `ACLineSegment` with `ACLineSegmentPhase` | lines, conductors in `sequenceNumber` order; each phase's `sequenceNumber` names its `PhaseImpedanceData` row and column |
| `PerLengthPhaseImpedance`, `PerLengthSequenceImpedance`, segment `r`/`x` totals | line codes in ohm/m and S/m |
| `EnergyConsumer` with `EnergyConsumerPhase` | loads, per phase power |
| `LinearShuntCompensator` with its phases | shunts; sections multiply the per section admittance |
| the `Switch` classes with `SwitchPhase` | switches with their state and rating |
| `PowerTransformer` with `PowerTransformerEnd`, `TransformerMeshImpedance`, `RatioTapChanger` | transformers of any winding count, with taps |
| `TransformerTank` with `TransformerTankEnd` | one transformer per tank, grouped by its `PowerTransformer` in the `cim_power_transformer` extra |
| `Asset` linking a tank to `TransformerTankInfo`, with `TransformerEndInfo` | winding ratings, connections, and resistances |
| `ShortCircuitTest` | short circuit reactances between winding pairs, and winding resistances when no end info states one |
| `NoLoadTest`, `TransformerCoreAdmittance` | the `%noloadloss` and `%imag` extras |
| `EnergySource` | voltage sources, with the series impedance in `rs`/`xs` extras |
| `WireInfo.ratedCurrent` of a segment's `PowerSystemResource.AssetDatasheet` | the segment's ampacity, `i_max` on each conductor |
| `Diagram` with its `DiagramObject`s and `DiagramObjectPoint`s | coordinates: a segment's points, in `sequenceNumber` order, are its route, the first at terminal 1. A connectivity node takes its own drawing, else that of a terminal there: one point is a stated bus location, and the centroid of several is derived. Without either, its bus takes the end of the first segment there, else the point of other equipment at it or of the composite switch that holds a switch; these are derived. A drawing that places nothing is reported unmapped with its points |

`SinglePhaseKind` A, B, C, and N map to terminals 1, 2, 3, and 4, and the
split phase s1 and s2 to 1 and 2. A conductor beyond those four has no CIM
phase, so the writer reports it. An enumeration written as text
(`<cim:Terminal.phases>A</cim:Terminal.phases>`), as some CIM16 exports
state it, reads like the reference form.

One `Diagram` gives the coordinates: the first whose name or description
names an `EPSG:` code, else the first. A code known to be geographic
(EPSG:4326, EPSG:4258, and other widely used ones) reads as x = longitude and
y = latitude. Any other code is projected when a coordinate lies outside the
range of degrees. Otherwise the coordinates fit either reading, so the space
stays undeclared with a `READ.CIM_DIST.VALUE_UNSUPPORTED` finding naming the
code. A diagram without a code is a drawing. PowerIO does not reproject: the
network's `geo` metadata names the CRS, and a geographic layer applied with
`apply_geo_layer` replaces the coordinates with reprojected ones.

### Line impedance from conductor properties and spacing

When a segment omits `PerLengthImpedance`, PowerIO calculates it from
conductor properties and spacing. Each `ACLineSegmentPhase` identifies
its `WirePosition` by sequence number. Its `PowerSystemResource.AssetDatasheet`
identifies the record containing its electrical properties (`OverheadWireInfo`, `WireInfo`,
`ConcentricNeutralCableInfo` or `TapeShieldCableInfo`). The OpenDSS line
constants that read `geometry` calculate it, under OpenDSS's default earth
(Deri, 100 ohm-m) since CIM states none, reported once as a
`VALUE_DEFAULTED` finding. Positions and diameters are meters and
resistances ohm/m, as CIM states them; `diameterOverScreen` is the tape's
inside diameter. A position repeated with the same coordinates is one
position. A neutral (`N`) phase the segment's `Terminal.phases` does not
state is Kron reduced, as an OpenDSS line on a spacing with more conductors
than phases reduces its neutrals; one the terminals state stays a conductor.

A position no phase names leaves the impedance unknown (an unstated neutral
changes every phase entry), and the segment is refused with the position
named: `READ.CIM_DIST.IMPEDANCE_UNRESOLVED`, or an untyped segment in
MG-RAVENS; either way conversion to another format refuses it. The
MG-RAVENS `IEEE13_Assets` example, as XML or JSON, is such a document: it
names no wire for the neutral of nine of its eleven segments (`650632`,
`632670`, `670671`, `671680`, `632633`, `632645`, `671684`, `684611` and
`684652`); `645646` states a `PerLengthImpedance`. Segment `692675` specifies all
its concentric-neutral cables. Its calculated impedance matches OpenDSS to 2e-5,
the difference of the exporter's 1609.3 m mile; the same conductors stated
completely, neutral included, match OpenDSS to 1e-13 of each matrix's
largest entry.

For an MG-RAVENS JSON file with a matching OpenDSS feeder, supply the original
conductor assignments with the conversion command.

```sh
powerio convert IEEE13_Assets.json --neutral-conductors-from IEEE13_Assets.dss --to bmopf-json -o feeder.json
```

The reader matches the line name, both endpoints and their phase order, length,
spacing and conductor positions before using a missing neutral. It reports the
line, position and OpenDSS conductor name for each assignment. The phase
conductor properties still come from the JSON.

LANL’s IEEE13 example also marks twelve single-phase loads as ungrounded.
For example, OpenDSS connects load `645` between phase 2 and ground when it
reads `Bus1=645.2 Phases=1 Conn=Wye`. The MG-RAVENS exporter tests the bus
name for a literal `.0` and writes `EnergyConsumer.grounded = false` for
that load. PowerIO preserves this field. Use the original OpenDSS file as
input when you need to solve the published feeder. [LANL’s exporter](https://github.com/lanl-ansi/MG-RAVENS/blob/a71aa2d02f51bbd999d30ce5047c0e7ebc52e4ed/ravens/xml/opendss2xml.py#L356-L364)

Without a `BaseFrequency`, distribution CIM reads at 60 Hz in both CIM16 and
CIM100, with a `READ.CIM_DIST.VALUE_DEFAULTED` finding. The namespace identifies
the schema, not the grid's operating frequency; state `BaseFrequency` for 50 Hz
or another frequency.
`Circuit`, `CompositeSwitch`, and `PSRType` are context
(`READ.CIM_DIST.CONTEXT_UNMAPPED`). The IEC 61968 customer classes route a
document here. The reader reports `ServiceLocation` and `UsagePoint` as
unmapped unless the
[ADMS extension](#cim16-lv-exports-with-the-schneider-electric-adms-extension)
maps them.

A single-phase service can have a two-wire primary and two half windings
on one bus. In the `PowerTransformerEnd` form, PowerIO writes independent
coils (`WindingConnection.I`), with `s1N` and `s2N` on the secondary.
The coils run from terminal 1 to the neutral and from the neutral to
terminal 2. Reversing a phase-to-phase primary swaps the two secondary
clocks, 0 and 6. The neutral stays a wire through the service drop. A
solid bond grounds it, while a grounding reactor retains its impedance.
An unsupported terminal assignment gets `EMIT.CIM_DIST.VALUE_COLLAPSED`.
MG-RAVENS carries the coil order in `OrderedPhaseCodeKind`.

A tank end's terminals follow from its `TransformerTankEnd.phases`, in the
form the dss reader gives the equivalent OpenDSS transformer: a line to
neutral end `A` is terminals `1, 4` (`bus.1.0`), a line to line end `AB` is
a delta winding on `1, 2`, a three phase end is `1, 2, 3` in delta or
`1, 2, 3, 4` in wye, and the center tap halves `s1` and `s2` are `1, 4` and
`4, 2` (`bus.1.0` and `bus.0.2`), so they stack to the full secondary
voltage. Catalog values use `ratedU`, `ratedS`, and `r` in V, VA, and
ohm. `ShortCircuitTest.leakageImpedance` is the standard impedance magnitude
in ohm referred to the energised end; the pair reactance is derived with
`X = sqrt(|Z|² - R²)` after resolving the winding resistances, including when
a test loss is zero/unstated. Test losses are in kW;
`NoLoadTest.excitingCurrent` is percent of rated current at the test's
`basePower`, and percentages are rescaled to winding 1's rating. The
producer-specific GridAPPS-D convention that places X in this magnitude field
is not supported or automatically inferred; those inputs need normalization
to the standard convention before import. End
resistances (`TransformerEndInfo.r`) take precedence over resistances split
from test losses, a loss of 0 states nothing, and a nonzero loss that
disagrees with the end resistances is reported
(`READ.CIM_DIST.VALUE_CONFLICT`).

Tank phase clocks are the vector group shift the physics stamps
(`powerio_dist::transformer`'s delta orientation): aligned connections are
clock 0, a three-phase D/Y unit is clock 1 when the high voltage winding
leads (OpenDSS's default `leadlag`) and clock 11 when the low voltage
winding leads, and reversed single-phase center-tap halves are clock 6. A
D/Y unit stating clock 11 reads with `leadlag` euro, so it stamps the -30
degree shift. Other clocks, invalid clocks, inactive tanks or parents, and
disconnected end terminals are refused. An absent clock is assumed to match
the layout with a diagnostic. Fresh writing derives the clock from the
current windings and `leadlag` and reports conflicting retained metadata;
the `PowerTransformerEnd` form states its clocks whenever OpenDSS's default
convention does not represent them, so a unit neither convention represents
(a Y-D-D unit whose deltas roll opposite ways) is written with its clocks
and refused on reading, never read back with a winding shifted.

A transformer whose extras carry
`cim_form = "tank"` is written as tanks, grouped under the `PowerTransformer`
its `cim_power_transformer` extra names, with tanks of identical catalog data
sharing one `TransformerTankInfo`; every other transformer, including those
from other formats, takes the `PowerTransformerEnd` form.

Regulator controls, distributed energy resources
(`PowerElectronicsConnection`), machines, operational limits,
`LoadResponseCharacteristic`, and `TopologicalNode` only documents are not
mapped yet, and the reader reports each of them: a class with no mapping is
counted per class (`READ.CIM_DIST.CLASS_UNMAPPED`), a property no mapping reads
is counted per class and property (`READ.CIM_DIST.FIELD_UNMAPPED`), and a
segment with no impedance is an error severity finding
(`READ.CIM_DIST.IMPEDANCE_UNRESOLVED`). Conversion to another format refuses
such a segment (`READINESS.CIM_DIST.IMPEDANCE_UNRESOLVED`): its placeholder
line code has zero impedance, which would be a short circuit between its
buses. OpenDSS geometry lines are refused for the same reason;
[Electrical readiness](electrical-readiness.md) describes both checks.

Disconnected or out-of-service switches read as open, preserving connectivity.
For other mapped equipment, the reader refuses an out-of-service state or a
disconnected terminal because the 0.11 model cannot represent that electrical
status. `inService` takes precedence over `normallyInService`. Per-phase delta
compensators and incomplete-phase delta banks are refused rather than converted
to phase-to-ground admittances; balanced three-phase delta banks remain supported.

A network read from distribution CIM records `cim-dist` as its source format.
A same format write of a single document returns its bytes. Canonical output is
one CIM100 document with no `md:FullModel` header. Imported mRIDs pass through
and the rest are UUIDv5 values, and the written numbers are the ones the reader
maps back exactly, so write, read, write is byte stable. The output is not
fully qualified against external producer corpora. The committed synthetic
tank cases are checked against native OpenDSS grounded admittance stamps and
loaded coil phasors by `evals/validation/validate_cim_tanks.py`, including fresh
CIM writing, a clock-1/clock-11 control and a clock 11 tank read as
`leadlag` euro. This does not establish support for
producer dialects outside the documented electrical profile.

### CIM16 LV exports with the Schneider Electric ADMS extension

The reader recognizes Schneider Electric ADMS low-voltage exports by the
exact namespace URI
`http://www.schneider-electric-dms.com/CIM16v33/2017/extension`.
Any XML prefix works. The examples below use `sedms:`.

Each `UsagePoint` becomes one load on the bus reached through
`sedms:ServiceLocation.Terminal`. The reader uses
`sedms:ServiceLocation.phases`, falling back to the terminal's phases when
the property is absent or unreadable. A neutral alone cannot carry demand.
The reader drops that service point, its loads and its generation with
`READ.CIM_DIST.RECORD_DROPPED` diagnostics.

The meter's `sedms:UsagePoint.p` (W) and `.q` (var) are shared equally over
its power channels. A `FlexibleLoad` connects an inverter to the meter named
by `sedms:FlexibleLoad.Customer`. Its nameplate is `pMax` (W). A dispatchable
inverter ranges from zero to that rating. A fixed inverter holds `pAvg` (W)
at unity power factor.

| Service conductors | Load | Inverter | Power channels |
|---|---|---|---|
| One phase with a stated or assumed neutral | Single phase | Single phase | 1 |
| Two phases without neutral | Phase to phase | Single phase | 1 |
| Two or three phases with neutral | Wye | Four leg | 2 or 3 |
| Three phases without neutral | Delta | Three leg | 3 |

These exports usually state no `EnergySource`. They mark the nodes where the
network joins its supply with `sedms:ConnectivityNode.stitchingInfo`. By
default the reader places no supply. A `READ.CIM_DIST.VALUE_UNSUPPORTED`
diagnostic names each group of stitched nodes and the equipment on them. A
switch that states no position in `Switch.open`, `Switch.normalOpen` or its
`SwitchPhase` records reads as open, with a diagnostic that lists any phase
positions the export does state.

The `assume_adms_supply` option projects a supply onto the export:
`CimReadOptions::default().assume_adms_supply(true)` in Rust, passed through
`ParseOptions::cim_dist`, or `--cim-assume-adms-supply` on the command line.
It also closes the switches with no stated position. A switch or a phase
stated open stays open. A group needs a shared, nonempty
`sedms:ConnectivityNode.connectedCircuits` value, consistent stitching
markers and at least one valid `sedms:ConductingEquipment.ratedVoltage`
in volts. Conflicting ratings, ambiguous circuit assignments and missing
phase conductors leave the affected connections unresolved with diagnostics.
For a valid group the option places an ideal three-phase source at the rated
voltage (single precision), 1 pu and 0°. Closed switches join the new busbar
to each feeder on the conductors its mapped equipment uses. Each inferred
supply produces a `READ.CIM_DIST.VALUE_DEFAULTED` diagnostic.

A service location drawing can locate a bus when no equipment drawing does.
A GIS diagram (`sedms:Diagram.type` of `GIS`) without a CRS uses projected
coordinates. A projected supply busbar lies at the centroid of its located
feeders.

A `cim-dist` rewrite emits CIM100, with a projected supply as an
`EnergySource` and an unresolved switch as open. The writer reports dropped
inverters, including resources from `FlexibleLoad`. Synthetic feeders in `powerio-dist/tests/cim.rs` cover
the mapping. Validation against a published ADMS export remains open.

### Distribution CIM status

- **CIM release.** CIM100 (`http://iec.ch/TC57/CIM100#`): IEC 61970
  cim17v40 with IEC 61968 cim13v13. The reader also takes the older
  `CIM-schema-cimNN` namespaces; the writer always emits CIM100. cim18v17,
  and the IEC 61970-460 and -470 profiles that replace IEC 61968-13 CDPSM,
  are not implemented.
- **Application profile.** The single document feeder profile the GridAPPS-D
  and CIMHub tools exchange, with `ConnectivityNode` (node breaker)
  connectivity and per phase equipment, and the CIM16 LV exports with the
  Schneider Electric ADMS extension described above. Format discovery
  (`powerio::grid_formats`) labels the `cim-dist` token
  "CIM distribution (CIM100 cim17v40, GridAPPS-D profile)".
- **Input.** One document, or the top level `.xml` documents of a directory,
  read through the same `Source` acquisition as every directory format: the
  `POWERIO_MAX_REFERENCED_BYTES` budget applies and symbolic links are
  refused. ZIP archives are not read; the bounded ZIP reader is still private
  to the CGMES reader.
- **Validation.** The CIM schema workflow checks fresh output for every
  committed distribution fixture against the cim17v40 vocabulary and the
  GridAPPS-D `rc4_2021` profile classes CIM-Graph generates
  (`evals/validation/cim_dist`); PowerIO output has no vocabulary errors.
  `evals/validation/validate_cim_tanks.py` compares the tank fixture with
  native OpenDSS. CIM-Graph round trips and cimhub-opendss comparisons are
  not run yet.
- **Not mapped.** Regulator and tap changer controls (`RegulatingControl`,
  `TapChangerControl`), distributed energy resources
  (`PowerElectronicsConnection`) and machines, operational limits, and
  `LoadResponseCharacteristic` are reported on read
  (`READ.CIM_DIST.CLASS_UNMAPPED`, `READ.CIM_DIST.FIELD_UNMAPPED`). A
  document that connects equipment through `TopologicalNode` (bus branch)
  only is refused. On write, generators, inverter based resources, and
  control profiles are reported as dropped (`EMIT.CIM_DIST.RECORD_DROPPED`),
  as are conductors beyond A, B, C, and N (`EMIT.CIM_DIST.FIELD_DROPPED`).
  Because generators do not survive a CIM round trip, `cim-dist` is not yet
  in the conversion matrix.

## GridLAB-D profiles and projects

The `.glm` extension selects the PNNL 5.3 profile (`gridlabd`, aliases `glm`
and `gridlabd-pnnl`). Select `gridlabd-arras` explicitly for Arras 4.3. The
profiles differ in source interpretation, including conditional preprocessing;
sharing a file extension does not establish equivalent electrical behavior.

```sh
powerio summary feeder.glm --from gridlabd-arras
powerio convert feeder.glm --from gridlabd-arras --to gridlabd-arras -o copy
powerio serialize feeder.glm --from gridlabd-arras -o feeder.pio.json
powerio convert feeder.pio.json --to gridlabd-arras -o canonical
```

Both GLM targets emit directories. An unchanged same-profile module retains
the entrypoint's original relative path and all acquired include files, byte
for byte. Parsing or writing never executes the simulator. Replay reads only
the retained dependency buffers, even if the original files have since disappeared.
Unreferenced supplied buffers remain on the source module but are not copied to
the emitted project.
Absolute include paths cannot be relocated byte exactly and are refused.
When a caller supplies external definitions through `glm::PreprocessOptions`,
replay reports that those inputs must accompany the files; the module's
`org.powerio.gridlabd` extension records them. The profile also appears in
source descriptors. The legacy network `source_format` field stays unset so
the existing IR 2 record remains compatible.

Unused passive equipment definitions remain in source with a diagnostic. The
reader follows configuration, conductor and spacing references from instantiated
objects; a connected unsupported device still fails. This lets shared equipment
libraries contain unused transformer or triplex definitions.

Fresh networks, edited modules, IR-restored modules and cross-profile writes
generate `case.glm` from the typed network. Rust's
`powerio_dist::glm::emit_canonical` offers single-file output directly from a
network value. Emission validates physical support before writing any output.
Names beginning with a digit or hyphen retain their IDs; canonical output enables
native relaxed naming when required.

The currently qualified electrical profile covers phase-to-earth sources,
node/meter/load objects, independent P/I/Z load terms, parented loads, and
overhead and underground lines with explicit phase matrices or conductor/spacing
configurations at 50 or 60 Hz. Overhead geometry uses the pinned modified-Carson
constants and enabled image-potential capacitance. The resulting linecode records its calculation
and neutral-reduction provenance; canonical output writes current matrices.
Diagnostics report coefficient calculation and the loss of geometry provenance on
canonical emission. Map coordinates never determine conductor spacing or length.
Three-phase subsets keep their A/B/C identities. Bus earth returns do not
constitute explicit line neutrals. A geometry configuration with a neutral
imports GridLAB-D's reduced phase circuit, with zero neutral voltage at both
ends; it does not provide separately solved neutral voltage/current values.
Underground geometry supports concentric-neutral and tape-shield cables. The
selected dialect matters: PNNL includes a separately declared neutral in the
reduction; pinned Arras omits it for concentric-neutral cables. Arras's tape-shield
model uses the first active phase's neutral parameters for the separate neutral's
self impedance. The reader preserves these native differences in the resulting
matrices and reports the selected interpretation. Arras tape-shield geometry
without a separate neutral is singular and is refused. Unshielded phase-cable
geometry is accepted only for Arras, whose native model omits its separate neutral
and charging capacitance; PNNL rejects that geometry. Canonical output carries the
calculated matrices, so it does not reinterpret geometry under the target fork.

Numerical `iteration_limit` settings and voltage/current dump objects remain in
retained source and are reported; they do not become network components.
`line_limits`, positive default voltage convergence tolerances and
`multi_recorder` objects are also retained and reported. Passive equipment
names resolve case-sensitively, including names differing only by case;
typed component names still need distinct case-insensitive identities.
Ordinary transformers support three-phase `WYE_WYE` (also numeric `1`) and
single-phase `SINGLE_PHASE` connections with explicit voltages and positive series
resistance/reactance. They map to grounded winding records and retain device
coordinates. Canonical output uses the current winding voltage, resistance and
reactance; source-only configuration objects are not required after an IR round
trip. OpenDSS output explicitly disables its additional anti-floating admittance
for these imported circuits. The total rating can be explicit or the sum of
phase ratings; conflicting totals beyond the native 1% limit fail. Individual
phase nameplate declarations remain in source and are reported.

FBS grounded-wye transformers preserve the finite default core admittance in
the existing `no_load_shunt` winding-2 record. Canonical NR GLM represents it
as a constant-impedance load at the secondary bus, with a diagnostic identifying
its contribution to the transformer port current. OpenDSS uses its equivalent
winding-2 exciting branch. A connected directed FBS tree without an explicit
source uses its unique upstream root's phasors; ambiguous roots, cycles and
implicit-source switch/regulator networks fail. Other transformer connections,
non-unit ordinary-transformer taps and explicit source magnetizing parameters
still need qualification.

For both pinned engines, NR `DELTA_DELTA` (also numeric `2`) stamps three
grounded-wye branches, including zero-sequence transfer. The reader preserves
that native circuit in existing winding records and issues
`READ.GLM.TRANSFORMER_EQUIVALENT`. The `gridlabd_declared_connection` extra keeps
the original label across IR; it does not carry electrical parameters. Canonical
GLM writes the effective `WYE_WYE` circuit and diagnoses the label change.
This is native-engine compatibility, not physical delta winding isolation;
physical delta export still requires its own mapping.

FBS `DELTA_DELTA` instead imports its native hybrid equations as a nine-terminal
admittance with two ideal external contacts. Three auxiliary voltages encode
scaled output currents: the native law removes common-mode input voltage but
transfers common-mode current. This preserves the pinned solver's behavior for
unbalanced grounded loads without substituting physical delta isolation.
Coordinates follow the equivalent's shunt and contacts; ratings remain
source-only and are diagnosed. Twelve native comparisons cover both forks,
step-up/down/equal voltages, and wye/delta loads through IR and OpenDSS.
OpenDSS writing preserves the full asymmetric admittance with coupled two-port
blocks and exact diagonal corrections. Internal negative-element losses are
not physical device losses; measure the aggregate external ports. Canonical
GLM writing of this auxiliary-node equivalent remains unsupported.

`DELTA_GWYE` (also numeric `3`) imports for NR and FBS as three single-phase
coils. Each primary joins two phase terminals; each secondary joins its phase
to ground. The native step-up and step-down orientations differ, including
their phase shifts. The mapping preserves that orientation and zero-sequence
blocking without depending on a target's default transformer clock angle.
Coil ratings use one third of total power and secondary coil voltage uses
line-to-neutral voltage. Both pinned engines and IR-restored OpenDSS agree
on unbalanced step-up, step-down, equal-rating and IEEE8500-parameter circuits.
Coordinates attach to all three coils. Canonical GLM groups a complete coherent
three-coil bank into one native `DELTA_GWYE` transformer. Its configuration uses
the current effective winding voltages, total rating and series impedance,
including edits after IR restoration. Diagnostics identify the grouped coil
names; coincident component points remain on the bank. Conflicting points fail.

The coils must share effective voltages, ratings and impedance, and their phase
pairs must match the native orientation for the current voltage ratio. Incomplete
or unequal banks, parallel banks at the same endpoints, grounded primary returns,
and ratio edits that cross the native orientation boundary require additional
mappings and fail explicitly. Component qualification covers step-up, step-down,
equal-voltage and IEEE8500 nameplate cases on both forks. Complete IEEE8500
canonical qualification is described below; the other bank restrictions remain.

NR `WYE_WYE` regulators preserve Type A/B per-phase ratios and series resistance
as single-phase winding records. An object tap overrides its configuration tap.
Manual missing taps use the native neutral position; an active controller needs
explicit taps on every active phase and produces a frozen-control warning.
Unit suffixes follow the selected engine: PNNL's `regulation` field has no unit,
while Arras publishes `%`. Bare numeric values retain their native meaning.
The winding's 1 VA normalization base is marked as defaulted and is not a declared
nameplate rating. The `rating_is_normalization_base` extra preserves that fact in
IR; cross-format writers diagnose loss of that metadata. Device coordinates attach to every resulting phase record.
Canonical GLM emits manual regulator equivalents from current winding values;
OpenDSS uses `xscarray=(0)` to avoid its scalar zero-reactance substitution.
FBS `WYE_WYE` regulators instead retain ideal zero-leakage winding constraints;
the native FBS solver ignores declared regulator resistance. OpenDSS emission
uses a one-ohm winding resistance followed by its exact negative, eliminating
both at an unloaded internal bus. This preserves the ideal ratio and external
currents without an arbitrary small leakage. A diagnostic identifies the added
line: physical secondary powers and total losses include it. The typed value
and IR retain zero leakage.

Canonical GLM now writes grounded ideal phase ratios as a series of native FBS
manual regulator stages. Each stage changes one phase and passes the other
connected bank phases at unity ratio. This avoids native current/loss errors
from parallel single-phase regulator objects. Ratios come from current effective
winding voltages; unrelated ratios do not need a common integer tap lattice.
Generated intermediate buses are internal to the equivalent, and diagnostics
identify the physical bank ports. Distinct component points remain on separate
stages. Declared winding ratings are diagnosed as omitted because native
regulator configurations have no power-rating field. Reimport absorbs redundant
unity coils without multiplying the stage count. Open-delta connections, banked initialization and floating-return GLM
writing remain unfinished.

Plain ideal closed switches likewise use cancelling resistances in OpenDSS;
plain open contacts are disabled and have no artificial line charging or leakage.
Switches retaining source-specific impedance declarations use the existing
source-aware path.
OpenDSS `Line` objects with `switch=yes` retain their finite line impedance and
fixed terminal states. Operating-point `switch_closed` columns address typed
ideal `DistSwitch` contacts. An application can add an explicit series contact
while retaining the imported finite branch; this supplies contact states without
executing an OpenDSS switching sequence.
 Transformer cancellation currently covers complete two-coil,
single-phase winding records with grounded or floating secondary returns and
no core or neutral shunts. A floating return uses two cancelling conductors,
preserving common-mode displacement. Other ideal-transformer profiles need
further qualification.

Canonical node convergence is set to `1e-9 V`. FBS output permits 1,000
iterations so larger edited feeders can reach that stopping precision. The tighter former absolute
setting could prevent IEEE13 from converging despite stable electrical values.
This is an engine stopping criterion, not the validation comparison tolerance.

The pinned IEEE13 and IEEE37 NR feeders are qualified against PNNL, Arras and OpenDSS for
all bus-phase voltages, source currents, line/transformer terminal currents,
terminal powers and losses, and original load-object currents/powers. Checks
include independently edited input, IR-restored canonical output and current
balance at every bus. This evidence applies to those feeders and their documented
edits; it does not establish the unfinished profiles above. IEEE37 starts downstream
of its regulator; its NR delta transformer uses the equivalent described above.
Its parent-directory include uses the existing explicit acquisition-root API. See
`evals/gridlabd/README.md` for the reproducible oracle and measurement conventions.

The legacy IEEE4 grounded-wye step-down feeder has fixed-state qualification
with its original default FBS solver and implicit upstream source. Both pinned
forks and OpenDSS agree on all bus and device-port measurements; deliberately
omitting its small default core current fails the comparison. This does not
qualify every IEEE4 transformer configuration.

IEEE34 and IEEE123 NR also have fixed-state qualification across both forks and
OpenDSS, including per-phase manual capacitor admittances and switch/regulator
states. Their edited-state qualification remains pending. The harness documents
per-feeder stopping settings and numerical comparison budgets.

Capacitor `VAR`, `VOLT`, `VARVOLT` and `CURRENT` controls import as fixed
snapshots only when every phase has an explicit switch state and control is
individual. `READ.GLM.CONTROL_FROZEN` reports excluded control execution.
Thresholds, sensing references and delays remain in source; canonical output
uses manual coils with the current typed admittances. Missing switch states and
unqualified banked initialization fail. A single-phase manual bank sensing its own phase is supported. An explicit `cap_nominal_voltage` sets its admittance base; otherwise native initialization uses the parent bus nominal voltage.

The IEEE8500 native reference harness compares its original PNNL input with
explicit static configurations on both forks. Arras requires `triplex_load` constant
power declarations where this older input uses `triplex_node.power_1/power_2`.
The harness also handles different dump-mode spellings. That initial dump-only
reference remains separate from full-precision import qualification.

The complete pinned IEEE8500 fixed-state case now has native-to-OpenDSS import
qualification through IR, across both forks. The full-feeder harness compares
all 4,879 native bus objects and 4,876 device ports, including center-tapped
services, triplex neutral currents and ideal regulators/switches. It verifies
physical powers and losses, native loss-report conventions, and current balance
at all non-source, non-ground bus terminals. The original PNNL input and portable
static input produce identical typed circuits. Native convergence is tightened
from a nominal-voltage fraction of `1e-4` to `1e-12` for comparison; electrical
data and the common comparison budgets are unchanged. A deliberately wrong
regulator tap must fail.

The pinned IEEE8500 case also qualifies fresh canonical GLM on both forks,
including IR-restored, rebased, explicitly grounded-source and typed edited
circuits. Reimported GLM and both DSS outputs agree at every original bus and
physical link port. Edited circuits change load powers, winding voltages/taps,
leakage and line lengths; their results are checked against the independent DSS
engine and bus current balance. The harness preserves all 82,901 electrical
observations per comparison. The ten engine/stage cases pass 38 comparisons
and 187,550 current-balance observations without relaxing comparison budgets.
This does not establish the remaining IEEE9500 or general OpenDSS profiles.

Grounded center-tapped services import as four typed windings and a
constant-impedance load at an auxiliary core bus. The fourth winding exposes the
internal core branch after primary leakage; the two secondary windings preserve
opposite polarity. Configuration phase ratings determine the impedance base.
Triplex loads retain separate leg and line-to-line P/I/Z terms. These circuits
have native-to-OpenDSS import qualification on both pinned forks, including
IEEE8500 service parameters and an IR round trip. The internal core load must be
included when aggregating physical transformer losses.

Triplex line geometry imports as a full three-conductor impedance matrix with
neutral grounded at both endpoints. This is equivalent to the native grounded
neutral reduction and retains its reconstructed neutral current. Unequal
conductors, 50/60 Hz, NR/FBS, mixed loads and connected IEEE8500 service parameters
have native-to-OpenDSS qualification, including both-end powers and losses.
Direct triplex 2×2 matrices also import. GridLAB-D's reversed leg-2 voltage
convention requires negating the second matrix row to obtain physical terminal
voltages and currents. The resulting matrix can be nonreciprocal; import preserves
it and reports `READ.GLM.REDUCED_TRIPLEX`. Such input does not define a physical
neutral/ground-current model. OpenDSS output uses an exact source-and-line
equivalent, including an open auxiliary third port, when needed. Aggregate its
physical end ports for powers and losses; internal element losses alone are not
the original line's losses. Both forks and solvers have direct-matrix microcase
qualification through IR and DSS, including deliberate wrong-load checks.
Floating service neutrals, service switches and additional geometry models
remain unfinished and fail explicitly. Grounded services can participate in a
checked FBS forest with ordinary-phase ideal contacts; the private core bus is
contracted for topology validation. Native checks cover impedance and mixed
P/I/Z services, IEEE8500 cable parameters and direct hot matrices through edits
and repeated output. Every contact port is included in these checks.

Canonical GLM can now write grounded center-tapped services from their current
four-winding circuit and private impedance core load. Effective winding ratios,
leakage and core admittance set the native configuration; retained source
parameters do not override edits. The core bus must have no additional device
or external connection. Unequal effective leg ratios require another mapping.
Triplex power and impedance terms keep separate load objects. Current terms
are combined on the root triplex_load so native NR updates their voltage angle
every iteration; diagnostics report the grouped identities. Distinct geographic
points on grouped current terms fail instead of being merged silently.

Full three-conductor triplex matrices emit a native geometry derived from the
current coefficients, with every primitive entry checked before writing. This
preserves grounded-neutral currents for that geometry family; it does not fit
arbitrary edited matrices or recover the original construction. Direct
hot-conductor matrices instead emit with the inverse leg-2 row convention and
report that no physical neutral-current model is inferred. Line, configuration
and transformer coordinates use the current typed points. These component
profiles have separate complete IEEE8500 qualification above. Floating or
arbitrary neutral circuits and unequal service leg ratios remain unsupported.

Nonzero triplex `base_power_1`, `_2`, and `_12` initialize separate constant-power,
constant-current and constant-impedance terms, overriding explicit coefficients
on that connection. Import reproduces native power-fraction normalization and
signed power factors, with `READ.GLM.LOAD_NORMALIZED`. Zero base power leaves
explicit P/I/Z coefficients in effect.

A missing or zero overhead mutual spacing produces zero mutual impedance in the
pinned engines. Import preserves this behavior and reports it instead of
inventing a spacing. Capacitance geometry still requires its qualified positive
dimensions. Seasonal conductor/configuration ampacities are validated and
retained in source with `READ.GLM.SOURCE_ONLY`; projection into typed ampacity
limits remains unfinished. Full OpenDSS
static compatibility is not yet established.

Electrical parents are zero-length bus attachments. Qualified node/meter/load
chains flatten onto their root bus while retaining each load's own P/I/Z law
and geographic point. Canonical output attaches loads directly to that bus.
PNNL 5.3 NR and both FBS profiles are qualified for two- and three-level chains,
including phase subsets, reversed declaration order and intermediate demands.
Arras 4.3 NR rejects electrical parent chains deeper than one level: the pinned
engine can omit descendants or crash, so flattening would not preserve its
source behavior. Direct child loads remain supported. This native profile gap
is unresolved; parsing never silently turns omitted descendants into zero loads.

Loads support legacy A/B/C terms and explicit AB/BC/CA/AN/BN/CN power,
current and impedance terms. Terms add independently, including legacy and
explicit terms on the same connection. Explicit pairs map to two-terminal
typed loads; current terms follow the connection voltage angle. Canonical
output preserves each load's voltage base and can express a complete typed
three-channel delta load as explicit pairs. It reports the resulting component
identity split and any terminal orientation normalization. A load's traditional
`D` flag maps legacy A/B/C terms to AB/BC/CA respectively; its stated nominal
voltage remains phase-to-earth, so the pair voltage base is √3 times that value.
Real/reactive setters (`_real`, `_reac`) update the corresponding complex part
in source order, with native units. They work for legacy and explicit channels.
The `D` flag on node/meter/load objects does not create a neutral conductor or
change the source phasor reference. Incomplete typed delta channel layouts,
split-phase services and explicit line neutrals remain under implementation.

Ordinary-phase `switch` objects import their fixed status, banked or individual
phase states and native contact impedance. Finite closed contacts become exact
uncoupled line equivalents with unit normalization length and a diagnostic;
open and ideal closed contacts remain typed switches. A mixed state splits
into closed and open phase groups, each retaining the original object's point.
Banked initialization applies majority state, uses overall status to break a
two-phase tie, and honors an overall open status. Any change from the stated
phase states is reported; no controller or protection sequence is executed.

The solver setting affects impedance defaults. Both pinned profiles default to
FBS, whose unspecified contacts are ideal. NR uses the module's
`default_resistance` (default `1e-4` ohm); unspecified resistance/reactance become
`+default_resistance` and `-default_resistance`, while explicitly zero NR
components become positive `default_resistance`. Supported numeric global
overrides must be finite and positive. Scalar impedance aliases follow native
assignment order and unit interpretation. Canonical GLM emits finite contacts
as overhead-line equivalents and fixed open contacts as open switches.

Ideal closed contacts select FBS and emit explicit zero contact impedance.
Conducting links must form a forest with one source bus per component. The check includes grouped ideal regulators,
delta-grounded-wye banks and grounded service transformers, with their private
core circuits contracted. Links are oriented away from their sources, and
disjoint switch phases between the same buses are grouped into one native
object. Endpoint reversal and grouped identities are reported. Matching
component points survive grouping; conflicting points fail explicitly.
Fully open ties between already connected endpoints use unloaded child nodes
parented to their physical endpoints. These aliases preserve both terminal
voltages, zero currents and losses, and the switch point. They avoid native
rank cycles and outgoing-current contamination; reimport recovers the original
bus attachments. Other open links retain their island attachment. Closed
cycles, parallel contacts on the same phase, connected multiple source buses
and bus phases absent from the incoming link need additional equivalents. No small impedance replaces an ideal
constraint, and the input network is unchanged.

For noncommuting line impedance and capacitance matrices, the pinned engines
use a source-end current equation that differs from the physical pi-line law.
NR uses it for reporting, so NR import retains the physical circuit and warns
about the reporting discrepancy. FBS uses it during its solve: FBS import now
preserves the native equations as a conductor admittance with auxiliary current
variables and ideal external contacts, reporting `READ.GLM.LINE_EQUIVALENT`.
Line coordinates follow the shunt and contacts; configuration coordinates and
calculated coefficients remain on the retained linecode. OpenDSS output
preserves this nonreciprocal circuit. Eight analytic/native/IR/DSS cases cover
two- and three-phase examples, and IEEE13 FBS matches both pinned engines.
IEEE34 still has two loss comparisons just above the strict tolerance; IEEE123's
zero-voltage configuration has one undeclared-phase voltage discrepancy. Neither is
claimed as a complete raw match. Canonical GLM writing of these native FBS
auxiliary-node equivalents remains unsupported.

For physical pi-line networks, canonical output replaces native line capacitance with exact phase-pair and
earth-return impedance loads at each end. Conductive or unequal end shunts use
the same equivalent in either solver. End-shunt expansion requires symmetric
matrices; a nonreciprocal equivalent needs additional mapping and fails explicitly.

Generated shunts remain attached to their physical ends when a line reverses
for FBS. Line coordinates stay on the series link. Diagnostics name the
generated loads: physical line port currents, powers and losses include these
loads as well as the series link. Reimport preserves the equivalent circuit
as separate typed loads rather than reconstructing the original line identity.
Native `power_losses` also makes each phase's real loss positive before summing;
with mutual coupling, physical total loss must use signed powers at both ports.

Finite scalar lines with impedance magnitude between `1e-8` and `1e-5` ohm
can emit a current-variable equivalent in NR GLM and OpenDSS. This profile
requires matching single-conductor endpoint maps, no line end shunts and no
unresolved electrical extras. It preserves the exact finite impedance; it does
not replace the line with an ideal contact or add an impedance floor.

The generated auxiliary voltage represents current with a one-ohm scale.
Physical terminal currents include the generated endpoint shunts, and physical
loss is the sum of signed terminal powers. Internal resistor losses are not
the original line loss. Emission diagnostics identify the equivalent elements
and report omitted thermal limits and routes. Reimport keeps the explicit
circuit; coupled matrices and more extreme impedances retain their existing
projection and are not covered by this qualification.

Canonical NR output sets `default_maximum_voltage_error` to `1e-9` per unit
and lets each node derive its absolute convergence limit from nominal voltage.
This avoids an absolute nanovolt stopping threshold on large feeders. FBS keeps
its previously qualified absolute node setting. These are engine stopping
criteria; the independent electrical comparison budgets remain separate.
Zero-admittance shunts emit zero-current loads with their current component
points and a class-rebasing diagnostic. No nonzero capacitor rating is invented.

Output without ideal closed contacts selects NR. The pinned engines can return NaN results for
some valid circuits even with a successful process exit. One qualified
impedance case reproduces this with either a native switch or its line
equivalent; FBS solves the same circuit and matches the analytic solution.
Engine validation therefore checks finite voltages, currents and powers, and
reports these NR failures separately from successful electrical comparisons.

Standalone `substation` objects can supply fixed zero-, positive- and
negative-sequence voltages. The reader applies the native `reference_phase`
rotation and keeps the resulting phase voltages. Nonzero sequences require an
explicit ABC SWING bus and override phase-voltage declarations. With all
sequences zero, ordinary node initialization applies. Parented substations and
external transmission coupling remain unsupported; standalone reporting settings
are retained with a diagnostic.

Static `series_reactor` objects map to uncoupled line impedances with unit
normalization length. Scalar resistance/reactance aliases apply in source order.
Zero impedance uses an ideal contact in FBS; NR uses the pinned native fallback
`1 / (10000 + j10000)` ohm. Mixed ideal and finite phases remain separate typed
components with their source coordinates. Current ratings remain in source with
a diagnostic; typed rating projection and open reactor states remain unfinished.
Canonical GLM output uses the existing line, switch and fixed-source equivalents.

PNNL 5.3 `diesel_dg` in `CONSTANT_PQ` mode reads as three single-phase
constant-power generators, retaining unequal signed P/Q, the initialized
per-phase rating limit, and component coordinates. Scalar power fields override
the complex fields at initialization; the native `-1` sentinel leaves that
component unchanged. Missing or nonpositive `Rated_VA` uses the pinned engine's
500 kVA default. Positive `Rated_V` must match the parent's line-line nominal
voltage within 1%. An ordinary ABC parent and `module generators;` are required.
Dynamic modes and Arras's different diesel model remain unsupported.

OpenDSS emission of generators without retained voltage bounds supplies a
0..2 pu constant-power band and reports the substitution. Above the emitted
upper bound OpenDSS uses constant impedance. Generators parsed from OpenDSS
retain their explicit bounds or native 0.9..1.1 pu defaults. Generator rating
limits remain in IR; their OpenDSS mapping is unfinished and reports a loss.
Canonical GLM writes current fixed generator injections as signed
constant-power loads, preserving phase/phase-pair connections and component
points. Reimport retains their electrical law under load identities. Ratings,
optimization bounds and costs have no matching load fields and are diagnosed
as omitted. Generator electrical extras or voltage/current laws outside this
profile remain unsupported. This device qualification does not qualify the
complete IEEE9500 feeder.

Solar-fed `FOUR_QUADRANT` inverters in `CONSTANT_PF` mode read as fixed
per-phase inverter injections, including native efficiency and rating clipping.
The supported solar profile is `BASEEFFICIENT` with default orientation and
static climate temperature and direct irradiance. The reader evaluates its
thermal equation; the inverter's declared `P_Out` does not set dispatch in this
mode. Split-phase inverters connect across the two hot terminals. OpenDSS
emission derives their line-line voltage base from winding polarity and
conductor mappings; retained OpenDSS voltage bases still take precedence.
Component coordinates remain attached to the typed inverter records.

Both pinned forks are checked on ordinary and split-phase circuits, including
the IEEE9500 solar parameters. Arras requires a meter or triplex-meter parent.
An internal `LI_ION` battery on this inverter profile initializes with zero DC
input and therefore zero AC injection, even if `P_Out` requests charging. Import
preserves that idle electrical state and reports `READ.GLM.BATTERY_IDLE`; energy,
state of charge and inactive load-following settings remain source-only. Native
checks cover both solvers and forks. Other battery operating modes, weather files,
multipoint efficiency remain unfinished. Canonical GLM writes explicitly fixed
inverter P/Q bounds as signed constant-power loads on the current ordinary or
split-phase connection. Available power alone is not dispatch; missing or
nonfixed bounds, active profiles and unresolved voltage/current laws fail.
Points remain attached to the equivalent, while prime-mover, availability and
rating metadata losses are diagnosed.
Climate coordinates and thermal inputs remain source-only with diagnostics.

OpenDSS rated wye reactors with kV/kvar and explicit R or Rp map to the
existing shunt admittance. R=0 retains the rating-based reactance; R does not
select the explicit-X specification mode. The profile preserves resistance,
parallel damping and the snapshot-frequency admittance. Canonical output uses
the current typed matrix, including edits after reimport. Copied state,
competing specifications, curves and delta resistance remain unsupported in
this profile. Native tests cover thirty phase/frequency/impedance cases.

OpenDSS Transformer Open/Close commands preserve fixed conductor states for
one-, two- and three-phase circuits. Open ports move to internal zero-current
terminals while retaining editable winding parameters; ideal contacts preserve
closed connections. The equivalent includes the native external diagonal
stabilization. A whole-terminal command changes phase conductors, leaving the
neutral state unchanged. Two-phase delta windings retain their third hot
terminal. Native checks cover 84 cases through IR, canonical DSS and reimport,
including three-winding units. Aggregate losses must use the external ports.
Layout, XfmrCode or copy changes after terminal commands, and disabled units
with terminal commands, remain unresolved. Canonical GLM mapping of these
circuits remains unfinished. Enabled unconverted Fault objects block electrical
emission until their static admittance and switching state are represented.

OpenDSS Generator model 6 delegates its voltage/current law to an external
library. The three-phase delta `IndMach012a` fixed-slip profile reads into the
existing full shunt admittance, including positive- and negative-sequence
behavior. Canonical DSS derives its equivalent circuit from the current typed
matrix. Native checks qualify both public four-wire lagging/leading feeders,
including IR, canonical reimport and all original motor terminals. A separate
27-case native sweep covers voltage, slip, initialization order and typed
matrix edits. Explicit positive kV/kVA bases and named numeric userdata are
required; library reloads, successive edits and slip-limit setter order are
preserved. Variable slip, copied hidden state, other connections/user libraries
and unsupported parameters remain blocked by
`READINESS.DSS.GENERATOR_USER_MODEL_UNRESOLVED`. Retained same-format source
emission remains available. No new network type or IR schema is needed.

OpenDSS Storage voltage model 1 reads fixed idling, charging and discharging
power as signed `BoundedConstantPower` loads. The profile covers one-phase wye
and two-/three-phase wye or delta, including reactive-only states. It preserves
voltage bounds, current limits, setter order and end-of-edit state-of-charge
guards. Canonical DSS derives fixed equivalents from the current typed powers,
including edits that mix consuming and generating branches. Energy integration
and dispatch remain source-only. Inverter curves, P/Q clipping, copied inverter
state and one-phase delta remain unsupported and block electrical readiness.

The PNNL NR profile accepts future manual reliability events only when their
start date is strictly after the complete clock window, all references resolve,
and every declared phase reaches a fixed source. Connected `SWING_PQ` buses in
the grid-association profile remain PQ buses, as in native initialization. Island
promotion, active outages and protection execution remain unsupported. These
choices produce explicit static-state diagnostics. Per-phase link current
ratings are validated and retained in source; typed ampacity mapping is pending.

Both original CIMHub IEEE9500 balanced and unbalanced projects now parse through
IR and produce solvable OpenDSS circuits with their DER and fixed device states.
Both projects also produce canonical GLM from their current typed fixed
injections and passive networks. This is output availability, not full-feeder
qualification of canonical GLM. Both complete cases meet the documented
one-part-per-million feeder accuracy profile for all 84,501 original voltage,
current, power and loss measurements through import, IR and repeated DSS output.
Independent external-terminal current balance also passes. The tighter analytic
calibration comparisons remain separate and retain their discrepancies, including
native NR line-current reporting when impedance and shunt matrices do not commute.
Reimported disabled contacts retain inactive-state metadata; canonical DSS
reports their omission, with zero external currents and endpoint voltages still
checked. Physical terminal powers use endpoint voltages and boundary currents,
not internal equivalent-source powers. Fresh canonical GLM now solves both
complete cases on both pinned forks with the same feeder accuracy and physical
current-balance checks. An edit that introduces source zero-sequence voltage
exposes a native NR delta-grounded-wye primary-stamp discrepancy. NR input
containing these banks and canonical NR output therefore refuse nonzero
zero-sequence voltages at complete three-phase fixed sources. Balanced edits
remain supported, and the FBS reader keeps its separate mapping. This is an
explicit profile restriction, not a numerical correction or tolerance change. Broader format compatibility remains unfinished.

GridLAB-D object latitude and longitude map to the network's typed
`component_locations` table. Each point identifies its component table and exact
name, with optional latitude, longitude, datum and point origin. Missing axes
are distinct from zero; an absent datum stays unknown. This geography is
independent of legacy bus drawing positions and line routes. The current GLM
mapping covers root buses, parented loads, lines, fixed switch groups and used
line configurations.
Coordinates on a parented node/meter without a mapped device, unused equipment
or source-only instrumentation still require additional attachment support and
are refused explicitly.

Fresh and edited GLM emission uses current typed points. Declared link locations
remain distinct from the endpoint midpoints the engines calculate at startup;
neither establishes a line route or electrical length. GLM cannot declare a
datum or point origin, so writing those fields reports their loss without
transforming the numeric angles. Other exchange writers and the legacy
GeoLayer extraction report omitted component geography. Cross-format coordinate
mapping and dedicated binding accessors remain unfinished.

Networks without component geography keep their existing IR body. A network
with points uses the additive nested `"powerio.LocatedMulticonductorNetwork"`
record; the electrical network inside it retains the legacy layout. Older IR
readers reject this new record instead of silently losing locations. Rust
accessors borrow the typed table; edits copy shared network tables only on the
first write. IR preserves these points in calculation and collection modules
as well as standalone networks.

Neutral reduction and LinDist3Flow preparation validate point attachments on
entry and exit. A replacement line, shunt or generator keeps the original
device's point, including partial axes, datum and origin. A split line
configuration copies its point to each derived configuration. When a component
is removed, its complete point stays in the corresponding action's
`details.source_location`; it is no longer an attachment in the output network.
These actions are also retained in the network's transformation metadata for
IR storage. Point metadata never changes the transformation's electrical data.
When a later transformation replaces a stored audit, the previous record moves
to the flat `powerio_transform_history` array in network metadata. Each entry
has `metadata_key` and `record`; the established metadata keys still expose the
latest audits. Identical records are not archived again. The archive is bounded
at the module-history limit, and malformed or full archives cause an explicit
error before replacing a record. Returned reports describe only the current
call, while IR retains both current and archived records.

The [GridLAB-D oracle harness](https://github.com/eigenergy/powerio/tree/main/evals/gridlabd)
documents pinned engines, supported physics, canonical and project checks,
and remaining limitations.

## BMOPF schema

OpenDSS names are unique within a class. A capacitor and a reactor
can both be named `x` and map to the same BMOPF shunt table. PowerIO
keeps the first row as `x` and adds `__2`, `__3` or the next available
suffix to later rows. Generated wye-wye transformer coils yield to
explicit device names in either order. Each changed key produces
`EMIT.BMOPF.VALUE_SUBSTITUTED`. Original network names remain unchanged.

There is one BMOPF. PowerIO reads and writes the schema proposed in
[dsopt-schema#2](https://github.com/distribution-system-opt/dsopt-schema/pull/2),
subject to Task Force ratification. No PowerIO format token, option, or type
names a BMOPF version. Producer provenance records the proposal revision and
schema digest.

A document from an older BMOPF draft is read as BMOPF and reported once with
`READ.BMOPF.SCHEMA_LEGACY`; the older drafts include the `bmopf-report`
drafts and the early draft PowerIO 0.11 wrote. The reader accepts the older
layouts (tables and transformer fields under `extras`, the `tap` and `cost`
spellings, `v_min`/`v_max`, `vn_max`, the `extras.geojson` layer). A
`bmopf-json` emission preserves an unchanged source byte for byte only when
that source states the current schema; an older document is written in the
current schema:

```sh
powerio convert legacy.json --to bmopf-json -o feeder.json
```

`bmopf-json` is the one BMOPF format string; a `bmopf-json@<version>` string
is refused. It works with Rust `powerio::emit`, Python `powerio.emit`, C
`pio_emit`, Julia `emit` and the PowerIO MCP emission tool. Rust also exposes
`BmopfEmitOptions` for the distribution writer.

Output uses the declared tables and preserves winding ratings, taps, neutral
impedances and current-limit data.

Unequal bus phase bounds remain individual values through parsing, PowerIO IR,
and explicit BMOPF output. Uniform values use `v_min`/`v_max`; unequal values
use `v_min_phase`/`v_max_phase` in the typed Rust model. A present scalar takes
precedence over the corresponding vector. In the document the phase to ground
bound is `vpg_min`/`vpg_max`, and the schema rejects the older spelling
`v_min`/`v_max`; the neutral to ground cap is `vng_max`, `vn_max` in older
drafts. Output writes `vpg_*` and `vng_max`; the reader takes either
spelling, and a current document that uses an old name gets one
`READ.BMOPF.SCHEMA_LEGACY`. PMD voltage arrays instead follow terminal order
and use engineering voltage units.

The schema also declares geometry: `bus.*.geo` (GeoJSON Point), `line.*.geo`
(GeoJSON LineString) and `meta.crs`, and a `geo` on every other located
element. Output writes bus locations and line routes there, and component
locations as the `geo` Point of the element they attach to. The `extras.geojson` FeatureCollection PowerIO 0.11 wrote still
reads. See
[Geo and display](geo-and-display.md#bmopf-geometry-and-schema-validity).

The C and Julia bus views expose unequal limits as
`phase_to_ground_voltage_min_v` and `phase_to_ground_voltage_max_v`, while
`voltage_min_v` and `voltage_max_v` represent uniform bounds. C spans borrow
from the network's owner and remain valid for the lifetime of that handle.

Parsing, structural schema validity, semantic consistency and computational
support are separate checks. Contradictory versions, invalid dimensions,
unknown electrical references and inconsistent bounds produce error diagnostics.
The native multiconductor admittance builder supports ideal two-winding WYE
transformers with grounded or explicitly floating neutral terminals. Each
phase constrains `(Vp - Vpn) = ratio * (Vs - Vsn)`; the transpose supplies
both phase and neutral currents to nodal balance. Fixed taps enter the ratio.
A one-terminal single-phase winding keeps its implicit-ground meaning;
otherwise the final terminal is the neutral, and only an explicit ground or
closed grounding switch grounds it. The builder rejects leakage, other winding
connections, winding-neutral impedance parameters requiring an additional
circuit, core shunts and tap-control decisions. Malformed winding maps and
invalid ratios fail instead of producing an incomplete matrix.

The BMOPF proposal schema is pinned to
[`6796394`](https://github.com/distribution-system-opt/dsopt-schema/commit/6796394f6a4326b61c7fcf5ab5c0d55181b67d25),
with SHA-256 `9c9217afe0a62af77506f7d6ce6e0726d03f338f164a1621a7631cb03c638bdc`,
the revision that reconciled the proposal with the Task Force's schema
(`vpg_*` bounds, typed geometry, one identifier) and applied the Task Force
review answers (`vng_max`, geometry for every located element), the review
fixes, and the identity and consistency changes. The pin moves to the release
tag the schema's `$id` names once the Task Force ratifies the proposal.
Output states only `meta.schema_version`, which the schema requires as the
document's one version identifier, and no
`meta.$schema`: a URL per release made every patch release reject every
earlier document, and consumers had to allow-list producer archive URLs
([BMOPFTools #487](https://github.com/frederikgeth/BMOPFTools.jl/issues/487)).
Output records the schema's `$id`, the proposal commit, the schema digest, and the retrieval permalink of the exact
bytes under `meta.provenance.powerio_bmopf`.
Existing provenance is preserved; a name collision uses a numbered producer
entry. Reading the PowerIO archive URLs that 0.11 stamped, the dsopt-schema
commit permalinks, and the version-directory identifiers remains supported
without fetching remote data.

The schema ships in the Rust crate at `schemas/bmopf/bmopf.schema.json`, in
the Python package at `powerio/schemas/bmopf/`, and in each C/Julia library
archive at `schemas/bmopf/`. The manifest records the exact bytes and upstream
review references. Older drafts' schemas are not shipped. Python can read them with `importlib.resources.files("powerio")`.
Upstream review changes do not alter an installed release's schema. A new
schema interpretation requires a reviewed PowerIO release; a PowerIO release
does not establish Task Force acceptance.

### Energy prices

BMOPF uses `energy_cost_rate` in $/kWh. Generator entries follow phase
order, as do voltage-source entries. Neutral terminals have no price entry. PowerIO retains source prices in `VoltageSource.energy_cost_rate` and
in PowerIO IR. C and Julia expose `energy_cost_rate_per_kwh`; Python's
voltage-source records expose `energy_cost_rate`.

The reader also accepts the deprecated per-phase `cost` spelling; output
always writes `energy_cost_rate`. PowerIO stores the coefficients; the
selected solver determines whether and how they enter its objective.

## LinDist3Flow bindings

Python and Julia expose `LinDist3FlowOpfInstance` and `LinDist3FlowOpfSolution`
as typed module values. Rust and Python also expose the distinct fixed-dispatch
`LinDist3FlowPfInstance` and `LinDist3FlowPfSolution` types.
`to_lindist3flow_opf_instance` constructs an instance
from a supported phase-only network or multiconductor AC OPF instance.
`instance.metadata` supplies the node and conductor axes, roots, and fixed
reference voltages. It also reports whether the retained conductor graph is
meshed. Line powers follow the reported parent-to-child direction.
Python positions are zero based; Julia positions are one based.

Cycles and parallel lines remain in the LinDist3Flow equations. PowerIO emits
`BUILD.LINDIST3FLOW.MESH_APPROXIMATION` for such an instance because it does
not add angle recovery, loop-consistency equations, circulating-flow
regularisation, or automatic radialisation. Mesh feasibility therefore means
feasibility of this declared linear approximation, not AC feasibility or a
unique physical allocation of branch flows.

`LinDist3FlowBuildOptions::unsupported` selects the component-preparation
policy. `Reject` keeps the strict boundary. `Lower` applies audited static
neutral, switch, line-shunt and capacitor transformations. `Approximate` also
linearizes supported load models and maps IBRs to static generators while
freezing named controls. Bounded ZIP, exponential and constant-power laws can
be projected only when nominal voltage lies strictly inside a smooth law
region, above dropout and below any current-limiting transition. The action
retains the original `source_voltage_model` and its bounds; strict preparation
keeps the complete piecewise law. The source network is not mutated.
`Permissive` can additionally omit retained untyped
records. `instance.source_network()` remains the caller's input,
`instance.network()` is the prepared calculation network, and
`instance.preparation()` records every action. The serialized instance stores
the source network and reconstructs the preparation report on read.

Solutions expose their instance, termination, objective, and named primal
columns: `terminal_voltage_magnitude_squared`, `line_active_power`,
`line_reactive_power`, `generator_active_power`, `generator_reactive_power`,
`source_active_power`, and `source_reactive_power`. Voltage values use squared
volts and power values use watts or vars. Node and line columns follow the
metadata axes; generator and source columns follow network table order, then
channel order. Each returned column is an independent copy.

`to_lindist3flow_pf_instance` requires finite prescribed generator/IBR P/Q
(or equal lower and upper bounds), clears the objective, and removes conductor
limits from the conic constraint set. After a converged solve,
`evaluate_lindist3flow_pf_limits` reports retained line apparent-power and
both-end current ratings in VA or A, including loading ratios and overload
flags. These checks explicitly state `constraint_enforced = false`.
Transformer/regulator lowering and their thermal checks remain unsupported;
the preparation report records any selected omission rather than presenting
an incomplete report as comprehensive.

The C ABI adds `pio_value_lindist3flow_opf_instance`,
`pio_value_lindist3flow_opf_solution`, and
`pio_module_to_lindist3flow_opf_instance`. The generic calculation accessors
read the instance, network, objective, constraints, termination, and solution
columns. `pio_lindist3flow_opf_instance_node_at` and
`pio_lindist3flow_opf_instance_conductor_at` return borrowed typed axis views.
Their strings stay valid while the instance handle remains alive.
Sparse conic preparation and solver adapters remain Rust APIs.
The fixed-dispatch types add no C ABI symbols; they remain available through
Rust, Python, and PowerIO IR until a future C ABI revision can add a
fixed symbol set deliberately.

PowerIO 0.11.1 added the OPF pair to PowerIO IR, and 0.11.4 added the
fixed-dispatch pair. Readers without those structural types
reject them, while existing network and calculation records keep their
representation.

## Solver adapters, including Tellegen

A solver adapter can retain PowerIO's typed module throughout parsing,
projection, calculation, and result storage:

1. Parse a `MulticonductorNetwork` module and apply explicit neutral Kron
   projection when needed. Keep the projection report and reject unsupported
   equipment through the instance constructor's diagnostics.
2. Construct `LinDist3FlowOpfInstance` and call
   `powerio_matrix::build_lindist3flow_standard_form(instance.value())`.
   The result supplies CSC matrices `p` and `a`, vectors `q` and `b`, and
   ordered zero, nonnegative, and second-order cone blocks for
   `min 1/2 x' P x + q' x` subject to `A x + s = b`, `s in K`.
3. Map those blocks to the selected conic solver. Keep `row_origins`,
   `canonical.variables`, and the instance's node and conductor identities
   for diagnostics and result display. Default solver coordinates use a
   1 MVA per-unit base; the explicit options also support SI coordinates.
4. Decode the primal vector with `lindist3flow_values_from_standard_primal`,
   then construct `LinDist3FlowOpfSolution` with the retained instance,
   termination, decoded values, and objective. Store the result in a module
   and call `powerio::serialize` for IR 2 output.

For fixed dispatch, use `build_lindist3flow_pf_standard_form`, decode with
`lindist3flow_pf_values_from_standard_primal`, and construct a
`LinDist3FlowPfSolution`. Its constructor evaluates retained ratings after a
converged result; `evaluate_lindist3flow_pf_limits` exposes the same report for
preview. The compiled objective is identically zero; line thermal cones are
intentionally omitted.

Tellegen can reuse this Rust boundary for native and WebAssembly adapters.
The remaining consumer work is solver dispatch, capability checks, and
presentation of the supported distribution results. Parsing, neutral
projection, electrical coefficients, physical axes, and primal scaling stay
in PowerIO. The LinDist3Flow OPF types require PowerIO 0.11.1 and the
fixed-dispatch types 0.11.4; existing saved IR 2 networks require no format
migration.
