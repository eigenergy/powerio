# Reference buses and balancing sources

PowerIO currently has one bus designation, `BusType::Ref`. Treat it as the
network's **voltage-angle reference**, not proof that an in-service generator
can balance active power. The typed generator table remains the source of truth
for generator-backed supply. This distinction matters because exchange formats
do not all encode the two roles the same way.

## Current format mappings

| Format | Source representation | PowerIO mapping / caveat |
| --- | --- | --- |
| MATPOWER | Bus type 3 denotes the reference/slack bus; generators are separate rows. | Bus type 3 maps to `Ref`; generator rows map independently. A type-3 bus without a generator can be represented, but may not be solvable by a downstream power-flow solver. |
| PSS/E RAW | Bus type 3 identifies the swing bus; generator data is carried in separate machine records, and the RAW convention requires a machine record for type-2/type-3 buses. | The reader maps the swing designation to `Ref` and reads machine records separately. A type-3 bus without a machine is not a valid PSS/E RAW case; this is a source-format constraint, not a universal PowerIO invariant. |
| pandapower | `gen.slack` and `ext_grid` represent balancing/slack equipment. | A slack `gen` or `ext_grid` sets the bus to `Ref`; `ext_grid` rows also map to PowerIO generators. On write, a `Ref` bus with no generator gets a synthesized zero-output `ext_grid`, because pandapower needs a slack element. The writer emits a diagnostic: on read-back, the synthesized element becomes a generator. |
| CIM CGMES | Reference priority is carried on synchronous-machine/reference-related equipment rather than solely as a MATPOWER bus code. | The balanced model currently has no separate typed reference-priority field. Any mapping to `BusType::Ref` is therefore a projection; round-trip fidelity depends on retained source data and the specific CIM profile. |
| PowerSystems.jl | Distinguishes reference-bus (`REF`) and slack-source (`SLACK`) concepts. | The adapter currently maps both spellings to `BusType::Ref`; when it reads `SLACK`, it emits `READ.SIENNA.RETAINED_SOURCE_ONLY`. Unchanged source replay preserves the original `SLACK` spelling, but fresh PowerSystems output writes `REF`. The typed model does not retain the distinction independently, so a fresh projection is explicitly lossy. |

## Island behavior

- `IslandReferencePolicy::Stated` preserves the reference designation
  in the supplied model. It does not certify that the island has an
  active-power balancing source.
- `IslandReferencePolicy::DesignateMissing` keeps every stated reference,
  including an angle-only reference on a supplied island, and designates the
  largest-`pmax` in-service generator bus only when a supplied island has no
  stated reference.
- `IslandReferencePolicy::DesignateMissingSupplied` keeps every stated
  reference that hosts an in-service generator, demotes generator-less
  references, and designates the largest-`pmax` in-service generator bus
  when a supplied island has no remaining reference.
- `IslandReferencePolicy::PerIsland` is the strict solver-readiness policy:
  it requires exactly one generator-backed reference per supplied island,
  selecting the largest-`pmax` generator when needed and demoting other
  references.
- All three non-default assignment policies de-energize islands with no
  in-service generator. A reference-only island is therefore retained under
  `Stated`, but de-energized under the other policies.
- Normalization keeps stated references under `Stated`,
  `DesignateMissing`, and `DesignateMissingSupplied`; `PerIsland`
  applies its generator-backed one-reference-per-island rule.
- `Island::is_supplied()` reports whether the island has an in-service
  generator; it is not a test for whether a reference bus is designated.

## Proposed 1.0 contract

The following is a format-neutral contract for review; it is not a claim that
the current public model already carries all of these properties.

- Keep one independent angle datum per connected AC island for formulations
  that require it. Angle grounding says nothing by itself about the island's
  ability to balance active power.
- Represent balancing participation by equipment identity, including each
  participant's eligibility and participation weight. Do not infer the
  participating equipment or its contribution from the reference-bus marker.
- Treat area-interchange slack as a separate relation from both angle
  grounding and equipment-level balancing participation.
- Where redispatch is required, require a named balancing source or an
  explicit external-supply model. A grounded matrix alone is not evidence
  that power balance can be achieved.
- If an island has an angle reference but no eligible balancing source or
  external-supply model, report a solver-readiness finding. Preserve the
  angle reference and load in the supplied model; do not silently remove
  either as a side effect of checking readiness.
- Keep de-energization as an explicit transformation with its own report.
  It must not be an implicit consequence of parsing or merely discovering
  that an island lacks a balancing participant.

The existing `Stated`, `DesignateMissing`, `DesignateMissingSupplied`,
and `PerIsland` assignment policies retain their documented, distinct
normalization semantics. They are reference-assignment policies, not a
replacement for the proposed equipment-level balancing-participation model.

## Projection rule

Readers should preserve source reference designation and source equipment
records independently whenever the source format allows it. Writers should
project the typed model into the target format's required convention and emit a
diagnostic when that projection synthesizes or loses a balancing-source
distinction. In particular, a target that requires a slack element may need a
synthetic element; that synthetic record must not be mistaken for a source
generator in the original model.

A future additive model change may represent angle-reference designation and
balancing-source role as separate typed properties. This change documents the
current contract and locks down island behavior without introducing a breaking
public struct-field change.
