# PowerModelsACDC MATPOWER extension

PowerIO reads the MATPOWER-extension variant of PowerModelsACDC, including
the baseline PGLib HVDC profile, into
`BalancedNetwork::ac_dc_equivalent()`. Use automatic detection or the explicit
`matpower-acdc` token. An explicit ordinary `matpower` request refuses an
extended case. The parser shares the MATPOWER lexer and ordinary AC reader.

The native JSON variant, based on serialization of the PowerModelsACDC IR
(data dictionaries), is a separate future adapter. It is not implemented by
this profile. Both source formats are distinct from PowerIO's own IR, which
already preserves the imported typed equipment.

The profile accepts `busdc`/`dcbus`, `convdc`/`dcconv`, and
`branchdc`/`dcbranch`. It requires an explicit `dcpol` of 1 or 2 and complete
nonempty topology declarations; `branchdc = []` supports back-to-back stations.
DC buses have eight columns, or nine with the documented `area` header;
branches have nine and converters 34. Headers, when present, must describe
the supported layout. Each AC or DC table must have one literal declaration.
Computed tables, indexed updates and repeated aliases are rejected at their
source locations. Nested MATLAB block comments may contain inactive rows and
delimiters. All numeric fields
must be finite, flags integral 0/1, and references valid even on disabled
records. DC external IDs are positive 32-bit integers in a separate namespace
from AC bus IDs. Source `grid` numbers are metadata, not partitions.

Fresh output uses canonical names and column headers and works after IR
restoration. Unchanged same-profile output echoes the source bytes. An edit
invalidates the retained source through the module's existing edit API. Other output formats
refuse the equipment until an explicit qualified projection is supplied;
the writer cannot replace a meshed grid by independently editable `dcline`s.
Ordinary MATPOWER and aggregate HVDC conventions are unchanged.

## Electrical declarations

The optional COW owner contains DC buses, branches and converter stations.
The power base and pole multiplier belong to the equivalent, which does not
claim to describe physical grounding or return conductors. DC inductance and
capacitance retain their declared based units. A/B/C DC ratings are endpoint
MW limits: zero is zero, not the AC MATPOWER unlimited sentinel.

Converter impedance/filter parameters retain their source AC per-unit
coordinates and the independent converter voltage base. This reader does not
infer an ohmic conversion from the PCC bus base. Disabled transformer, filter
and reactor parameters, all control settings, and both directional loss
coefficients survive IO. LossB/LossC retain the source AC-current conventions;
they are not interpreted as DC-current loss coefficients.

PCC P/Q settings use passive withdrawal, so P_g and Q_g are negated. Valve-side
P/Q capability bounds and the passive DC target Pdcset are retained without
negation. AC target Vtar remains distinct from the bus voltage and numerical
starts. Droop remains the declared pu-voltage/pu-power coefficient; no MW slope
is silently substituted. The importer does not enlarge Imax or select one
loss coefficient. Those are explicit calculation preparation policies.

## Capability and persistence

Typed Rust import, editing, IR and fresh export are supported. Coupled PF/OPF
and the full converter station preparation are subsequent work. Existing
PF/OPF constructors, normalization and AC-only numerical preparation refuse
nonempty equivalent equipment before generator-only supply filtering.
Automatic island-reference assignment reports an error and leaves it unchanged.
AC graph inspection still describes the AC graph, not DC connectivity.

Clone/COW preserves the owner. Bus remapping updates converter PCC references.
An explicit AC subset keeps the DC buses and branches and removes stations
whose PCC is outside the retained AC buses; it does not establish DC
feasibility. Explicit de-energization disables affected stations. Automatic
pass-through reduction preserves station buses. Fresh export refuses different
AC/equivalent MVA bases until a qualified rebasing operation is available.

IR 0.12.6 wraps every network that declares this equivalent in a
`"powerio.BalancedAcDcNetwork"` record. Its `value.network` holds the ordinary
balanced network and `value.equipment` holds the DC declarations. The same
record appears inside operating points, time series and scenarios. Readers
that predate the tag reject the record because it has no bare network fields.
Ordinary networks retain their published representation.

No new C ABI symbols or Julia wrapper release is included. Existing parse/IR
transport surfaces retain the value, but typed C/Python/Julia equipment access
and coupled calculation support are not claimed by this Rust IO milestone.
TNEP, switching, additional electrical tables, type-4 droop requiring Pacset,
and unqualified layouts are refused. LCC declarations are retained; no LCC
calculation is implied.

## Validation

The pinned `evals/validation/acdc` harness checks the whole electrical case,
including AC topology, generators, costs, limits, taps and statuses, after
PowerIO IR restoration and fresh MATPOWER-extension output. File provenance
and previous solve duals are excluded explicitly and recorded; electrical
input fields are not excluded. Source and effective preprocessing data are
saved separately.

The harness also solves original and reconstructed cases with the same pinned
PowerModelsACDC ACP formulation and Ipopt settings. It checks feasibility,
objective agreement, and each solved point against the other model's constraints
and variable bounds. PF states, converter P/Q, DC flows and losses are compared.
OPF state differences are recorded; multiple optima need not have identical
dispatch. These checks qualify the importer/exporter, not a PowerIO or Tellegen
coupled solver. The native-equation and parameter-variation work is recorded in
`evals/validation/acdc/FOLLOW_UP.md` for mathematical-model development.
