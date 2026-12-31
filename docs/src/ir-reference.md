# PowerIO IR reference

This page lists every structural value type in the PowerIO IR, field by
field: each field's type, unit, and sign convention, the invariant the
deserializer or the constructors enforce, and what a reader uses when the
field is absent. The generated schema at `docs/schema/pio-ir/0.12.10/schema.json`
is the machine form of the same definitions. To keep the two from drifting
apart, `powerio/tests/ir_reference.rs` reads this page and checks in both
directions that each table lists the same fields the schema defines for its
definition.

## Reading the tables

Each field table sits under a line that begins with the words "Schema
definition" and gives, in backticks, the `$defs` entries of the schema the
table documents; that line is how the test pairs a table with its
definitions. The columns are:

- **field**: the JSON member name in `value.data` (or in the nested record).
- **type**: `float` is a JSON number or one of the strings `"Infinity"`,
  `"-Infinity"`, and `"NaN"`; `null` is refused at a float position.
  `float or null` is a float the source may leave unstated. `id` is a bus
  identifier: a nonnegative integer, the source's own bus number. `matrix`
  is an array of equal length float arrays. `token` is one of the listed
  strings.
- **unit**: the physical unit. `p.u.` is per unit on the network's
  `base_mva` and the bus `base_kv` unless the row says otherwise.
- **sign**: the direction a positive value means; blank when the quantity is
  unsigned or the sign carries no convention.
- **invariant**: what the deserializer refuses or the constructors hold.
- **if absent**: `required` when the serializer always writes the field and
  the deserializer refuses a document without it; otherwise the value a
  reader takes when the member is missing.

`uid` on an element row is the stable component identity that operating
points, solutions, and updates refer to. When the source gives none, `parse`
and `serialize` assign `{table}:{row}`, so a document PowerIO writes has one
wherever a table below says "assigned at serialization". `extras` on an
element is the map of source fields the typed model has no slot for, keyed
by the source's own field names; the member is required in the document but
may be empty.

## Structural type names

`value.type` is one of these names, and `value.data` has the shape of the
schema definition beside it.

| structural type | schema definition |
|---|---|
| `powerio.BalancedNetwork` | `BalancedNetwork` |
| `powerio.MulticonductorNetwork` | `MulticonductorNetwork` |
| `powerio.GeoLayer` | `GeoLayer` |
| `powerio.ContingencySet` | `ContingencySet` |
| `powerio.SubsystemSet` | `SubsystemSet` |
| `powerio.MonitoredSet` | `MonitoredSet` |
| `powerio.OperatingPoint<powerio.BalancedNetwork>` | `StoredOperatingPoint` |
| `powerio.OperatingPoint<powerio.MulticonductorNetwork>` | `StoredOperatingPoint2` |
| `powerio.TimeSeries<powerio.BalancedNetwork>` | `StoredTimeSeries` |
| `powerio.TimeSeries<powerio.MulticonductorNetwork>` | `StoredTimeSeries2` |
| `powerio.TimeSeries<powerio.OperatingPoint<powerio.BalancedNetwork>>` | `StoredOperatingPointTimeSeries` |
| `powerio.TimeSeries<powerio.OperatingPoint<powerio.MulticonductorNetwork>>` | `StoredOperatingPointTimeSeries2` |
| `powerio.ScenarioSet<powerio.BalancedNetwork>` | `StoredScenarioSet` |
| `powerio.ScenarioSet<powerio.MulticonductorNetwork>` | `StoredScenarioSet2` |
| `powerio.ScenarioSet<powerio.OperatingPoint<powerio.BalancedNetwork>>` | `StoredOperatingPointScenarioSet` |
| `powerio.ScenarioSet<powerio.OperatingPoint<powerio.MulticonductorNetwork>>` | `StoredOperatingPointScenarioSet2` |
| `powerio.ScenarioSet<powerio.TimeSeries<powerio.BalancedNetwork>>` | `StoredScenarioSet3` |
| `powerio.ScenarioSet<powerio.TimeSeries<powerio.MulticonductorNetwork>>` | `StoredScenarioSet4` |
| `powerio.ScenarioSet<powerio.TimeSeries<powerio.OperatingPoint<powerio.BalancedNetwork>>>` | `StoredScenarioSet5` |
| `powerio.ScenarioSet<powerio.TimeSeries<powerio.OperatingPoint<powerio.MulticonductorNetwork>>>` | `StoredScenarioSet6` |
| `powerio.DcPfInstance` | `DcPfInstance` |
| `powerio.AcPfInstance` | `AcPfInstance` |
| `powerio.DcOpfInstance` | `DcOpfInstance` |
| `powerio.AcOpfInstance` | `AcOpfInstance` |
| `powerio.AcOtsInstance` | `AcOtsInstance` |
| `powerio.McAcPfInstance` | `McAcPfInstance` |
| `powerio.McAcOpfInstance` | `McAcOpfInstance` |
| `powerio.McSequentialSimulation` | `McSequentialSimulation` |
| `powerio.LinDist3FlowPfInstance` | `LinDist3FlowPfInstance` |
| `powerio.LinDist3FlowOpfInstance` | `LinDist3FlowOpfInstance` |
| `powerio.AcScucInstance` | `AcScucInstance` |
| `powerio.DcPfSolution` | `DcPfSolution` |
| `powerio.AcPfSolution` | `AcPfSolution` |
| `powerio.DcOpfSolution` | `DcOpfSolution` |
| `powerio.AcOpfSolution` | `AcOpfSolution` |
| `powerio.AcOtsSolution` | `AcOtsSolution` |
| `powerio.SocwrOpfSolution` | `SocwrOpfSolution` |
| `powerio.McAcPfSolution` | `McAcPfSolution` |
| `powerio.McAcOpfSolution` | `McAcOpfSolution` |
| `powerio.LinDist3FlowPfSolution` | `LinDist3FlowPfSolution` |
| `powerio.LinDist3FlowOpfSolution` | `LinDist3FlowOpfSolution` |
| `powerio.AcScucSolution` | `AcScucSolution` |

## powerio.BalancedNetwork

The positive sequence transmission model, in the units MATPOWER uses: powers
in MW and MVAr, voltage magnitudes in per unit, angles in degrees, and
impedances in per unit on `base_mva`. Bus identifiers are the source's own.

A network with declared AC/DC equipment wraps this body and the equipment in a
`"powerio.BalancedAcDcNetwork"` record at every nesting depth.

Schema definition: `AcDcNetworkWire`.

| field | type | unit | sign | invariant | if absent |
|---|---|---|---|---|---|
| `type` | token | | | `"powerio.BalancedAcDcNetwork"` | error |
| `value` | object | | | contains the ordinary network body and the validated DC equipment | error |

Schema definitions: `BalancedNetwork/anyOf/0`, `BalancedNetworkBody`.

| field | type | unit | sign | invariant | if absent |
|---|---|---|---|---|---|
| `name` | string | | | | required |
| `base_mva` | float | MVA | | finite and positive | required |
| `base_frequency` | float | Hz | | positive | 60 |
| `source_format` | token | | | one of the format tokens (`matpower`, `matpower-acdc`, `psse`, `psse-rawx`, `powermodels-json`, `egret-json`, `powerworld`, `powerworld-pwb`, `pslf`, `pandapower-json`, `pypsa-csv`, `gridfm`, `goc3-json`, `surge-json`, `opfdata-json`, `xiidm`, `jiidm`, `cgmes`, `ucte`, `ieee-cdf`, `sincal`, `in-memory`, `normalized`) | required |
| `buses` | array of `Bus` | | | `id` unique | required |
| `loads` | array of `Load` | | | `bus` names a bus | required |
| `shunts` | array of `Shunt` | | | `bus` names a bus | required |
| `branches` | array of `Branch` | | | `from` and `to` name buses | required |
| `generators` | array of `Generator` | | | `bus` names a bus | required |
| `storage` | array of `Storage` | | | `bus` names a bus | required |
| `hvdc` | array of `Hvdc` | | | `from` and `to` name buses | required |
| `switches` | array of `Switch` | | | `from` and `to` name buses | `[]` |
| `transformers_3w` | array of `Transformer3W` | | | every winding `bus` names a bus | `[]` |
| `static_var_compensators` | array of `StaticVarCompensator` | | | `bus` names a bus | `[]` |
| `areas` | array of `Area` | | | `number` unique | `[]` |
| `solver` | `SolverParams` or null | | | | null |
| `case_metadata` | `CaseMetadata` | | | | every member null |
| `geo` | `GeoMeta` or null | | | | null |
| `detailed_connectivity` | `DetailedConnectivity` or null | | | | null |
| `generated_uids` | array of string | | | subset of component `uid` values; identifies identities PowerIO assigned because the source stated none | `[]` |

### Bus

Schema definition: `Bus`.

| field | type | unit | sign | invariant | if absent |
|---|---|---|---|---|---|
| `id` | id | | | unique within `buses` | required |
| `kind` | token `PQ`, `PV`, `REF`, `ISOLATED` | | | MATPOWER type codes 1, 2, 3, 4 | required |
| `vm` | float | p.u. | | | required |
| `va` | float | degrees | | | required |
| `base_kv` | float | kV | | nonnegative; 0 when the source states none | required |
| `vmax` | float | p.u. | | `vmin <= vmax`; `Infinity` for no bound | required |
| `vmin` | float | p.u. | | | required |
| `evhi` | float or null | p.u. | | emergency band, stated only when it differs from `vmax` | null (equals `vmax`) |
| `evlo` | float or null | p.u. | | stated only when it differs from `vmin` | null (equals `vmin`) |
| `area` | integer | | | | required |
| `zone` | integer | | | | required |
| `name` | string or null | | | | null |
| `uid` | string or null | | | unique within `buses` | assigned at serialization |
| `location` | `Location` or null | network coordinate space | | | null |
| `extras` | object | | | | required |

### Load

Schema definition: `Load`.

| field | type | unit | sign | invariant | if absent |
|---|---|---|---|---|---|
| `bus` | id | | | names a bus | required |
| `p` | float | MW | positive is consumption | | required |
| `q` | float | MVAr | positive is inductive consumption | | required |
| `in_service` | boolean | | | | required |
| `voltage_model` | `LoadVoltageModel` or null | | | | null (constant power) |
| `uid` | string or null | | | unique within `loads` | assigned at serialization |
| `extras` | object | | | | required |

`LoadVoltageModel` is tagged by `kind`. `constant_power` has no further
member. `zip` has `p_constant_power`, `p_constant_current`,
`p_constant_impedance` (MW, summing to `p`) and `q_constant_power`,
`q_constant_current`, `q_constant_impedance` (MVAr, summing to `q`), plus an
optional `v_nom` (kV), an optional source `load_type` code, and an optional
`scaling` factor. `exponential` has `gamma_p`, `gamma_q`, and `v_nom`, with
`P = p (V / v_nom)^gamma_p` and `Q = q (V / v_nom)^gamma_q`.

### Shunt

Schema definition: `Shunt`.

| field | type | unit | sign | invariant | if absent |
|---|---|---|---|---|---|
| `bus` | id | | | names a bus | required |
| `g` | float | MW at V = 1 p.u. | positive is consumption | | required |
| `b` | float | MVAr at V = 1 p.u. | positive is capacitive injection | the initial value of a switched shunt | required |
| `in_service` | boolean | | | | required |
| `section_count` | integer or null | | | | null (unset) |
| `control` | `SwitchedShuntControl` or null | | | | null (fixed shunt) |
| `uid` | string or null | | | unique within `shunts` | assigned at serialization |
| `extras` | object | | | | required |

Schema definition: `SwitchedShuntControl`.

