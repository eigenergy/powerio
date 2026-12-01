# powerio-study

A solver-independent study graph for composing multi-stage power-system
workflows. The compiler validates dependency references, artifact types,
input cardinality and acyclicity, then emits a deterministic topological
order. Numerical solvers remain in their owning crates or external backends;
this crate defines the shared interface between study stages.

## Build a study

```rust
use powerio_study::{StudyOperation, StudyPlan};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut plan = StudyPlan::new();
    plan.add_step("import", StudyOperation::ImportNetwork, vec![])?;
    plan.add_step(
        "normalize",
        StudyOperation::NormalizeNetwork,
        vec!["import".into()],
    )?;
    plan.add_step(
        "admittance",
        StudyOperation::BuildAdmittance,
        vec!["normalize".into()],
    )?;
    plan.add_step(
        "power-flow",
        StudyOperation::SolvePowerFlow,
        vec!["admittance".into()],
    )?;

    let compiled = plan.compile()?;
    assert_eq!(compiled.len(), 4);
    Ok(())
}
```

## Execute with a backend

Implement `StudyBackend` for the numerical engine that owns the operations.
For each compiled step, the orchestrator passes the step definition and the
artifacts returned by its declared dependencies. The backend returns the
step's output artifact or an error; execution stops at the first backend
failure and reports the associated step ID.

The initial operation vocabulary covers network import and normalization,
admittance construction, power flow, optimal power flow, contingency analysis
and contingency aggregation. Independent ready stages are ordered by stable
step ID, making plans reproducible.

## Validation boundary

Compilation checks the graph structure before execution, including unknown
dependencies, duplicate or self dependencies, artifact-type mismatches,
input cardinality, inconsistent deserialized step IDs and cycles. It does
not validate numerical model data, solver convergence, or the physical
correctness of backend results.

This crate is an orchestration and validation layer, not a numerical solver.