| field | type | unit | sign | invariant | if absent |
|---|---|---|---|---|---|
| `mode` | token `locked`, `continuous`, `discrete` | | | PSS/E `MODSW` 0, 2, and 1 or 3 to 6 | required |
| `vhigh` | float | p.u. | | `vlow <= vhigh` | required |
| `vlow` | float | p.u. | | | required |
| `control_bus` | id or null | | | names a bus | null (the shunt's own bus) |
| `regulating_terminal` | `TerminalReference` or null | | | | null |
| `rmpct` | float | percent | | | required |
| `blocks` | array of `ShuntBlock` | | | | required |

Schema definition: `ShuntBlock`.

| field | type | unit | sign | invariant | if absent |
|---|---|---|---|---|---|
| `steps` | integer | | | | required |
| `g` | float | MW at V = 1 p.u. per step | positive is consumption | | required |
| `b` | float | MVAr at V = 1 p.u. per step | positive is capacitive injection | | required |

### Branch

Ratings use zero for a zero bound and `"Infinity"` for no bound in 0.12 JSON,
using the same nonfinite spelling as other numeric fields. The reader converts
zero ratings in 0.11 documents (integer version `2`) to infinity; it does not
reinterpret zero in a 0.12 document. This also applies to winding and named
ratings. The record shapes stay unchanged.

Schema definition: `Branch`.

| field | type | unit | sign | invariant | if absent |
|---|---|---|---|---|---|
| `from` | id | | | names a bus | required |
| `to` | id | | | names a bus | required |
| `r` | float | p.u. | | | required |
| `x` | float | p.u. | | `r` and `x` not both zero when a matrix is built | required |
| `b` | float | p.u. | positive is capacitive | total line charging; half at each end unless `charging` is present | required |
| `charging` | `BranchCharging` or null | | | canonical per terminal admittance when present | null (derive from `b`) |
| `rate_a` | float | MVA | | 0 is a zero bound; +Inf is unbounded | required |
| `rate_b` | float | MVA | | 0 is a zero bound; +Inf is unbounded | required |
| `rate_c` | float | MVA | | 0 is a zero bound; +Inf is unbounded | required |
| `rating_sets` | array of `BranchRatingSet` | | | | `[]` |
| `current_ratings` | `BranchCurrentRatings` or null | | | | null |
| `tap` | float | ratio at the from side | | 0 means 1 (a line); otherwise positive | required |
| `shift` | float | degrees | positive means the from side voltage leads the to side | | required |
| `in_service` | boolean | | | | required |
| `angmin` | float | degrees | | `angmin <= angmax`; -360 and 360 mean unconstrained | required |
| `angmax` | float | degrees | | | required |
| `control` | `TransformerControl` or null | | | | null (a line or a fixed ratio transformer) |
| `solution` | `BranchSolution` or null | | | | null |
| `name` | string or null | | | | null |
| `uid` | string or null | | | unique within `branches` | assigned at serialization |
| `route` | array of `Location` or null | network coordinate space | | | null |
| `extras` | object | | | | required |

A transformer's impedance correction table rides in `extras`.
`impedance_correction` holds `{table, variable, points}`. `variable` is
`ratio` or `angle` (degrees), and each point is `{value, factor_re,
factor_im}`, the complex factor that multiplies the nominal series impedance
at that ratio or angle. A three winding transformer keeps three such entries,
one per winding or `null`, and its factor scales that winding's star
impedance. With `psse_zcod = 1`, entries 0/1/2 instead scale Z12/Z23/Z31,
using the sole winding whose control mode is not fixed (regulation may be
disabled). Ratio coordinates on a branch are in its effective t1/t2 tap
units; three-winding ratio coordinates are bus-base per-unit winding taps. `impedance_correction_nominal` holds the nominal impedance once
`apply_impedance_correction` has scaled it: `[r, x]` on a branch and the three
pairwise `[r, x]` on a three winding transformer. `impedance_correction_applied`
holds the corrected impedance that call wrote, in the same layout; a present
impedance that differs from it was edited afterward and is the nominal value
from then on.

Schema definition: `BranchCharging`.

| field | type | unit | sign | invariant | if absent |
|---|---|---|---|---|---|
| `g_fr` | float | p.u. | | | required |
| `b_fr` | float | p.u. | positive is capacitive | | required |
| `g_to` | float | p.u. | | | required |
| `b_to` | float | p.u. | positive is capacitive | | required |

Schema definition: `BranchRatingSet`.

| field | type | unit | sign | invariant | if absent |
|---|---|---|---|---|---|
| `name` | string | | | | required |
| `rate_mva` | float | MVA | | 0 is a zero bound; +Inf is unbounded | required |

Branch, storage and switch current ratings keep their
[source units](format-fidelity.md#conventions). For example, IIDM uses
amperes. A PowerModels current can instead be per unit or the equivalent
MVA at nominal voltage. These fields are independent of thermal MVA limits.

Schema definition: `BranchCurrentRatings`.

| field | type | unit | sign | invariant | if absent |
|---|---|---|---|---|---|
| `c_rating_a` | float | source units | | | required |
| `c_rating_b` | float | source units | | | required |
| `c_rating_c` | float | source units | | | required |

Schema definition: `BranchSolution`.

| field | type | unit | sign | invariant | if absent |
|---|---|---|---|---|---|
| `pf` | float | MW | positive flows into the branch at the from terminal | | required |
| `qf` | float | MVAr | positive flows into the branch at the from terminal | | required |
| `pt` | float | MW | positive flows into the branch at the to terminal | | required |
| `qt` | float | MVAr | positive flows into the branch at the to terminal | | required |

Schema definition: `TransformerControl`.

| field | type | unit | sign | invariant | if absent |
|---|---|---|---|---|---|
| `mode` | token `fixed`, `voltage`, `reactive_flow`, `active_flow`, `dc_line_quantity`, `asymmetric_active_flow` | | | PSS/E `COD` magnitude 0 through 5 | required |
| `enabled` | boolean | | | automatic adjustment on; the sign of PSS/E `COD` | required |
| `controlled_bus` | id or null | | | names a bus | null |
| `controlled_bus_on_winding_side` | boolean | | | | false |
| `regulating_terminal` | `TerminalReference` or null | | | | null |
| `band_min` | float | p.u. voltage, MVAr, or MW as `mode` selects | | `band_min <= band_max` | required |
| `band_max` | float | as `band_min` | | | required |
| `tap_min` | float | ratio, or degrees for phase control | | `tap_min <= tap_max` | required |
| `tap_max` | float | as `tap_min` | | | required |
| `ntp` | integer | | | number of tap positions | required |
| `mva_base` | float | MVA | | | required |
| `winding_connection_angle` | float or null | degrees | | asymmetric active power flow control only | null |

### Generator

Schema definition: `Generator`.

| field | type | unit | sign | invariant | if absent |
|---|---|---|---|---|---|
| `bus` | id | | | names a bus | required |
| `pg` | float | MW | positive is generation | | required |
| `qg` | float | MVAr | positive is generation | | required |
| `qmax` | float | MVAr | | `qmin <= qmax`; `Infinity` and `-Infinity` mean unbounded | required |
| `qmin` | float | MVAr | | | required |
| `vg` | float | p.u. | | | required |
| `mbase` | float | MVA | | positive when stated | required |
| `pmax` | float | MW | | `pmin <= pmax` | required |
| `pmin` | float | MW | | | required |
| `in_service` | boolean | | | | required |
| `cost` | `GenCost` or null | | | | null (no cost curve) |
| `caps` | map of string to float | MW, MVAr, MW per minute, or a fraction per key | | keys among `pc1`, `pc2`, `qc1min`, `qc1max`, `qc2min`, `qc2max`, `ramp_agc`, `ramp_10`, `ramp_30`, `ramp_q`, `apf`, the MATPOWER columns past `PMIN` | `{}` |
| `energy_source` | token `hydro`, `nuclear`, `wind`, `thermal`, `solar`, `other` | | | | `other` |
| `voltage_regulation_on` | boolean | | | | true |
| `regulated_bus` | id or null | | | names a bus | null (the generator's own bus) |
| `regulating_terminal` | `TerminalReference` or null | | | | null |
| `active_power_control` | `ActivePowerControl` or null | | | | null |
| `uid` | string or null | | | unique within `generators` | assigned at serialization |

Schema definition: `GenCost`.

| field | type | unit | sign | invariant | if absent |
|---|---|---|---|---|---|
| `model` | integer | | | 1 is piecewise linear, 2 is polynomial | required |
| `startup` | float | currency | | | required |
| `shutdown` | float | currency | | | required |
| `ncost` | integer | | | polynomial: `coeffs.len() == ncost`; piecewise: `coeffs.len() == 2 * ncost` | required |
| `coeffs` | array of float | polynomial: currency per MW^k per hour, highest order first; piecewise: alternating MW and currency per hour breakpoints | | | required |

Schema definition: `ActivePowerControl`.

| field | type | unit | sign | invariant | if absent |
|---|---|---|---|---|---|
| `participate` | boolean | | | | required |
| `droop_percent` | float or null | percent | | | null |
| `participation_factor` | float or null | | | | null |
| `minimum_target_active_power_mw` | float or null | MW | | | null |
| `maximum_target_active_power_mw` | float or null | MW | | | null |

### Storage

The PowerModels `storage` model.

Schema definition: `Storage`.

| field | type | unit | sign | invariant | if absent |
|---|---|---|---|---|---|
| `bus` | id | | | names a bus | required |
| `ps` | float | MW | positive is withdrawn from the network (charging) | | required |
| `qs` | float | MVAr | positive is withdrawn from the network | | required |
| `energy` | float | MWh | | `0 <= energy <= energy_rating` | required |
| `energy_rating` | float | MWh | | | required |
| `charge_rating` | float | MW | | | required |
| `discharge_rating` | float | MW | | | required |
| `charge_efficiency` | float | fraction | | in `[0, 1]` | required |
| `discharge_efficiency` | float | fraction | | in `[0, 1]` | required |
| `thermal_rating` | float | MVA | | | required |
| `current_rating` | float or null | source units | | | null |
| `qmin` | float | MVAr | | `qmin <= qmax` | required |
| `qmax` | float | MVAr | | | required |
| `r` | float | p.u. | | | required |
| `x` | float | p.u. | | | required |
| `p_loss` | float | MW | | standby loss | required |
| `q_loss` | float | MVAr | | standby loss | required |
| `in_service` | boolean | | | | required |
| `active_power_control` | `ActivePowerControl` or null | | | | null |
| `uid` | string or null | | | unique within `storage` | assigned at serialization |
| `extras` | object | | | | required |

### Hvdc

A two terminal HVDC line in the MATPOWER `dcline` convention, whatever the
source format. The stored `pf`, `pt`, `qf`, and `qt` keep these signs
throughout 0.11.x: `pf` is positive from the from bus into the line, and
`pt`, `qf`, and `qt` are positive from the line into their bus. The
calculations read them through the bus-to-device terminal view
(`Hvdc::calc_bus_to_device_powers` in Rust), positive from each AC bus into
the HVDC system: `p_from = pf`, `q_from = -qf`, `p_to = -pt`, `q_to = -qt`,
with `p_from + p_to` the active power lost. A balanced calculation carries an
in service line whose two terminal buses are energized as fixed bus
injections, the negatives of its terminal powers: `-pf` and `+qf` at the from
bus, `+pt` and `+qt` at the to bus.

Schema definition: `Hvdc`.

| field | type | unit | sign | invariant | if absent |
|---|---|---|---|---|---|
| `from` | id | | | names a bus | required |
| `to` | id | | | names a bus | required |
| `in_service` | boolean | | | | required |
| `pf` | float | MW | positive flows from the from bus to the to bus, measured at the from end | | required |
| `pt` | float | MW | positive flows from the from bus to the to bus, measured at the to end | | required |
| `qf` | float | MVAr | positive is injected into the from bus | | required |
| `qt` | float | MVAr | positive is injected into the to bus | | required |
| `vf` | float | p.u. | | voltage setpoint at the from bus | required |
| `vt` | float | p.u. | | voltage setpoint at the to bus | required |
| `pmin` | float | MW | | bounds on `pf`; `pmin <= pmax` | required |
| `pmax` | float | MW | | | required |
| `qminf` | float | MVAr | | bounds on `qf` | required |
| `qmaxf` | float | MVAr | | | required |
| `qmint` | float | MVAr | | bounds on `qt` | required |
| `qmaxt` | float | MVAr | | | required |
| `loss0` | float | MW | | constant loss term | required |
| `loss1` | float | MW per MW | | linear loss term in `pf` | required |
| `resistance_ohm` | float or null | ohm | | | null |
| `nominal_voltage_kv` | float or null | kV | | | null |
| `converters_mode` | token `side1_rectifier_side2_inverter`, `side1_inverter_side2_rectifier`, or null | | | | null |
| `converter1` | `HvdcConverter` or null | | | | null |
| `converter2` | `HvdcConverter` or null | | | | null |
| `cost` | `GenCost` or null | | | usage cost in `pf` | null |
| `uid` | string or null | | | unique within `hvdc` | assigned at serialization |
| `extras` | object | | | | required |

Schema definition: `HvdcConverter`.

| field | type | unit | sign | invariant | if absent |
|---|---|---|---|---|---|
| `component` | `ComponentId` | | | | required |
| `kind` | token `vsc`, `lcc` | | | | required |
| `loss_factor_percent` | float | percent of active power | | | required |
| `power_factor` | float or null | | | | null |
| `reactive_power_setpoint_mvar` | float or null | MVAr | | | null |
| `regulating_terminal` | `TerminalReference` or null | | | | null |
| `voltage_regulator_on` | boolean or null | | | | null |
| `voltage_setpoint_kv` | float or null | kV | | | null |

### Switch

A transmission switch. A closed switch stays a switch in the data; the matrix
calculations do not lower it to a zero impedance branch.

Schema definition: `Switch`.

| field | type | unit | sign | invariant | if absent |
|---|---|---|---|---|---|
| `from` | id | | | names a bus | required |
| `to` | id | | | names a bus | required |
| `closed` | boolean | | | | required |
| `thermal_rating` | float or null | MVA | | | null |
| `current_rating` | float or null | source units | | | null |
| `pf` | float or null | MW | positive flows into the switch at the from terminal | | null |
| `qf` | float or null | MVAr | positive flows into the switch at the from terminal | | null |
| `pt` | float or null | MW | positive flows into the switch at the to terminal | | null |
| `qt` | float or null | MVAr | positive flows into the switch at the to terminal | | null |
| `uid` | string or null | | | unique within `switches` | assigned at serialization |
| `extras` | object | | | | required |

### Transformer3W

Three windings joined at a star point; the indexed view star-lowers the
record for matrix calculations. Default per-winding service states use this
body directly. Nondefault states use the tagged record described below, whose
nested body has the same physical fields.

Schema definitions: `Transformer3W/anyOf/0`, `PartialTransformer3WFields`.

| field | type | unit | sign | invariant | if absent |
|---|---|---|---|---|---|
| `name` | string or null | | | | null |
| `windings` | array of `Winding` | | | exactly three, in the order primary, secondary, tertiary | required |
| `z` | array of `Impedance` | | | exactly three: `z12`, `z23`, `z31` | required |
| `mag_g` | float | p.u. on the system base | | connected where `magnetizing_connection` says | required |
| `mag_b` | float | p.u. on the system base | positive is capacitive | connected where `magnetizing_connection` says | required |
| `magnetizing_connection` | `"star_point"` or `"winding1_terminal"` | | | `winding1_terminal` connects the admittance from winding 1's bus to ground, outside its ratio | `"star_point"` |
| `star_vm` | float | p.u. | | solved star point voltage | required |
| `star_va` | float | degrees | | | required |
| `in_service` | boolean | | | | required |
| `uid` | string or null | | | unique within `transformers_3w` | assigned at serialization |
| `extras` | object | | | | required |

PSS/E connects `MAG1 + jMAG2` from winding 1's bus to ground, outside that
winding's ratio, and its readers state `winding1_terminal`; IIDM and CGMES
state each leg's admittance at the star point. The star lowering puts a
`winding1_terminal` admittance on winding 1's branch as from side charging
`Ym * tap1²`, which bus 1 sees as `Ym`, and a `star_point` one at the star
bus. Every 0.11 document omits the field and states the star point. A writer
whose format has only the other placement writes the value there and reports
it with its `VALUE_SUBSTITUTED` code.

Two `extras` entries carry per winding data, in winding order. Each is present
only when it differs from its default. `winding_in_service` holds three
booleans; a winding that is out leaves the other two coupled through the star
point, and an absent entry means every winding is in service.
`winding_rating_sets` holds three arrays of `{name, rate_mva}` objects with the
MVA ratings beyond `rate_a`, `rate_b`, and `rate_c`, named as in
`Branch.rating_sets`.

### PartialTransformer3W

A nondefault winding state uses structural identity
`"powerio.PartialTransformer3W"`, including when the whole transformer is off.
The nested body requires `extras.winding_in_service` to contain exactly three
booleans, not all true. An explicit all-false state is therefore also tagged.
Older IR 2 readers reject this record because its required physical transformer
fields are absent at the root. The body preserves all winding rows, identifiers,
units, and extension data; no winding is dropped or assigned a fake impedance.
Bare nondefault states and malformed tagged records are rejected.

Schema definition: `PartialTransformer3WWire/oneOf/0`.

| field | type | unit | sign | invariant | if absent |
|---|---|---|---|---|---|
| `type` | string | | | exactly `"powerio.PartialTransformer3W"` | required |
| `value` | object | | | complete transformer body above with nondefault winding flags | required |

Schema definition: `Winding`.

| field | type | unit | sign | invariant | if absent |
|---|---|---|---|---|---|
| `bus` | id | | | names a bus | required |
| `nominal_kv` | float | kV | | 0 defers to the terminal bus `base_kv` | required |
| `tap` | float | ratio | | 1 is nominal (PSS/E `WINDV` with `CW = 1`) | required |
| `shift` | float | degrees | as `Branch.shift` | | required |
| `rate_a` | float | MVA | | 0 is a zero bound; +Inf is unbounded | required |
| `rate_b` | float | MVA | | 0 is a zero bound; +Inf is unbounded | required |
| `rate_c` | float | MVA | | 0 is a zero bound; +Inf is unbounded | required |
| `control` | `TransformerControl` or null | | | | null |

Schema definition: `Impedance`.

| field | type | unit | sign | invariant | if absent |
|---|---|---|---|---|---|
| `r` | float | p.u. on the system base | | | required |
| `x` | float | p.u. on the system base | | | required |
| `base_mva` | float | MVA | | the source's declared base for the pair; positive | required |

### Area

Schema definition: `Area`.

| field | type | unit | sign | invariant | if absent |
|---|---|---|---|---|---|
| `number` | integer | | | unique within `areas`; matches `Bus.area` | required |
| `name` | string or null | | | | null |
| `net_interchange` | float | MW | positive is export out of the area | | required |
| `tolerance` | float | MW | | | required |
| `slack_bus` | id or null | | | names a bus | null |
| `area_type` | string or null | | | | null |
| `uid` | string or null | | | | null |

### StaticVarCompensator

Schema definition: `StaticVarCompensator`.

| field | type | unit | sign | invariant | if absent |
|---|---|---|---|---|---|
| `bus` | id | | | names a bus | required |
| `b_min_siemens` | float | siemens | | `b_min_siemens <= b_max_siemens` | required |
| `b_max_siemens` | float | siemens | | | required |
| `voltage_setpoint_kv` | float | kV | | | required |
| `reactive_power_setpoint_mvar` | float | MVAr | positive is injection | | required |
| `regulation_mode` | token `voltage`, `reactive_power` | | | | required |
| `regulating` | boolean | | | | required |
| `regulating_terminal` | `TerminalReference` or null | | | | null |
| `p` | float | MW | positive is consumption | | required |
| `q` | float | MVAr | positive is consumption | | required |
| `in_service` | boolean | | | | required |
| `uid` | string or null | | | | null |
| `extras` | object | | | | required |

### SolverParams

Each member is set only when the source has it.

Schema definition: `SolverParams`.

| field | type | unit | sign | invariant | if absent |
|---|---|---|---|---|---|
| `newton_tolerance` | float or null | MW and MVAr mismatch | | | null |
| `max_iterations` | integer or null | | | | null |
| `zero_impedance_threshold` | float or null | p.u. reactance | | | null |
| `adjust_taps` | boolean or null | | | | null |
| `adjust_phase_shift` | boolean or null | | | | null |
| `adjust_dc_taps` | boolean or null | | | | null |
| `adjust_switched_shunt` | boolean or null | | | | null |
| `adjust_area_interchange` | boolean or null | | | | null |

### CaseMetadata

Schema definition: `CaseMetadata`.

| field | type | unit | sign | invariant | if absent |
|---|---|---|---|---|---|
| `case_date` | string or null | | | | null |
| `forecast_distance` | integer or null | minutes, as the source states | | | null |
| `source_model_format` | string or null | | | | null |
| `minimum_validation_level` | string or null | | | | null |

### Coordinates

Schema definition: `GeoMeta`.

| field | type | unit | sign | invariant | if absent |
|---|---|---|---|---|---|
| `kind` | token `source`, `synthetic`, `manual`, `derived`, or null | | | default origin of points without their own `kind` | null |

Schema definition: `Location`.

| field | type | unit | sign | invariant | if absent |
|---|---|---|---|---|---|
| `x` | float | network coordinate space; longitude in geographic space | | | required |
| `y` | float | network coordinate space; latitude in geographic space | | | required |
| `kind` | token as `GeoMeta.kind`, or null | | | | null (the network default) |

### Component references

Schema definition: `ComponentId`.

| field | type | unit | sign | invariant | if absent |
|---|---|---|---|---|---|
| `component_type` | string | | | the element table or record kind | required |
| `local_id` | string | | | the source supplied or assigned identity | required |

Schema definition: `TerminalReference`.

| field | type | unit | sign | invariant | if absent |
|---|---|---|---|---|---|
| `equipment` | `ComponentId` | | | | required |
| `terminal` | integer | | | 1 for single terminal equipment, else the side number | required |

### DetailedConnectivity

The hierarchy and bus breaker or node breaker connectivity a source gives
beyond the balanced calculation view (XIIDM, CGMES, PSS/E RAW 35 and RAWX).
Every collection is empty when absent. The schema defines the record types
under the names below. Their field names end in their units (`_kv`, `_mw`,
`_mvar`, `_a`, `_ohm`, `_h`, `_f`, `_km`, `_degrees`, `_percent`,
`_seconds`), and terminal powers use the load sign convention (positive is
consumption) where the record says so.

Schema definition: `DetailedConnectivity`.

| field | type | unit | sign | invariant | if absent |
|---|---|---|---|---|---|
| `subnetworks` | array of `Subnetwork` | | | | `[]` |
| `substations` | array of `Substation` | | | | `[]` |
| `voltage_levels` | array of `VoltageLevel` | kV | | `nominal_kv` positive | `[]` |
| `bus_breaker_buses` | array of `BusBreakerBus` | | | | `[]` |
| `calculated_buses` | array of `CalculatedBus` | | | | `[]` |
| `connectivity_nodes` | array of `ConnectivityNode` | | | | `[]` |
| `busbar_sections` | array of `BusbarSection` | | | | `[]` |
| `junctions` | array of `Junction` | | | | `[]` |
| `terminals` | array of `Terminal` | | | | `[]` |
| `switches` | array of `TopologySwitch` | | | | `[]` |
| `internal_connections` | array of `InternalConnection` | | | | `[]` |
| `operational_limit_groups` | array of `OperationalLimitGroup` | amperes, MW, or MVA per limit kind | | | `[]` |
| `tap_changers` | array of `TapChanger` | | | `low_tap_position <= tap_position` when stated | `[]` |
| `equipment_reactive_limits` | array of `EquipmentReactiveLimits` | MVAr | | | `[]` |
| `boundary_lines` | array of `BoundaryLine` | | | | `[]` |
| `tie_lines` | array of `TieLine` | | | | `[]` |
| `component_metadata` | array of `ComponentMetadata` | | | | `[]` |
| `omitted_fields` | array of `OmittedField` | | | a field absent from the source, distinct from a stated zero | `[]` |
| `dc_converter_units` | array of `DcConverterUnit` | | | | `[]` |
| `dc_topological_nodes` | array of `DcTopologicalNode` | | | | `[]` |
| `dc_nodes` | array of `DcNode` | | | | `[]` |
| `dc_grounds` | array of `DcGround` | | | | `[]` |
| `dc_busbars` | array of `DcBusbar` | | | | `[]` |
| `dc_lines` | array of `DcLine` | | | | `[]` |
| `dc_series_devices` | array of `DcSeriesDevice` | | | | `[]` |
| `dc_switches` | array of `DcSwitch` | | | | `[]` |
| `voltage_source_converters` | array of `VoltageSourceConverter` | | | | `[]` |
| `line_commutated_converters` | array of `LineCommutatedConverter` | | | | `[]` |

## powerio.MulticonductorNetwork

The conductor level distribution model, in SI units (watts, vars, volts,
amperes, ohms, siemens, meters) with angles in radians. Bus identifiers and
terminal names are the source's own strings; for OpenDSS the terminal names
are its node numbers. An element's `terminal_map` lists, in conductor order,
the terminals of the named bus it connects to.

Without component geography, this is the original network body. The additive
located-network alternative below carries typed points without changing these
fields or their meanings.

Schema definitions: `MulticonductorNetwork/anyOf/0`, `MulticonductorNetworkBody`.

| field | type | unit | sign | invariant | if absent |
|---|---|---|---|---|---|
| `name` | string or null | | | | null |
| `base_frequency` | float | Hz | | positive | required |
| `source_format` | token `dss`, `bmopf-json`, `pmd-json`, `cim-dist`, `sincal`, `ravens-json`, `pmd-math-json`, `pandapower-json`, or null | | | | null |
| `buses` | array of `DistBus` | | | `id` unique | required |
| `linecodes` | array of `DistLineCode` | | | `name` unique | required |
| `lines` | array of `DistLine` | | | `bus_from`, `bus_to` name buses; `linecode` names a line code | required |
| `switches` | array of `DistSwitch` | | | `bus_from`, `bus_to` name buses | required |
| `transformers` | array of `DistTransformer` | | | every winding `bus` names a bus | required |
| `loads` | array of `DistLoad` | | | `bus` names a bus | required |
| `shunts` | array of `DistShunt` | | | `bus` names a bus | required |
| `capacitors` | array of `DistCapacitor` | | | `bus` names a bus | `[]` |
| `generators` | array of `DistGenerator` | | | `bus` names a bus | required |
| `ibrs` | array of `DistIbr` | | | `bus` names a bus; `control_profile` names a profile | `[]` |
| `control_profiles` | array of `DistControlProfile` | | | `name` unique | `[]` |
| `sources` | array of `VoltageSource` | | | BMOPF carries exactly one | required |
| `untyped` | array of `UntypedObject` | | | | required |
| `commands` | array of `[verb, args]` string pairs | | | source order | required |
| `options` | array of `[name, value]` string pairs | | | source order | required |
| `extras` | object | | | | required |
| `geo` | `DistGeoMeta` or null | | | | null |

### LocatedMulticonductorNetwork

The `powerio.MulticonductorNetwork` value can instead contain a nested
`"powerio.LocatedMulticonductorNetwork"` record. It remains the same runtime
network family. An older reader rejects the wrapper because its required
electrical fields are absent at the root. This representation works wherever
the network is stored, including calculation and collection values.

Schema definition: `LocatedNetworkWire`.

| field | type | unit | sign | invariant | if absent |
|---|---|---|---|---|---|
| `type` | string | | | exactly `"powerio.LocatedMulticonductorNetwork"` | required |
| `value` | `LocatedNetworkFields` | | | | required |

Schema definition: `LocatedNetworkFields`.

| field | type | unit | sign | invariant | if absent |
|---|---|---|---|---|---|
| `network` | `MulticonductorNetworkBody` | | | original electrical network layout above | required |
| `locations` | array of `DistComponentLocation` | | | at most 1,048,576; one point per exact component identity | required |

Schema definition: `DistComponentLocation`.

| field | type | unit | sign | invariant | if absent |
|---|---|---|---|---|---|
| `target` | `bus`, `line`, `line_code`, `switch`, `transformer`, `load`, `generator`, `ibr`, `shunt`, `capacitor`, `source` | | | names the component table | required |
| `name` | string | | | exact existing component id/name; case sensitive | required |
| `point` | `DistGeographicPoint` | | | independent of drawing positions, routes and electrical length | required |
| `kind` | `source`, `synthetic`, `manual`, `derived`, or null | | | point origin | null |

Schema definition: `DistGeographicPoint`.

| field | type | unit | sign | invariant | if absent |
|---|---|---|---|---|---|
| `latitude` | float or null | decimal degrees | north positive | finite, in [-90, 90]; at least one axis present | null |
| `longitude` | float or null | decimal degrees | east positive | finite, in [-180, 180]; zero is a stated coordinate | null |
| `datum` | string or null | | | nonempty when stated; null means unknown, never implied WGS84 | null |

### DistBus

Schema definition: `DistBus`.

| field | type | unit | sign | invariant | if absent |
|---|---|---|---|---|---|
| `id` | string | | | unique within `buses` | required |
| `terminals` | array of string | | | ordered, unique | required |
| `grounded` | array of string | | | each names a terminal of this bus; zero impedance to ground | required |
| `v_min` | float or null | volts | | `v_min <= v_max` | null (unbounded) |
| `v_max` | float or null | volts | | | null (unbounded) |
| `v_min_phase` | array of float or null | volts | | phase order excludes neutral and earth; scalar `v_min` takes precedence | null |
| `v_max_phase` | array of float or null | volts | | phase order excludes neutral and earth; scalar `v_max` takes precedence | null |
| `vpn_min` | array of float or null | volts | | per phase to neutral bound | null |
| `vpn_max` | array of float or null | volts | | | null |
| `vpp_min` | array of float or null | volts | | per phase to phase bound | null |
| `vpp_max` | array of float or null | volts | | | null |
| `vpos_min` | float or null | volts | | positive sequence bound | null |
| `vpos_max` | float or null | volts | | | null |
| `vneg_max` | float or null | volts | | negative sequence magnitude cap | null |
| `vzero_max` | float or null | volts | | zero sequence magnitude cap | null |
| `vn_max` | float or null | volts | | neutral to ground magnitude cap | null |
| `location` | `DistLocation` or null | network coordinate space | | | null |
| `extras` | object | | | | required |

### DistLineCode

Schema definition: `DistLineCode`.

| field | type | unit | sign | invariant | if absent |
|---|---|---|---|---|---|
| `name` | string | | | unique within `linecodes` | required |
| `n_conductors` | integer | | | positive; the order of every matrix | required |
| `r_series` | matrix | ohm per meter | | `n_conductors` square, symmetric | required |
| `x_series` | matrix | ohm per meter | | `n_conductors` square, symmetric | required |
| `g_from` | matrix | siemens per meter | | half of the shunt admittance, at the from end | required |
| `b_from` | matrix | siemens per meter | positive is capacitive | | required |
| `g_to` | matrix | siemens per meter | | half of the shunt admittance, at the to end | required |
| `b_to` | matrix | siemens per meter | positive is capacitive | | required |
| `i_max` | array of float or null | amperes per conductor | | | null |
| `s_max` | array of float or null | VA per conductor | | | null |
| `source` | string or null | | | origin of the matrices (BMOPF `source`) | null |
| `extras` | object | | | | required |

### DistLine

Schema definition: `DistLine`.

| field | type | unit | sign | invariant | if absent |
|---|---|---|---|---|---|
| `name` | string | | | unique within `lines` | required |
| `bus_from` | string | | | names a bus | required |
| `bus_to` | string | | | names a bus | required |
| `terminal_map_from` | array of string | | | `n_conductors` terminals of `bus_from` | required |
| `terminal_map_to` | array of string | | | `n_conductors` terminals of `bus_to` | required |
| `linecode` | string | | | names a line code | required |
| `length` | float | meters | | nonnegative | required |
| `i_max` | array of float or null | amperes per conductor | | | null (the line code's) |
| `s_max` | array of float or null | VA per conductor | | | null (the line code's) |
| `route` | array of `DistLocation` or null | network coordinate space | | | null |
| `extras` | object | | | | required |

### DistSwitch

Schema definition: `DistSwitch`.

| field | type | unit | sign | invariant | if absent |
|---|---|---|---|---|---|
| `name` | string | | | unique within `switches` | required |
| `bus_from` | string | | | names a bus | required |
| `bus_to` | string | | | names a bus | required |
| `terminal_map_from` | array of string | | | terminals of `bus_from`, same length as `terminal_map_to` | required |
| `terminal_map_to` | array of string | | | terminals of `bus_to` | required |
| `open` | boolean | | | | required |
| `i_max` | array of float or null | amperes per conductor | | | null |
| `extras` | object | | | | required |

### DistTransformer

Schema definition: `DistTransformer`.

| field | type | unit | sign | invariant | if absent |
|---|---|---|---|---|---|
| `name` | string | | | unique within `transformers` | required |
| `phases` | integer | | | 1 through 3 | required |
| `windings` | array of `DistWinding` | | | two or three | required |
| `xsc_pct` | array of float | percent | | `[xhl]` for two windings, `[xhl, xht, xlt]` for three | required |
| `extras` | object | | | | required |

Schema definition: `DistWinding`.

| field | type | unit | sign | invariant | if absent |
|---|---|---|---|---|---|
| `bus` | string | | | names a bus | required |
| `terminal_map` | array of string | | | terminals of `bus` | required |
| `conn` | token `wye`, `delta` | | | | required |
| `v_ref` | float | volts, line to line for two and three phases | | positive | required |
| `s_rating` | float | VA | | positive | required |
| `r_pct` | float | percent of the winding base | | | required |
| `tap` | float | ratio | | 1 is nominal | required |
| `r_neutral` | float or null | ohm | | | null |
| `x_neutral` | float or null | ohm | | | null |

### DistLoad

Schema definition: `DistLoad`.

| field | type | unit | sign | invariant | if absent |
|---|---|---|---|---|---|
| `name` | string | | | unique within `loads` | required |
| `bus` | string | | | names a bus | required |
| `terminal_map` | array of string | | | terminals of `bus` | required |
| `configuration` | token `wye`, `delta`, `single_phase` | | | | required |
| `p_nom` | array of float | watts per phase | positive is consumption | one entry per active phase | required |
| `q_nom` | array of float | vars per phase | positive is inductive consumption | same length as `p_nom` | required |
| `voltage_model` | `DistLoadVoltageModel` | | | | required |
| `extras` | object | | | | required |

`DistLoadVoltageModel` is tagged by `model`. `constant_power`,
`constant_current`, and `constant_impedance` each have `v_nom` (volts per
active phase). `zip` has `v_nom` and the per phase coefficient arrays
`alpha_z`, `alpha_i`, `alpha_p` (active power) and `beta_z`, `beta_i`,
`beta_p` (reactive power), each triple summing to one. `exponential` has
`v_nom`, `gamma_p`, and `gamma_q`.

### DistCapacitor

Schema definition: `DistCapacitor`.

| field | type | unit | sign | invariant | if absent |
|---|---|---|---|---|---|
| `name` | string | | | unique within `capacitors` | required |
| `bus` | string | | | names a bus | required |
| `terminal_map` | array of string | | | terminals of `bus` | required |
| `configuration` | token `wye`, `delta`, `single_phase` | | | | required |
| `q_rated` | float | vars, whole bank at `v_nom` | positive is capacitive injection | | required |
| `v_nom` | float | volts, line to line for the three phase configurations | | positive | required |
| `extras` | object | | | | required |

### DistShunt

Schema definition: `DistShunt`.

| field | type | unit | sign | invariant | if absent |
|---|---|---|---|---|---|
| `name` | string | | | unique within `shunts` | required |
| `bus` | string | | | names a bus | required |
| `terminal_map` | array of string | | | terminals of `bus`, the order of the matrices | required |
| `g` | matrix | siemens | | square in `terminal_map` | required |
| `b` | matrix | siemens | positive is capacitive | square in `terminal_map` | required |
| `extras` | object | | | | required |

### DistGenerator

Schema definition: `DistGenerator`.

| field | type | unit | sign | invariant | if absent |
|---|---|---|---|---|---|
| `name` | string | | | unique within `generators` | required |
| `bus` | string | | | names a bus | required |
| `terminal_map` | array of string | | | terminals of `bus` | required |
| `configuration` | token `wye`, `delta`, `single_phase` | | | | required |
| `p_nom` | array of float | watts per phase | positive is generation | | required |
| `q_nom` | array of float | vars per phase | positive is generation | same length as `p_nom` | required |
| `p_min` | array of float or null | watts per phase | | `p_min <= p_max` | null |
| `p_max` | array of float or null | watts per phase | | | null |
| `q_min` | array of float or null | vars per phase | | `q_min <= q_max` | null |
| `q_max` | array of float or null | vars per phase | | | null |
| `s_max` | array of float or null | VA per conductor | | | null |
| `i_max` | array of float or null | amperes per conductor | | | null |
| `cost` | array of float or null | currency per kWh per phase, or one scalar | | | null |
| `extras` | object | | | | required |

### DistIbr

Schema definition: `DistIbr`.

| field | type | unit | sign | invariant | if absent |
|---|---|---|---|---|---|
| `name` | string | | | unique within `ibrs` | required |
| `bus` | string | | | names a bus | required |
| `terminal_map` | array of string | | | terminals of `bus` | required |
| `prime_mover` | token `PV`, `BATTERY`, `GENERIC`, `STATCOM`, `DSTATCOM` | | | | required |
| `topology` | token `SINGLE_PHASE`, `THREE_LEG`, `FOUR_LEG` | | | | required |
| `s_max` | array of float | VA per phase | | nameplate | required |
| `p_avail` | float or null | watts | | | null |
| `p_min` | array of float or null | watts per phase | | | null |
| `p_max` | array of float or null | watts per phase | | | null |
| `q_min` | array of float or null | vars per phase | | | null |
| `q_max` | array of float or null | vars per phase | | | null |
| `i_max` | array of float or null | amperes per conductor | | | null |
| `voltage_aggregation` | token `PER_PHASE`, `AVERAGE`, or null | | | | null |
| `control_profile` | string or null | | | names a control profile | null |
| `extras` | object | | | | required |

### DistControlProfile

Schema definition: `DistControlProfile`.

| field | type | unit | sign | invariant | if absent |
|---|---|---|---|---|---|
| `name` | string | | | unique within `control_profiles` | required |
| `volt_var` | `VoltVarControl` or null | | | | null |
| `volt_watt` | `VoltWattControl` or null | | | | null |
| `power_factor` | `PowerFactorControl` or null | | | | null |
| `extras` | object | | | | required |

Schema definition: `VoltVarControl`.

| field | type | unit | sign | invariant | if absent |
|---|---|---|---|---|---|
| `breakpoints` | array of float | p.u. voltage | | four, `[U1, U2, U3, U4]`, ascending | required |
| `q_limits` | array of float | `q_unit` | positive is injection | two, `[q_absorb, q_inject]`: injects `q_inject` below U1 and absorbs `q_absorb` above U4 | required |
| `voltage_reference` | token `PN_PER_PHASE`, `PP_PER_PHASE`, `PP_AVERAGED`, `PG_AVERAGED`, `PN_AVERAGED`, `PG_PER_PHASE`, or null | | | | null |
| `q_ref` | token `VAR_MAX`, `VAR_AVAILABLE`, or null | | | | null |
| `q_unit` | token `VA_FRACTION`, `VAR`, or null | | | | null |
| `p_min_for_q` | float or null | watts | | | null |
| `p_min_for_q_max` | float or null | watts | | | null |

Schema definition: `VoltWattControl`.

| field | type | unit | sign | invariant | if absent |
|---|---|---|---|---|---|
| `breakpoints` | array of float | p.u. voltage | | two, `[U5, U6]`, ascending | required |
| `p_limits` | array of float | `p_unit` | | two, `[p_low, p_high]` ordered by value: `p_high` at or below U5, `p_low` at or above U6; a `VA_FRACTION` limit is a fraction of the `p_ref` base, `S_MAX` when absent | required |
| `voltage_reference` | token as `VoltVarControl.voltage_reference`, or null | | | | null |
| `p_ref` | token `P_AVAILABLE`, `P_MAX`, `S_MAX`, or null | | | | null |
| `p_unit` | token `VA_FRACTION`, `W`, or null | | | | null |

Schema definition: `PowerFactorControl`.

| field | type | unit | sign | invariant | if absent |
|---|---|---|---|---|---|
| `pf` | float | | positive when Q has the same sign as P, negative when opposite (the OpenDSS PVSystem and Storage convention) | `0 < abs(pf) <= 1` | required |

### VoltageSource

An earth-referenced source retains the original record below. A source with
an explicit reference terminal uses the separately tagged record described
after it; it must not add a bare reference field to this legacy record.

Schema definition: `VoltageSource/anyOf/0` (the earth-referenced branch).

| field | type | unit | sign | invariant | if absent |
|---|---|---|---|---|---|
| `name` | string | | | unique within `sources` | required |
| `bus` | string | | | names a bus | required |
| `terminal_map` | array of string | | | terminals of `bus` | required |
| `v_magnitude` | array of float | volts per terminal | | 0 on a grounded terminal; same length as `terminal_map` | required |
| `v_angle` | array of float | radians per terminal | | same length as `terminal_map` | required |
| `energy_cost_rate` | optional array of float | $/kWh | positive injection supplies the network | one entry per phase in terminal-map order; excludes neutral terminals | no stated source-price term |
| `extras` | object | | | | required |

### ReferencedVoltageSource

The second source-record alternative has structural identity
`"powerio.ReferencedVoltageSource"`. Older IR 2 readers reject this wrapper
because the legacy source fields are absent at its root. Existing records
remain unchanged. The source can occur anywhere a multiconductor network
is stored, including collections and calculation instances.

Schema definition: `ReferencedSourceWire/oneOf/0`.

| field | type | unit | sign | invariant | if absent |
|---|---|---|---|---|---|
| `type` | string | | | exactly `"powerio.ReferencedVoltageSource"` | required |
| `value` | object | | | referenced source body below | required |

Schema definition: `ReferencedSourceFields`.

| field | type | unit | sign | invariant | if absent |
|---|---|---|---|---|---|
| `name` | string | | | unique within `sources` | required |
| `bus` | string | | | names a bus | required |
| `terminal_map` | array of string | | | distinct declared terminals of `bus`; excludes the reference | required |
| `v_magnitude` | array of float | volts per terminal-to-reference difference | | same length as `terminal_map`; a grounded phase can have a nonzero difference | required |
| `v_angle` | array of float | radians per terminal-to-reference difference | | same length as `terminal_map` | required |
| `reference_terminal` | string | | | another declared terminal on `bus`; does not imply grounding | required |
| `energy_cost_rate` | optional array of float | $/kWh | positive injection supplies the network | per phase in terminal-map order | no stated source-price term |
| `extras` | object | | | | required |

The voltage constraint is `V(terminal) - V(reference) = magnitude * exp(i*angle)`.
Every phase-source current has an equal opposite contribution at the reference.
Neither an external neutral connection nor an earth path is inferred.

### UntypedObject

An object the reader recognized but does not type, kept so a conversion can
report it precisely.

Schema definition: `UntypedObject`.

| field | type | unit | sign | invariant | if absent |
|---|---|---|---|---|---|
| `class` | string | | | | required |
| `name` | string | | | | required |
| `props` | array of `[key, value]` string pairs | | | source order | required |

### Distribution coordinates

Schema definition: `DistGeoMeta`.

| field | type | unit | sign | invariant | if absent |
|---|---|---|---|---|---|
| `kind` | token `source`, `synthetic`, `manual`, `derived`, or null | | | | null |

Schema definition: `DistLocation`.

| field | type | unit | sign | invariant | if absent |
|---|---|---|---|---|---|
| `x` | float | network coordinate space; longitude in geographic space | | | required |
| `y` | float | network coordinate space; latitude in geographic space | | | required |
| `kind` | token as `DistGeoMeta.kind`, or null | | | | null (the network default) |

## powerio.GeoLayer

A standalone geographic document: element points and routes in one coordinate
space, keyed by element identity rather than embedded in a case. The
canonical `.geo.json`, GeoJSON, aliased CSV or JSON records, headerless
buscoords CSV, and a PowerWorld `.pwd` display all parse to one, and
`apply_geo_layer` places it onto a network.

Schema definition: `GeoLayer`.

| field | type | unit | sign | invariant | if absent |
|---|---|---|---|---|---|
| `space` | `CoordinateSpace` | | | the space every feature's coordinates are in | required |
| `kind` | token `source`, `synthetic`, `manual`, `derived`, or null | | | default origin of features without their own `kind` | null |
| `features` | array of `GeoFeature` | | | | empty |

`CoordinateSpace` is tagged by `space`. `geographic` has an optional `crs`;
x is longitude and y latitude in decimal degrees, and a null `crs` means
EPSG:4326. `projected` has an optional `crs` for planar coordinates.
`diagram` has an optional `canvas` for drawing coordinates with no earth
referent. `unknown` has no further member and means the source declared no
space.

Schema definition: `Canvas`.

| field | type | unit | sign | invariant | if absent |
|---|---|---|---|---|---|
| `width` | float or null | canvas units | positive | the drawing width the source states | null |
| `height` | float or null | canvas units | positive | the drawing height the source states | null |
| `units` | string or null | | | the source's own name for its canvas units | null |

### GeoFeature

Schema definition: `GeoFeature`.

| field | type | unit | sign | invariant | if absent |
|---|---|---|---|---|---|
| `target` | token `bus`, `branch`, or `substation` | | | the element family the feature places | required |
| `key` | `ElementKey` | | | at least one member names an element, unless a branch states both endpoints | required |
| `geometry` | `GeoGeometry` | | | every coordinate is finite | required |
| `from` | string or null | | | a branch's endpoint bus, the unordered fallback identity | null |
| `to` | string or null | | | the other endpoint bus | null |
| `kind` | token as `GeoLayer.kind`, or null | | | | null (the layer default) |

`GeoGeometry` is one tagged object: `point` is a single `[x, y]` position for
a placed element, and `line_string` is an array of `[x, y]` positions for a
route. Positions are in the layer's coordinate space, a route has at least
one, and every coordinate is finite.

### ElementKey

Matching tries `uid`, then `id`, then case insensitive `name`; a branch
additionally falls back to the unordered `(from, to)` bus pair.

Schema definition: `ElementKey`.

| field | type | unit | sign | invariant | if absent |
|---|---|---|---|---|---|
| `uid` | string or null | | | the durable identity (`buses:3`, `branches:7`) | null |
| `id` | string or null | | | the source's own element identifier | null |
| `name` | string or null | | | matched case insensitively | null |
| `index` | integer or null | | positive | 1-based row alias, accepted on read and never written | null |

## powerio.ContingencySet

One PSS/E contingency description file (`.con`): the outages a contingency
analysis runs. Reading holds what the file states and touches no network;
`ContingencySet::resolve` binds a set to the elements of a network, and
`ContingencySet::expand` turns the automatic specifications into explicit
cases over a subsystem set. A statement the grammar does not cover keeps its
original line, so a document written back with `to_con` states everything the
source did.

Schema definition: `ContingencySet`.

| field | type | unit | sign | invariant | if absent |
|---|---|---|---|---|---|
| `header` | array of string | | | the comment lines ahead of the first statement, as written | empty |
| `cases` | array of `ContingencyCase` | | | in file order | empty |
| `automatic` | array of `AutomaticSpec` | | | in file order | empty |
| `skips` | array of `SkipRule` | | | the branches automatic expansion leaves alone | empty |
| `retained` | array of `RetainedStatement` | | | file level statements outside the grammar | empty |

### ContingencyCase

Every action of one case applies together.

Schema definition: `ContingencyCase`.

| field | type | unit | sign | invariant | if absent |
|---|---|---|---|---|---|
| `name` | string | | | nonempty | required |
| `actions` | array of `ContingencyAction` | | | in file order | empty |

`ContingencyAction` is one tagged object, keyed by `kind`. `open_branch` names
`from`, `to`, and `circuit`; `open_three_winding` names `buses`, three bus
identifiers, and `circuit`. `remove_machine` and `add_machine` name `bus` and
`id`. `remove_shunt` and `remove_load` name `bus` and an optional `id`, and a
statement with no id names every such element at the bus.
`remove_switched_shunt` and `disconnect_bus` name `bus` alone. `change_load`
and `change_generation` name `bus` and a `Change`. `unrecognized` carries the
original `text`, and a nested dispatch block keeps all of its lines joined
with newlines.

Schema definition: `Change`.

| field | type | unit | sign | invariant | if absent |
|---|---|---|---|---|---|
| `op` | token `increase`, `decrease`, or `set` | | | whether the amount adds to, subtracts from, or replaces the present value | required |
| `amount` | float | MW or percent, as `unit` says | positive is the stated magnitude | finite | required |
| `unit` | token `mw` or `percent` | | | | required |

### AutomaticSpec

One specification expands into one case per element of a subsystem.

Schema definition: `AutomaticSpec`.

| field | type | unit | sign | invariant | if absent |
|---|---|---|---|---|---|
| `order` | token `single` or `double` | | | how many elements one case outages | required |
| `target` | token `branch`, `unit`, or `tie` | | | the element family the expansion draws from; `tie` is the branches crossing the subsystem border | required |
| `subsystem` | string | | | names a subsystem of the `.sub` file the expansion runs against | required |
| `low_voltage_3w` | boolean | | | `3WLOWVOLTAGE`: a branch expansion also takes the low voltage winding of a three winding transformer | required |

Schema definition: `SkipRule`.

| field | type | unit | sign | invariant | if absent |
|---|---|---|---|---|---|
| `from` | id | | | one terminal of the excluded branch | required |
| `to` | id | | | the other terminal | required |
| `circuit` | string | | | the branch circuit id | required |

### RetainedStatement

A statement outside the grammar of its file, kept as the source wrote it. The
three contingency analysis files share this record.

Schema definition: `RetainedStatement`.

| field | type | unit | sign | invariant | if absent |
|---|---|---|---|---|---|
| `line` | integer | | | the 1-based source line the statement was read from; at least 1 | required |
| `text` | string | | | the line, with its surrounding whitespace dropped | required |
| `after_end` | boolean | | | the statement follows the file level `END`, and the `.con` writer states it after the `END` it writes; the `.sub` and `.mon` writers state every kept statement before theirs, so it is false there | false |

## powerio.SubsystemSet

One PSS/E subsystem description file (`.sub`): the named bus groups a
contingency description file and a monitored element file draw on.
`Subsystem::select_buses` names the buses of one subsystem in a network, and
`SubsystemSet::to_sub` writes the set back.

Schema definition: `SubsystemSet`.

| field | type | unit | sign | invariant | if absent |
|---|---|---|---|---|---|
| `header` | array of string | | | the comment lines ahead of the first statement, as written | empty |
| `subsystems` | array of `Subsystem` | | | in file order | empty |
| `retained` | array of `RetainedStatement` | | | file level statements outside the grammar | empty |

### Subsystem

A subsystem is the union of its selector groups.

Schema definition: `Subsystem`.

| field | type | unit | sign | invariant | if absent |
|---|---|---|---|---|---|
| `name` | string | | | nonempty; a `.con` or `.mon` statement names it without case | required |
| `groups` | array of `SelectorGroup` | | | the implicit group comes first when it has any selector | empty |
| `retained` | array of `RetainedStatement` | | | statements inside this subsystem, and outside any `JOIN` group, that are outside the grammar | empty |

Schema definition: `SelectorGroup`.

| field | type | unit | sign | invariant | if absent |
|---|---|---|---|---|---|
| `join` | `JoinName` or null | | | how the file stated the group; null is the implicit group, which holds the selectors stated outside any `JOIN` | null |
| `selectors` | array of `SubsystemSelector` | | | bus sets that intersect across selector types within one group | empty |
| `retained` | array of `RetainedStatement` | | | lines read while this `JOIN` was open that are outside the grammar; the implicit group holds none | empty |

`JoinName` is one tagged object, keyed by `kind`: `anonymous` has no further
member and states a `JOIN` with no name, and `named` carries the group `name`.
Two groups stated `anonymous` are two groups, whose bus sets union.

`SubsystemSelector` is one tagged object, keyed by `kind`. `area`, `zone`, and
`owner` name an inclusive `from` and `to` number range; `bus` names an
inclusive range of bus identifiers; `kv_range` names an inclusive base kV band
whose `lo` is at most its `hi`. A source statement naming one value reads as a
range whose two ends are equal.

## powerio.MonitoredSet

One PSS/E monitored element file (`.mon`): the branch flows, interface flows,
and bus voltages a contingency analysis reports on. `MonitoredSet::resolve`
binds the statements to the rows of a network against a subsystem set, and
`MonitoredSet::to_mon` writes the set back.

Schema definition: `MonitoredSet`.

| field | type | unit | sign | invariant | if absent |
|---|---|---|---|---|---|
| `header` | array of string | | | the comment lines ahead of the first statement, as written | empty |
| `statements` | array of `MonitorStatement` | | | in file order | empty |
| `retained` | array of `RetainedStatement` | | | statements outside the grammar | empty |

`MonitorStatement` is one tagged object, keyed by `kind`.
`branches_in_subsystem` names a `subsystem` and `low_voltage_3w`, and takes
every branch with both terminals in it. `ties_from_subsystem` names a
`subsystem` and takes every branch with exactly one terminal in it.
`branches` carries the `branches` a `MONITOR BRANCHES` block lists.
`interface` names the interface `name`,
an optional `rating_mw`, and the `branches` whose flows sum over it. Both
carry the block's lines that state no branch as `retained`.
`voltage_range` names a `scope` and a `vmin` at most its `vmax`, both in per
unit. `voltage_deviation` names a `scope`, a `down` limit, and an optional
`up` limit; a source statement naming one value states the downward limit
alone.

`MonitorScope` is one tagged object, keyed by `kind`: `all_buses` has no
further member, `subsystem` carries a subsystem `name`, `bus` a `bus`
identifier, `area`, `zone`, and `owner` a number under their own name, and
`kv` a base kV value.

Schema definition: `BranchRef`.

| field | type | unit | sign | invariant | if absent |
|---|---|---|---|---|---|
| `from` | id | | | one terminal of the monitored branch | required |
| `to` | id | | | the other terminal | required |
| `circuit` | string | | | the branch circuit id; an absent id in the source reads as `1` | required |

## powerio.OperatingPoint\<N\>

An alternate electrical assignment, possibly partial, over the fixed
component identities of one base network `N`: demand, setpoints, dispatch,
voltages, injections, service status, switch positions, transformer taps, and
phase shifts. Any quantity the point leaves out resolves to the network's own
value.

Schema definitions: `StoredOperatingPoint`, `StoredOperatingPoint2`.

| field | type | unit | sign | invariant | if absent |
|---|---|---|---|---|---|
| `network` | `BalancedNetwork` or `MulticonductorNetwork`, as the type name says | | | the complete base network | required |
| `quantities` | map of quantity name to `StoredQuantity` | per quantity, below | | keys among the quantity names of the network family | required |

Schema definition: `StoredQuantity`.

| field | type | unit | sign | invariant | if absent |
|---|---|---|---|---|---|
| `identities` | array of string | | | each names a component of the network; unique; same length as `values` | required |
| `values` | array of float | the quantity's unit; a flag is 0 or 1 | | | required |

`identities` and `values` carry at most 4,194,304 entries each; see
[Resource limits](pio-json-schema.md#resource-limits).

An operating point stored inside a collection or an instance omits the
network, because the enclosing record gives it once.

Schema definition: `StoredOperatingPointAssignment`.

| field | type | unit | sign | invariant | if absent |
|---|---|---|---|---|---|
| `quantities` | map of quantity name to `StoredQuantity` | | | as `StoredOperatingPoint.quantities` | required |

Balanced quantities. A bus quantity is keyed by the bus id's decimal
spelling; an element quantity by the element's `uid`.

| quantity | keyed by | unit | sign |
|---|---|---|---|
| `bus_voltage_magnitude` | bus id | p.u. | |
| `bus_voltage_angle` | bus id | degrees | |
| `bus_active_injection` | bus id | MW | positive into the network |
| `bus_reactive_injection` | bus id | MVAr | positive into the network |
| `generator_active_power` | generator `uid` | MW | positive is generation |
| `generator_reactive_power` | generator `uid` | MVAr | positive is generation |
| `generator_voltage_setpoint` | generator `uid` | p.u. | |
| `generator_in_service` | generator `uid` | flag | |
| `load_active_power` | load `uid` | MW | positive is consumption |
| `load_reactive_power` | load `uid` | MVAr | positive is consumption |
| `branch_in_service` | branch `uid` | flag | |
| `branch_tap_ratio` | branch `uid` | ratio | |
| `branch_phase_shift` | branch `uid` | degrees | as `Branch.shift` |
| `switch_closed` | switch `uid` | flag | |

Multiconductor quantities. A terminal quantity is keyed `bus_id/terminal`, a
per phase element quantity `element_name/terminal`, and a whole element
quantity by the element name.

| quantity | keyed by | unit | sign |
|---|---|---|---|
| `terminal_voltage_magnitude` | `bus/terminal` | volts | |
| `terminal_voltage_angle` | `bus/terminal` | radians | |
| `load_active_power` | `load/terminal` | watts | positive is consumption |
| `load_reactive_power` | `load/terminal` | vars | positive is consumption |
| `generator_active_power` | `generator/terminal` | watts | positive is generation |
| `generator_reactive_power` | `generator/terminal` | vars | positive is generation |
| `transformer_tap` | transformer name | ratio | |
| `capacitor_steps` | capacitor name | count | |
| `switch_closed` | switch name | flag | |

## powerio.TimeSeries\<T\>

Ordered time points and one value of `T` per point. Labels are the source's
own; PowerIO imposes no calendar meaning.

Schema definitions: `StoredTimeSeries`, `StoredTimeSeries2`.

| field | type | unit | sign | invariant | if absent |
|---|---|---|---|---|---|
| `time_points` | array of `TimePoint` | | | | required |
| `values` | array of the element type, each a complete network | | | same length as `time_points` | required |

A series of operating points gives the shared base network once.

Schema definitions: `StoredOperatingPointTimeSeries`, `StoredOperatingPointTimeSeries2`.

| field | type | unit | sign | invariant | if absent |
|---|---|---|---|---|---|
| `network` | the base network, or null | | | null only for an empty series | required when `values` is nonempty |
| `time_points` | array of `TimePoint` | | | | required |
| `values` | array of `StoredOperatingPointAssignment` | | | same length as `time_points`; identities name components of `network` | required |

Schema definition: `TimePoint`.

| field | type | unit | sign | invariant | if absent |
|---|---|---|---|---|---|
| `label` | string | | | nonempty, bounded | required |
| `duration` | `Duration` or null | | | the interval the point covers | null |

Schema definition: `Duration`.

| field | type | unit | sign | invariant | if absent |
|---|---|---|---|---|---|
| `secs` | integer | seconds | | | required |
| `nanos` | integer | nanoseconds | | below one billion | required |

## powerio.ScenarioSet\<T\>

Named alternatives of `T` with no implied order. Either every scenario has a
probability or none does; when present, the probabilities are nonnegative and
sum to one within `SCENARIO_PROBABILITY_TOLERANCE`.

Schema definitions: `StoredScenarioSet`, `StoredScenarioSet2`, `StoredScenarioSet3`, `StoredScenarioSet4`, `StoredScenarioSet5`, `StoredScenarioSet6`.

| field | type | unit | sign | invariant | if absent |
|---|---|---|---|---|---|
| `scenarios` | array of the scenario record | | | `id` unique | required |

Schema definitions: `StoredScenario`, `StoredScenario2`, `StoredScenario3`, `StoredScenario4`, `StoredScenario5`, `StoredScenario6`.

| field | type | unit | sign | invariant | if absent |
|---|---|---|---|---|---|
| `id` | string | | | nonempty, bounded, unique in the set | required |
| `probability` | float or null | | | in `[0, 1]` | null |
| `value` | the element type: a network, a network time series, or an operating point time series | | | | required |

A scenario set of operating points gives the shared base network once.

Schema definitions: `StoredOperatingPointScenarioSet`, `StoredOperatingPointScenarioSet2`.

| field | type | unit | sign | invariant | if absent |
|---|---|---|---|---|---|
| `network` | the base network, or null | | | null only for an empty set | required when `scenarios` is nonempty |
| `scenarios` | array of `StoredOperatingPointScenario` | | | `id` unique | required |

Schema definition: `StoredOperatingPointScenario`.

| field | type | unit | sign | invariant | if absent |
|---|---|---|---|---|---|
| `id` | string | | | nonempty, bounded, unique in the set | required |
| `probability` | float or null | | | in `[0, 1]` | null |
| `quantities` | map of quantity name to `StoredQuantity` | | | identities name components of `network` | required |

## Instances

An instance is the complete input to one named calculation, including the
network it runs over. An instance may also include an `initial_point`, a
starting operating assignment a solver may use, whose identities refer to
components of the instance's network.

### powerio.DcPfInstance

Schema definition: `DcPfInstance`.

| field | type | unit | sign | invariant | if absent |
|---|---|---|---|---|---|
| `network` | `BalancedNetwork` | | | at least one `REF` bus | required |
| `approximation` | token `series_susceptance`, `tap_adjusted_reactance`, `reactance_only`, `tap_adjusted_series_susceptance`, `series_susceptance_no_phase_shift` | | | the DC branch susceptance formula | required |
| `initial_point` | `StoredOperatingPointAssignment` or null | | | | null |
| `hvdc_treatment` | token `fixed_injection`, `ignore` | | | how the specifications treat HVDC lines; written only when not `ignore` | `ignore` |

The bus specifications are derived from the network: a `REF` bus contributes
its stated angle, an `ISOLATED` bus no equation, and every other bus its net
active injection over in service generators and loads. Under
`fixed_injection` each in service HVDC line whose terminal buses are energized
adds a fixed injection of `-pf` at its from bus and `+pt` at its to bus; under
`ignore` HVDC lines add nothing. A document without `hvdc_treatment` reads as
`ignore`: a document written before the field existed, when the instance left
HVDC lines out, denotes the calculation it did when written, and an `ignore`
instance is written without the field.

The DC document stores no separate array of boundary conditions. When an
AC to DC projection keeps an explicit specification that differs from the
one derived from the network, serialization fails with
`EMIT.MODULE.SERIALIZE_FAILED`. Store the AC instance and repeat the
projection after reading it. The same check applies inside DC solutions.

### powerio.AcPfInstance

Schema definition: `AcPfInstance`.

| field | type | unit | sign | invariant | if absent |
|---|---|---|---|---|---|
| `network` | `BalancedNetwork` | | | at least one `REF` bus | required |
| `specifications` | array of `AcBusSpecification` | | | one per bus, in bus table order | required |
| `initial_point` | `StoredOperatingPointAssignment` or null | | | | null |
| `hvdc_treatment` | token `fixed_injection`, `ignore` | | | how specifications derived for a replacement network treat HVDC lines; written only when not `ignore` | `ignore` |

`AcBusSpecification` is tagged by `kind`. `pq` gives `p` and `q`,
`pv` gives `p` and `vm`, `reference` gives `vm` and `va`, and `isolated`
gives nothing. The values follow the stored network's basis. A raw network
uses MW, MVAr and degrees. A normalized network uses per unit and radians.
Voltage magnitudes always use per unit. Powers are net injections into the
network, positive for generation.

### powerio.DcOpfInstance

Schema definition: `DcOpfInstance`.

| field | type | unit | sign | invariant | if absent |
|---|---|---|---|---|---|
| `network` | `BalancedNetwork` | | | at least one `REF` bus and one in service generator on a non isolated bus | required |
| `objective` | `Objective` | | | | required |
| `constraints` | `ActiveConstraints` | | | | required |
| `approximation` | token as `DcPfInstance.approximation` | | | | required |
| `initial_point` | `StoredOperatingPointAssignment` or null | | | | null |

### powerio.AcOpfInstance

Schema definition: `AcOpfInstance`.

| field | type | unit | sign | invariant | if absent |
|---|---|---|---|---|---|
| `network` | `BalancedNetwork` | | | at least one `REF` bus and one in service generator on a non isolated bus | required |
| `objective` | `Objective` | | | | required |
| `constraints` | `ActiveConstraints` | | | | required |
| `initial_point` | `StoredOperatingPointAssignment` or null | | | | null |

Schema definition: `Objective`.

| field | type | unit | sign | invariant | if absent |
|---|---|---|---|---|---|
| `terms` | array of `ObjectiveTerm` | | | empty is a feasibility problem | `[]` |

`ObjectiveTerm` is tagged by `term`: `network_generator_cost` sums the
network's generator cost curves; `active_power_dispatch_cost` prices active
dispatch; `branch_switching_cost` adds the opening and closing costs of an AC
optimal transmission switching instance's status changes.

Schema definition: `ActiveConstraints`.

| field | type | unit | sign | invariant | if absent |
|---|---|---|---|---|---|
| `generator_capability` | `ConstraintSelection` | | | active and reactive generator limits | required |
| `voltage_bounds` | `ConstraintSelection` | | | bus voltage magnitude bounds | required |
| `thermal_limits` | `ConstraintSelection` | | | branch thermal limits | required |
| `angle_bounds` | `ConstraintSelection` | | | branch angle difference bounds | required |

`ConstraintSelection` is tagged by `select`: `all` (every element with a
stated limit), `none` (the family is relaxed), or `only` with `identities`,
the list of element identities (`uid` values, or bus ids) the family applies
to.

### powerio.AcOtsInstance

An AC optimal power flow problem whose branch statuses are decisions. The
base network keeps every physical branch, and its `in_service` bits are the
initial topology.

Schema definition: `AcOtsInstance`.

| field | type | unit | sign | invariant | if absent |
|---|---|---|---|---|---|
| `base` | `AcOpfInstance` | | | the network, objective, constraint selections, and initial point | required |
| `options` | `AcOtsOptions` | | | | required |

Schema definition: `AcOtsOptions`.

| field | type | unit | sign | invariant | if absent |
|---|---|---|---|---|---|
| `switchable` | `BranchSelection` | | | an `only` identity names one branch, once | required |
| `switching_costs` | array of `BranchSwitchingCost` | | | one record per branch at most | `[]`: switching costs nothing |
| `islanding` | token | | | `forbidden` (no AC island of the initial topology may split; islands that are separate initially stay valid, and closing a branch may join islands) or `allowed` (islands may split, and each final island gets one reference bus). Under either policy a final topology that leaves buses a generator supplied initially in an island with no in-service generator is refused; no load is shed | required |
| `max_open` | integer or null | branches | | at most the branch count, at least the open branches that cannot switch; counts every open branch | null: no budget |
| `max_switched` | integer or null | branches | | at most the switchable count; counts changes against the initial status | null: no budget |
| `current_limits` | token | | | `skip`, `stated` (the records below), or `derive_from_rate_a` (PowerModels' `calc_current_limits!`) | required |
| `stated_current_limits` | array of `BranchCurrentLimit` | | | one record per branch at most | `[]` |

`BranchSelection` is tagged by `select`: `all` (every physical branch,
including initially open ones), `none`, or `only` with `identities`, the
branch identities (`uid` values) that may switch.

Schema definition: `BranchSwitchingCost`.

| field | type | unit | sign | invariant | if absent |
|---|---|---|---|---|---|
| `id` | string | | | a branch identity | required |
| `open_cost` | float | objective units | | finite and nonnegative; charged when an initially closed branch opens | required |
| `close_cost` | float | objective units | | finite and nonnegative; charged when an initially open branch closes | required |

Schema definition: `BranchCurrentLimit`.

| field | type | unit | sign | invariant | if absent |
|---|---|---|---|---|---|
| `id` | string | | | a branch identity | required |
| `from_pu` | float or null | p.u. on `base_mva` and the from bus `base_kv` | | finite and positive | null: unbounded |
| `to_pu` | float or null | p.u. on `base_mva` and the to bus `base_kv` | | finite and positive | null: unbounded |

### powerio.McAcPfInstance

Schema definition: `McAcPfInstance`.

| field | type | unit | sign | invariant | if absent |
|---|---|---|---|---|---|
| `network` | `MulticonductorNetwork` | | | at least one voltage source | required |
| `initial_point` | `StoredOperatingPointAssignment` or null | | | | null |

The prescribed terminal powers, source voltages, and active regulator and
capacitor controls are derived from the network.

### powerio.McAcOpfInstance

Schema definition: `McAcOpfInstance`.

| field | type | unit | sign | invariant | if absent |
|---|---|---|---|---|---|
| `network` | `MulticonductorNetwork` | | | at least one voltage source | required |
| `objective` | `Objective` | | | | required |
| `constraints` | `MulticonductorActiveConstraints` | | | | required |
| `initial_point` | `StoredOperatingPointAssignment` or null | | | | null |

### powerio.McSequentialSimulation

Controls-off multiconductor sequential simulation specification for `daily`,
`yearly`, `dutycycle`, and `time` modes over one shared `MulticonductorNetwork`,
self-contained profile registries, per-load bindings, run settings, and
requested observation channels.

Schema definition: `McSequentialSimulation`.

| field | type | unit | sign | invariant | if absent |
|---|---|---|---|---|---|
| `network` | `MulticonductorNetwork` | | | passes sequential simulation capability qualification | required |
| `load_profiles` | array of `McLoadProfile` | | | unique `name` per profile | required |
| `growth_profiles` | array of `McGrowthProfile` | | | unique `name` per profile | required |
| `bindings` | array of `McLoadSimulationBinding` | | | one binding per load in `network` | required |
| `settings` | `McSimulationSettings` | | | `controls_off` is true; `step` is positive | required |
| `observations` | array of `McObservationRequest` | | | named targets exist in `network` | required |

Schema definition: `McLoadProfile`.

| field | type | unit | sign | invariant | if absent |
|---|---|---|---|---|---|
| `name` | string | | | nonempty identifier | required |
| `schedule` | `McProfileSchedule` | | | `fixed_interval` or `explicit_hours` matching `p` length | required |
| `p` | array of float | 1 or kW | | nonempty, finite | required |
| `q` | array of float or null | 1 or kvar | | finite, same length as `p` when present | null |
| `meaning` | `multiplier` or `actual_kilowatts_kilovars` | | | | required |
| `precision` | `float64` or `float32` | | | | required |
| `sampling` | `open_dss_capi_v014` | | | | required |

Schema definition: `McGrowthProfile`.

| field | type | unit | sign | invariant | if absent |
|---|---|---|---|---|---|
| `name` | string | | | nonempty identifier | required |
| `years` | array of integer | year | | strictly increasing | required |
| `multipliers` | array of float | 1 | | positive, finite, same length as `years` | required |

Schema definition: `McLoadSimulationBinding`.

| field | type | unit | sign | invariant | if absent |
|---|---|---|---|---|---|
| `load` | string | | | names a load in `network` | required |
| `enabled` | bool | | | | required |
| `base_kw` | float | kW | positive consumption | finite | required |
| `base_kvar` | float | kvar | positive consumption | finite | required |
| `reactive_spec` | `McLoadReactiveSpec` | | | `kilovars` or nonzero `power_factor` in `[-1, 1]` | required |
| `status` | `variable`, `fixed`, or `exempt` | | | | required |
| `daily_profile` | string or null | | | names an entry in `load_profiles` | null |
| `yearly_profile` | string or null | | | names an entry in `load_profiles` | null |
| `duty_profile` | string or null | | | names an entry in `load_profiles` | null |
| `growth_profile` | string or null | | | names an entry in `growth_profiles` | null |

Schema definition: `McSimulationSettings`.

| field | type | unit | sign | invariant | if absent |
|---|---|---|---|---|---|
| `mode` | `daily`, `yearly`, `dutycycle`, or `time` | | | | required |
| `shape_class` | `daily`, `yearly`, `duty`, or `none` | | | matches `mode` outside `time` | required |
| `initial_time` | `McSimulationInstant` | | | advancing by `step_count * step` does not overflow | required |
| `step` | `McSimulationDuration` | | | strictly positive | required |
| `step_count` | integer | | | nonnegative | required |
| `year` | integer | year | | | required |
| `load_multiplier` | float | 1 | | finite | required |
| `default_growth_percent` | float | % | | finite, `> -100` when `year > 1` | required |
| `controls_off` | bool | | | must be true | required |
| `control_mode_override_recorded` | bool | | | | required |
| `load_law_policy` | `qualified_dss_subset` or `native_solver_laws` | | | | required |
| `compatibility_engine` | string | | | nonempty identifier | required |

Schema definitions: `McSimulationDuration`, `McSimulationInstant`.

| field | type | unit | sign | invariant | if absent |
|---|---|---|---|---|---|
| `seconds` | integer | s | | nonnegative `u64` | required |
| `nanoseconds` | integer | ns | | `< 1_000_000_000` | required |

### powerio.LinDist3FlowPfInstance

The fixed-dispatch instance carries the same coefficient formulation as the
OPF type, but its objective is empty and conductor limits are monitored after
a converged solve rather than enforced as conic constraints.

Schema definition: `LinDist3FlowPfInstance`.

| field | type | unit | sign | invariant | if absent |
|---|---|---|---|---|---|
| `formulation` | `LinDist3FlowOpfInstance` | | | zero objective, fixed generator dispatch, and `conductor_limits` selected as `none` | required |

### powerio.LinDist3FlowOpfInstance

Schema definition: `LinDist3FlowOpfInstance`.

| field | type | unit | sign | invariant | if absent |
|---|---|---|---|---|---|
| `base` | `McAcOpfInstance` | | | complete multiconductor AC OPF instance | required |
| `options` | `LinDist3FlowBuildOptions` | | | fixed reference, unsupported-data, and neutral-provenance policies used to construct the formulation | required |

Schema definition: `LinDist3FlowBuildOptions`.

| field | type | unit | sign | invariant | if absent |
|---|---|---|---|---|---|
| `reference_policy` | `auto`, `explicit`, or `source_propagated` | | | selects the fixed coefficient phasors | required |
| `unsupported` | `reject`, `lower`, `approximate`, or `permissive` | | | selects the audited preparation-policy level | required |
| `require_neutral_provenance` | bool | | | requires a recorded neutral-Kron projection when true | required |

Schema definition: `MulticonductorActiveConstraints`.

| field | type | unit | sign | invariant | if absent |
|---|---|---|---|---|---|
| `terminal_voltage_bounds` | `ConstraintSelection` | | | | required |
| `conductor_limits` | `ConstraintSelection` | | | current or apparent power limits | required |
| `generator_capability` | `ConstraintSelection` | | | per phase bounds | required |

### powerio.AcScucInstance

The DOE GO Challenge 3 formulation: one balanced network plus scheduling,
reserve, and contingency inputs. Powers in the inputs are per unit on the
network's `base_mva`, times are hours from the start of the horizon, and
costs are dollars or dollars per per unit hour, as the data format gives
them.

Schema definition: `AcScucInstance`.

| field | type | unit | sign | invariant | if absent |
|---|---|---|---|---|---|
| `network` | `BalancedNetwork` | | | | required |
| `inputs` | `ScucInputs` | | | identities name components of `network`; time varying records match the horizon | required |

Schema definition: `ScucInputs`.

| field | type | unit | sign | invariant | if absent |
|---|---|---|---|---|---|
| `interval_durations` | array of float | hours | | positive; chronological | required |
| `devices` | array of `ScucDevice` | | | `id` unique | required |
| `active_reserve_zones` | array of `ScucActiveReserveZone` | | | | required |
| `reactive_reserve_zones` | array of `ScucReactiveReserveZone` | | | | required |
| `contingencies` | array of `ScucContingency` | | | | required |
| `shunts` | array of `ScucShunt` | | | | required |
| `transformer_controls` | array of `ScucTransformerControl` | | | | required |
| `branch_switching_costs` | array of `ScucBranchSwitchingCost` | | | | required |
| `violation_costs` | `ScucViolationCosts` | | | | required |

Schema definition: `ScucDevice`.

| field | type | unit | sign | invariant | if absent |
|---|---|---|---|---|---|
| `id` | `ComponentId` | | | the generator or load in the network | required |
| `kind` | token `producer`, `consumer` | | | | required |
| `on_cost` | float | dollars | | | required |
| `startup_cost` | float | dollars | | | required |
| `shutdown_cost` | float | dollars | | | required |
| `initial_on_status` | boolean | | | | required |
| `initial_commitment` | `ScucInitialCommitment` | | | | required |
| `minimum_up_time` | float | hours | | | required |
| `minimum_down_time` | float | hours | | | required |
| `ramp_limits` | `ScucRampLimits` | | | | required |
| `reserve_limits` | `ScucReserveLimits` | | | | required |
| `reactive_capability` | `ScucReactiveCapability` | | | | required |
| `energy_lower_bounds` | array of `ScucEnergyRequirement` | | | | required |
| `energy_upper_bounds` | array of `ScucEnergyRequirement` | | | | required |
| `startup_cost_adjustments` | array of `ScucStartupCostAdjustment` | | | | required |
| `startup_limits` | array of `ScucStartupLimit` | | | | required |
| `periods` | array of `ScucDevicePeriod` | | | one per interval, chronological | required |

`ScucReactiveCapability` is tagged by `kind`: `none`; `linear` with
`reactive_power_at_zero_active_power` and a slope; `bounded` with the
`_max` and `_min` forms of both.

Schema definition: `ScucDevicePeriod`.

| field | type | unit | sign | invariant | if absent |
|---|---|---|---|---|---|
| `on_status_min` | boolean | | | | required |
| `on_status_max` | boolean | | | | required |
| `active_power_min` | float | p.u. | | `active_power_min <= active_power_max` | required |
| `active_power_max` | float | p.u. | | | required |
| `reactive_power_min` | float | p.u. | | `reactive_power_min <= reactive_power_max` | required |
| `reactive_power_max` | float | p.u. | | | required |
| `energy_cost_blocks` | array of `ScucEnergyCostBlock` | | | | required |
| `reserve_costs` | `ScucReserveCosts` | | | | required |

Schema definition: `ScucEnergyCostBlock`.

| field | type | unit | sign | invariant | if absent |
|---|---|---|---|---|---|
| `block_size` | float | p.u. | | nonnegative | required |
| `marginal_cost` | float | dollars per p.u. hour | | | required |

Schema definition: `ScucReserveCosts`.

| field | type | unit | sign | invariant | if absent |
|---|---|---|---|---|---|
| `regulation_up` | float | dollars per p.u. hour | | | required |
| `regulation_down` | float | dollars per p.u. hour | | | required |
| `synchronized` | float | dollars per p.u. hour | | | required |
| `nonsynchronized` | float | dollars per p.u. hour | | | required |
| `ramping_up_online` | float | dollars per p.u. hour | | | required |
| `ramping_up_offline` | float | dollars per p.u. hour | | | required |
| `ramping_down_online` | float | dollars per p.u. hour | | | required |
| `ramping_down_offline` | float | dollars per p.u. hour | | | required |
| `reactive_up` | float | dollars per p.u. hour | | | required |
| `reactive_down` | float | dollars per p.u. hour | | | required |

Schema definition: `ScucReserveLimits`.

| field | type | unit | sign | invariant | if absent |
|---|---|---|---|---|---|
| `regulation_up` | float | p.u. | | nonnegative | required |
| `regulation_down` | float | p.u. | | nonnegative | required |
| `synchronized` | float | p.u. | | nonnegative | required |
| `nonsynchronized` | float | p.u. | | nonnegative | required |
| `ramping_up_online` | float | p.u. | | nonnegative | required |
| `ramping_up_offline` | float | p.u. | | nonnegative | required |
| `ramping_down_online` | float | p.u. | | nonnegative | required |
| `ramping_down_offline` | float | p.u. | | nonnegative | required |

Schema definition: `ScucRampLimits`.

| field | type | unit | sign | invariant | if absent |
|---|---|---|---|---|---|
| `up` | float | p.u. per hour | | nonnegative | required |
| `down` | float | p.u. per hour | | nonnegative | required |
| `startup` | float | p.u. per hour | | nonnegative | required |
| `shutdown` | float | p.u. per hour | | nonnegative | required |

Schema definition: `ScucInitialCommitment`.

| field | type | unit | sign | invariant | if absent |
|---|---|---|---|---|---|
| `accumulated_up_time` | float | hours | | nonnegative | required |
| `accumulated_down_time` | float | hours | | nonnegative | required |

Schema definition: `ScucEnergyRequirement`.

| field | type | unit | sign | invariant | if absent |
|---|---|---|---|---|---|
| `start_time` | float | hours | | `start_time <= end_time` | required |
| `end_time` | float | hours | | | required |
| `energy` | float | p.u. hour | | | required |

Schema definition: `ScucStartupCostAdjustment`.

| field | type | unit | sign | invariant | if absent |
|---|---|---|---|---|---|
| `maximum_down_time` | float | hours | | | required |
| `cost` | float | dollars | | | required |

Schema definition: `ScucStartupLimit`.

| field | type | unit | sign | invariant | if absent |
|---|---|---|---|---|---|
| `start_time` | float | hours | | `start_time <= end_time` | required |
| `end_time` | float | hours | | | required |
| `maximum_startups` | integer | | | | required |

Schema definition: `ScucActiveReserveZone`.

| field | type | unit | sign | invariant | if absent |
|---|---|---|---|---|---|
| `id` | `ComponentId` | | | unique | required |
| `buses` | array of `ComponentId` | | | each names a bus of the network | required |
| `regulation_up_requirement_fraction` | float | fraction of zone load | | | required |
| `regulation_down_requirement_fraction` | float | fraction of zone load | | | required |
| `synchronized_requirement_fraction` | float | fraction of zone load | | | required |
| `nonsynchronized_requirement_fraction` | float | fraction of zone load | | | required |
| `ramping_up_requirement` | array of float | p.u. | | one per interval | required |
| `ramping_down_requirement` | array of float | p.u. | | one per interval | required |
| `regulation_up_violation_cost` | float | dollars per p.u. hour | | | required |
| `regulation_down_violation_cost` | float | dollars per p.u. hour | | | required |
| `synchronized_violation_cost` | float | dollars per p.u. hour | | | required |
| `nonsynchronized_violation_cost` | float | dollars per p.u. hour | | | required |
| `ramping_up_violation_cost` | float | dollars per p.u. hour | | | required |
| `ramping_down_violation_cost` | float | dollars per p.u. hour | | | required |

Schema definition: `ScucReactiveReserveZone`.

| field | type | unit | sign | invariant | if absent |
|---|---|---|---|---|---|
| `id` | `ComponentId` | | | unique | required |
| `buses` | array of `ComponentId` | | | each names a bus of the network | required |
| `reactive_up_requirement` | array of float | p.u. | | one per interval | required |
| `reactive_down_requirement` | array of float | p.u. | | one per interval | required |
| `reactive_up_violation_cost` | float | dollars per p.u. hour | | | required |
| `reactive_down_violation_cost` | float | dollars per p.u. hour | | | required |

Schema definition: `ScucContingency`.

| field | type | unit | sign | invariant | if absent |
|---|---|---|---|---|---|
| `id` | `ComponentId` | | | unique | required |
| `components` | array of `ComponentId` | | | Challenge 3 requires exactly one AC line, transformer, or DC line | required |

Schema definition: `ScucShunt`.

| field | type | unit | sign | invariant | if absent |
|---|---|---|---|---|---|
| `id` | `ComponentId` | | | the shunt in the network | required |
| `initial_step` | integer | | | `step_min <= initial_step <= step_max` | required |
| `step_min` | integer | | | | required |
| `step_max` | integer | | | | required |
| `conductance_per_step` | float | p.u. | | | required |
| `susceptance_per_step` | float | p.u. | positive is capacitive | | required |

Schema definition: `ScucTransformerControl`.

| field | type | unit | sign | invariant | if absent |
|---|---|---|---|---|---|
| `id` | `ComponentId` | | | the two winding transformer in the network | required |
| `tap_ratio_min` | float | p.u. | | `tap_ratio_min <= tap_ratio_max` | required |
| `tap_ratio_max` | float | p.u. | | | required |
| `phase_shift_min` | float | radians | | `phase_shift_min <= phase_shift_max` | required |
| `phase_shift_max` | float | radians | | | required |

Schema definition: `ScucBranchSwitchingCost`.

| field | type | unit | sign | invariant | if absent |
|---|---|---|---|---|---|
| `id` | `ComponentId` | | | the branch or transformer in the network | required |
| `connection_cost` | float | dollars | | | required |
| `disconnection_cost` | float | dollars | | | required |

Schema definition: `ScucViolationCosts`.

| field | type | unit | sign | invariant | if absent |
|---|---|---|---|---|---|
| `active_power_balance` | float | dollars per p.u. hour | | | required |
| `reactive_power_balance` | float | dollars per p.u. hour | | | required |
| `branch_thermal_limit` | float | dollars per p.u. hour | | | required |
| `energy_requirement` | float | dollars per p.u. hour | | | required |

## Solutions

A solution contains the instance it solves, and its arrays follow the
instance network's table order: one entry per bus, per branch, or per
generator. Injections are net injections into the network at a bus,
positive for generation; branch flows are measured into the branch at the
named terminal. Each solution says how the calculation ended and what
residuals the producer reported. `producer` is the producer's free text
solver identity, or null. In the DC, AC, SOCWR, multiconductor, and
LinDist3Flow solutions, a per bus, branch, generator, terminal, source, or
conductor array carries at most 4,194,304 entries; see
[Resource limits](pio-json-schema.md#resource-limits).

`Termination` is tagged by `kind`: `converged`, `iteration_limit`,
`infeasible`, `unbounded`, `failed`, or `not_reported`, for a source that
stores a solved calculation without termination information, as DeepMind
OPFData does.

Schema definition: `Residuals`.

| field | type | unit | sign | invariant | if absent |
|---|---|---|---|---|---|
| `max_active_power_mismatch` | float or null | MW | | largest absolute active balance mismatch | null (not reported) |
| `max_reactive_power_mismatch` | float or null | MVAr | | largest absolute reactive balance mismatch | null (not reported) |

Schema definition: `GeneratorDispatch`.

| field | type | unit | sign | invariant | if absent |
|---|---|---|---|---|---|
| `p_mw` | array of float | MW | positive is generation | one per generator | required |
| `q_mvar` | array of float | MVAr | positive is generation | one per generator, or empty | required |

Schema definition: `ThreeWindingTransformerTerminalActivePower`.

| field | type | unit | sign | invariant | if absent |
|---|---|---|---|---|---|
| `p_mw` | array of float | MW | positive flows into the transformer at the winding | three entries, winding order | required |

Schema definition: `ThreeWindingTransformerTerminalPower`.

| field | type | unit | sign | invariant | if absent |
|---|---|---|---|---|---|
| `p_mw` | array of float | MW | positive flows into the transformer at the winding | three entries, winding order | required |
| `q_mvar` | array of float | MVAr | positive flows into the transformer at the winding | three entries, winding order | required |

### powerio.DcPfSolution

Schema definition: `DcPfSolution`.

| field | type | unit | sign | invariant | if absent |
|---|---|---|---|---|---|
| `instance` | `DcPfInstance` | | | | required |
| `termination` | `Termination` | | | | required |
| `residuals` | `Residuals` | | | | required |
| `producer` | string or null | | | | null |
| `bus_voltage_angle` | array of float | degrees | | one per bus | required |
| `bus_active_injection` | array of float | MW | positive into the network | one per bus | required |
| `branch_from_active_flow` | array of float | MW | positive into the branch at the from terminal | one per branch | required |
| `branch_to_active_flow` | array of float | MW | positive into the branch at the to terminal | one per branch | required |
| `three_winding_transformer_terminal_active_powers` | array of `ThreeWindingTransformerTerminalActivePower` | | | one per three winding transformer | required |
| `generator_dispatch` | `GeneratorDispatch` or null | | | | null |

### powerio.AcPfSolution

Schema definition: `AcPfSolution`.

| field | type | unit | sign | invariant | if absent |
|---|---|---|---|---|---|
| `instance` | `AcPfInstance` | | | | required |
| `termination` | `Termination` | | | | required |
| `residuals` | `Residuals` | | | | required |
| `producer` | string or null | | | | null |
| `bus_voltage_magnitude` | array of float | p.u. | | one per bus | required |
| `bus_voltage_angle` | array of float | degrees | | one per bus | required |
| `bus_active_injection` | array of float | MW | positive into the network | one per bus | required |
| `bus_reactive_injection` | array of float | MVAr | positive into the network | one per bus | required |
| `branch_from_active_flow` | array of float | MW | positive into the branch at the from terminal | one per branch | required |
| `branch_from_reactive_flow` | array of float | MVAr | positive into the branch at the from terminal | one per branch | required |
| `branch_to_active_flow` | array of float | MW | positive into the branch at the to terminal | one per branch | required |
| `branch_to_reactive_flow` | array of float | MVAr | positive into the branch at the to terminal | one per branch | required |
| `three_winding_transformer_terminal_powers` | array of `ThreeWindingTransformerTerminalPower` | | | one per three winding transformer | required |
| `generator_dispatch` | `GeneratorDispatch` or null | | | | null |

### powerio.DcOpfSolution

Multipliers and marginals are the optimizing producer's optional economic
outputs, in the objective's units per MW; no currency is assumed.

Schema definition: `DcOpfSolution`.

| field | type | unit | sign | invariant | if absent |
|---|---|---|---|---|---|
| `instance` | `DcOpfInstance` | | | | required |
| `termination` | `Termination` | | | | required |
| `residuals` | `Residuals` | | | | required |
| `producer` | string or null | | | | null |
| `bus_voltage_angle` | array of float | degrees | | one per bus | required |
| `bus_active_injection` | array of float | MW | positive into the network | one per bus | required |
| `branch_from_active_flow` | array of float | MW | positive into the branch at the from terminal | one per branch | required |
| `branch_to_active_flow` | array of float | MW | positive into the branch at the to terminal | one per branch | required |
| `generator_active_power` | array of float | MW | positive is generation | one per generator | required |
| `three_winding_transformer_terminal_active_powers` | array of `ThreeWindingTransformerTerminalActivePower` | | | one per three winding transformer | required |
| `objective` | float | objective units | | | required |
| `bus_active_power_marginal` | array of float or null | objective units per MW | | one per bus | null |
| `branch_from_limit_multiplier` | array of float or null | objective units per MW | | one per branch; finite and nonnegative | null |
| `branch_to_limit_multiplier` | array of float or null | objective units per MW | | one per branch; finite and nonnegative | null |

### powerio.AcOpfSolution

Schema definition: `AcOpfSolution`.

| field | type | unit | sign | invariant | if absent |
|---|---|---|---|---|---|
| `instance` | `AcOpfInstance` | | | | required |
| `termination` | `Termination` | | | | required |
| `residuals` | `Residuals` | | | | required |
| `producer` | string or null | | | | null |
| `bus_voltage_magnitude` | array of float | p.u. | | one per bus | required |
| `bus_voltage_angle` | array of float | degrees | | one per bus | required |
| `bus_active_injection` | array of float | MW | positive into the network | one per bus | required |
| `bus_reactive_injection` | array of float | MVAr | positive into the network | one per bus | required |
| `branch_from_active_flow` | array of float | MW | positive into the branch at the from terminal | one per branch | required |
| `branch_from_reactive_flow` | array of float | MVAr | positive into the branch at the from terminal | one per branch | required |
| `branch_to_active_flow` | array of float | MW | positive into the branch at the to terminal | one per branch | required |
| `branch_to_reactive_flow` | array of float | MVAr | positive into the branch at the to terminal | one per branch | required |
| `generator_active_power` | array of float | MW | positive is generation | one per generator | required |
| `generator_reactive_power` | array of float | MVAr | positive is generation | one per generator | required |
| `three_winding_transformer_terminal_powers` | array of `ThreeWindingTransformerTerminalPower` | | | one per three winding transformer | required |
| `objective` | float | objective units | | | required |
| `bus_active_power_marginal` | array of float or null | objective units per MW | | one per bus | null |
| `bus_reactive_power_marginal` | array of float or null | objective units per MVAr | | one per bus | null |
| `branch_from_limit_multiplier` | array of float or null | objective units per MVA | | one per branch; finite and nonnegative | null |
| `branch_to_limit_multiplier` | array of float or null | objective units per MVA | | one per branch; finite and nonnegative | null |

### powerio.AcOtsSolution

The final branch statuses of an AC optimal transmission switching instance
and the AC optimal power flow solution of the fixed-topology problem they
derive. Reading the document checks the topology against the instance and
requires `ac_solution.instance` to state exactly that fixed problem and every
open branch to carry zero flow. A `NaN` flow on an open branch records no
flow. Other values follow the AC optimal power flow solution's own rules,
which accept `NaN` for an out-of-service generator or a non-converged
objective. The objective
is the AC objective plus the switching cost when the instance's objective
states `branch_switching_cost`.

Schema definition: `AcOtsSolution`.

| field | type | unit | sign | invariant | if absent |
|---|---|---|---|---|---|
| `instance` | `AcOtsInstance` | | | | required |
| `branch_closed` | array of boolean | | | one per branch; fixed branches unchanged; within the budgets and islanding policy | required |
| `ac_solution` | `AcOpfSolution` | | | solves the fixed-topology problem; open branches carry zero flow | required |

### powerio.SocwrOpfSolution

The PowerModels SOCWR relaxation of an `AcOpfInstance`. Its objective is a
lower bound, and its voltage products make no claim of an AC feasible
phasor.

Schema definition: `SocwrOpfSolution`.

| field | type | unit | sign | invariant | if absent |
|---|---|---|---|---|---|
| `instance` | `AcOpfInstance` | | | | required |
| `termination` | `Termination` | | | | required |
| `residuals` | `Residuals` | | | | required |
| `producer` | string or null | | | | null |
| `values` | `SocwrOpfValues` | | | | required |
| `duals` | `SocwrOpfDuals` | | | | every member null |
| `objective_lower_bound` | float | objective units | | | required |

Schema definition: `SocwrOpfValues`.

| field | type | unit | sign | invariant | if absent |
|---|---|---|---|---|---|
| `bus_voltage_magnitude_squared` | array of float | p.u. squared | | `w[i] = \|V_i\|^2`; one per bus | required |
| `branch_voltage_product_real` | array of float | p.u. squared | | `Re(V_from conj(V_to))`; one per branch | required |
| `branch_voltage_product_imaginary` | array of float | p.u. squared | | `Im(V_from conj(V_to))`; one per branch | required |
| `generator_active_power` | array of float | MW | positive is generation | one per generator | required |
| `generator_reactive_power` | array of float | MVAr | positive is generation | one per generator | required |
| `branch_from_active_flow` | array of float | MW | positive into the branch at the from terminal | one per branch | required |
| `branch_from_reactive_flow` | array of float | MVAr | positive into the branch at the from terminal | one per branch | required |
| `branch_to_active_flow` | array of float | MW | positive into the branch at the to terminal | one per branch | required |
| `branch_to_reactive_flow` | array of float | MVAr | positive into the branch at the to terminal | one per branch | required |
| `three_winding_transformer_terminal_powers` | array of `ThreeWindingTransformerTerminalPower` | | | one per three winding transformer | required |

The four branch flow keys were `branch_from_active_power`,
`branch_from_reactive_power`, `branch_to_active_power`, and
`branch_to_reactive_power` in 0.11; the reader accepts those spellings in a
0.11 document.

Schema definition: `SocwrOpfDuals`.

| field | type | unit | sign | invariant | if absent |
|---|---|---|---|---|---|
| `bus_active_power_marginal` | array of float or null | objective units per MW | | one per bus | null |
| `bus_reactive_power_marginal` | array of float or null | objective units per MVAr | | one per bus | null |
| `branch_from_thermal_limit_multiplier` | array of float or null | objective units per MVA | | one per branch; finite and nonnegative | null |
| `branch_to_thermal_limit_multiplier` | array of float or null | objective units per MVA | | one per branch; finite and nonnegative | null |

### powerio.McAcPfSolution

Terminal columns run in bus table order and, within a bus, in the bus's
stated terminal order. Source columns run in source table order and, within
a source, in its `terminal_map` order.

Schema definition: `McAcPfSolution`.

| field | type | unit | sign | invariant | if absent |
|---|---|---|---|---|---|
| `instance` | `McAcPfInstance` | | | | required |
| `termination` | `Termination` | | | | required |
| `residuals` | `Residuals` | | | | required |
| `producer` | string or null | | | | null |
| `terminal_voltage_magnitude` | array of float | volts | | one per terminal | required |
| `terminal_voltage_angle` | array of float | radians | | one per terminal | required |
| `terminal_current_magnitude` | array of float or null | amperes | | one per terminal | null |
| `terminal_active_power` | array of float or null | watts | positive into the network | one per terminal | null |
| `source_active_injection` | array of float | watts | positive into the network | one per source terminal | required |

### powerio.McAcOpfSolution

`generator_active_power` is per terminal of each generator's `terminal_map`.
A generator's cost and bounds are per coil, and `generator_coil_active_power`
is the dispatch in that layout: a WYE generator has one coil per phase
terminal in `terminal_map` order and none for the neutral; a DELTA generator
on three terminals has the coils from terminal 1 to 2, 2 to 3, and 3 to 1 of
its `terminal_map`; a DELTA or `SINGLE_PHASE` generator on two terminals has
one coil. The two columns differ for a DELTA generator and for a WYE
generator whose neutral voltage is not zero. `generator_coil_active_power` is
written only when the producer reported it, from 0.12.3 on; a release before
0.12.3 refuses a document that states it.

Schema definition: `McAcOpfSolution`.

| field | type | unit | sign | invariant | if absent |
|---|---|---|---|---|---|
| `instance` | `McAcOpfInstance` | | | | required |
| `termination` | `Termination` | | | | required |
| `residuals` | `Residuals` | | | | required |
| `producer` | string or null | | | | null |
| `terminal_voltage_magnitude` | array of float | volts | | one per terminal | required |
| `terminal_voltage_angle` | array of float | radians | | one per terminal | required |
| `terminal_current_magnitude` | array of float or null | amperes | | one per terminal | null |
| `terminal_active_power` | array of float or null | watts | positive into the network | one per terminal | null |
| `source_active_injection` | array of float | watts | positive into the network | one per source terminal | required |
| `generator_active_power` | array of float | watts | positive is generation | one per generator terminal: generator table order, each generator's `terminal_map` order, neutral included | required |
| `generator_coil_active_power` | array of float or null | watts | positive is generation | one per generator coil: generator table order, each generator's coil order | null |
| `objective` | float | objective units | | | required |

### powerio.LinDist3FlowOpfSolution

The value arrays follow the topology and device channel orders fixed by the
embedded instance, independently of a solver's column ordering.

Schema definition: `LinDist3FlowOpfSolution`.

| field | type | unit | sign | invariant | if absent |
|---|---|---|---|---|---|
| `instance` | `LinDist3FlowOpfInstance` | | | | required |
| `termination` | `Termination` | | | | required |
| `residuals` | `Residuals` | | | | required |
| `producer` | string or null | | | | null |
| `values` | `LinDist3FlowOpfValues` | | | physical primal values | required |
| `objective` | float | objective units | | | required |

### powerio.LinDist3FlowPfSolution

The value arrays use the same physical axes and SI conventions as the OPF
solution. Limit checks exist only for a converged point and report retained
line/contact ratings that the fixed-dispatch problem deliberately did not
enforce.

Schema definition: `LinDist3FlowPfSolution`.

| field | type | unit | sign | invariant | if absent |
|---|---|---|---|---|---|
| `instance` | `LinDist3FlowPfInstance` | | | | required |
| `termination` | `Termination` | | | non-converged results have no `limit_checks` | required |
| `residuals` | `Residuals` | | | | required |
| `producer` | string or null | | | | null |
| `values` | `LinDist3FlowOpfValues` | | | physical primal values | required |
| `limit_checks` | array of `LinDist3FlowLimitCheck` | | | identities name retained line conductors | required |

Schema definition: `LinDist3FlowLimitCheck`.

| field | type | unit | sign | invariant | if absent |
|---|---|---|---|---|---|
| `line` | string | | | retained line identity | required |
| `conductor` | nonnegative integer | | | position in that line's conductor order | required |
| `kind` | `line_apparent_power`, `line_current_from`, or `line_current_to` | | | determines whether `value` and `limit` are VA or A | required |
| `value` | float | VA or A | nonnegative | finite | required |
| `limit` | float | VA or A | positive | finite | required |
| `loading_ratio` | float | per unit of limit | nonnegative | equals `value / limit` | required |
| `overloaded` | bool | | | true exactly when `loading_ratio > 1` | required |
| `constraint_enforced` | bool | | | always false for fixed dispatch | required |

Schema definition: `LinDist3FlowOpfValues`.

| field | type | unit | sign | invariant | if absent |
|---|---|---|---|---|---|
| `terminal_voltage_magnitude_squared` | array of float | volts squared | nonnegative | topology node order | required |
| `line_active_power` | array of float | watts | positive from parent to child | topology conductor order | required |
| `line_reactive_power` | array of float | vars | positive from parent to child | topology conductor order | required |
| `generator_active_power` | array of float | watts | positive is generation | generator table and channel order | required |
| `generator_reactive_power` | array of float | vars | positive is generation | generator table and channel order | required |
| `source_active_power` | array of float | watts | positive into the network | source table and terminal-map order | required |
| `source_reactive_power` | array of float | vars | positive into the network | source table and terminal-map order | required |

### powerio.AcScucSolution

The GO Challenge 3 output fields. Every series is `values[t][row]` over the
instance's time points and the corresponding table order; a series a
producer did not supply is empty.

Schema definition: `AcScucSolution`.

| field | type | unit | sign | invariant | if absent |
|---|---|---|---|---|---|
| `instance` | `AcScucInstance` | | | | required |
| `termination` | `Termination` | | | | required |
| `residuals` | `Residuals` | | | | required |
| `producer` | string or null | | | | null |
| `network_outputs` | `ScucNetworkOutputs` | | | | required |
| `device_outputs` | `ScucDeviceOutputs` | | | | required |
| `objective` | float or null | dollars | | | null |

Schema definition: `ScucNetworkOutputs`.

| field | type | unit | sign | invariant | if absent |
|---|---|---|---|---|---|
| `bus_vm` | array of array of float | p.u. | | one row per time point, one per bus | required |
| `bus_va` | array of array of float | radians | | one per bus | required |
| `shunt_step` | array of array of integer | | | one per shunt | required |
| `ac_line_on_status` | array of array of boolean | | | one per AC line | required |
| `transformer_tm` | array of array of float | ratio | | one per two winding transformer | required |
| `transformer_ta` | array of array of float | radians | | one per two winding transformer | required |
| `transformer_on_status` | array of array of boolean | | | one per two winding transformer | required |
| `dc_line_pdc_fr` | array of array of float | p.u. | positive from the from bus to the to bus | one per DC line | `[]` |
| `dc_line_qdc_fr` | array of array of float | p.u. | positive is injected into the from bus | one per DC line | `[]` |
| `dc_line_qdc_to` | array of array of float | p.u. | positive is injected into the to bus | one per DC line | `[]` |

Schema definition: `ScucDeviceOutputs`.

| field | type | unit | sign | invariant | if absent |
|---|---|---|---|---|---|
| `on_status` | array of array of boolean | | | one row per time point, one per device | required |
| `startup_status` | array of array of boolean | | | | required |
| `shutdown_status` | array of array of boolean | | | | required |
| `p_on` | array of array of float | p.u. | positive is production for a producer, consumption for a consumer | | required |
| `q` | array of array of float | p.u. | as `p_on` | | required |
| `p_reg_res_up` | array of array of float | p.u. | | nonnegative | required |
| `p_reg_res_down` | array of array of float | p.u. | | nonnegative | required |
| `p_syn_res` | array of array of float | p.u. | | nonnegative | required |
| `p_nsyn_res` | array of array of float | p.u. | | nonnegative | required |
| `p_ramp_res_up_online` | array of array of float | p.u. | | nonnegative | required |
| `p_ramp_res_up_offline` | array of array of float | p.u. | | nonnegative | required |
| `p_ramp_res_down_online` | array of array of float | p.u. | | nonnegative | required |
| `p_ramp_res_down_offline` | array of array of float | p.u. | | nonnegative | required |
| `q_res_up` | array of array of float | p.u. | | nonnegative | required |
| `q_res_down` | array of array of float | p.u. | | nonnegative | required |

## Module records

The records beside `value` in a `.pio.json` document.
[.pio.json schema](pio-json-schema.md) explains what each one is for; the
tables here list their fields.

Schema definition: `Producer`.

| field | type | unit | sign | invariant | if absent |
|---|---|---|---|---|---|
| `name` | string | | | nonempty, bounded | required |
| `version` | string | | | nonempty, bounded | required |

Schema definition: `SourceDescriptor`.

| field | type | unit | sign | invariant | if absent |
|---|---|---|---|---|---|
| `id` | string | | | unique among `sources`; spans and source map entries name it | required |
| `name` | string | | | a file name, never a local file path | required |
| `byte_length` | integer | bytes | | every span into this source ends at or before it | required |
| `format` | string or null | | | a format token | null |
| `digest` | `Digest` or null | | | | null |

Schema definition: `Digest`.

| field | type | unit | sign | invariant | if absent |
|---|---|---|---|---|---|
| `algorithm` | token `sha256` | | | | required |
| `value` | string | | | 64 lowercase hexadecimal characters | required |

Schema definition: `SourceSpan`.

| field | type | unit | sign | invariant | if absent |
|---|---|---|---|---|---|
| `source` | string | | | names a source `id` | required |
| `byte_start` | integer | bytes into the retained source | | `byte_start <= byte_end <= byte_length` | required |
| `byte_end` | integer | bytes into the retained source | | half open | required |

Schema definition: `SourceMapEntry`.

| field | type | unit | sign | invariant | if absent |
|---|---|---|---|---|---|
| `target` | string | | | an RFC 6901 pointer into `value.data` | required |
| `relation` | token `exact`, `defaulted`, `inferred`, `converted_units`, `aggregated`, `split`, `synthetic`, `transformed`, `retained_extra` | | | | required |
| `spans` | array of `SourceSpan` | | | empty only for `defaulted`, `synthetic`, and `transformed` | `[]` |

Schema definition: `Diagnostic`.

| field | type | unit | sign | invariant | if absent |
|---|---|---|---|---|---|
| `id` | string | | | unique among `diagnostics`; assigned `d0`, `d1`, ... at serialization when a record has none | required |
| `code` | string | | | `NAMESPACE.SCOPE.SPECIFIC` | required |
| `severity` | token `error`, `warning`, `remark`, `note` | | | | required |
| `message` | string | | | one line | required |
| `target` | string or null | | | an RFC 6901 pointer into `value.data` | null |
| `spans` | array of `SourceSpan` | | | the records the finding is about | `[]` |
| `related` | array of string | | | each names a diagnostic `id` in the document | `[]` |
| `details` | object | | | | `{}` |
| `suggested_action` | string or null | | | | null |

Schema definition: `HistoryEntry`.

| field | type | unit | sign | invariant | if absent |
|---|---|---|---|---|---|
| `id` | string | | | unique among `history` | required |
| `kind` | token `parse`, `transform`, `edit`, `repair`, `solve` | | | | required |
| `name` | string | | | the operation | required |
| `input_type` | string or null | | | a structural type name | null |
| `output_type` | string or null | | | a structural type name | null |
| `parameters` | object | | | | `{}` |
| `assumptions` | array of string | | | | `[]` |
| `losses` | array of string | | | | `[]` |
