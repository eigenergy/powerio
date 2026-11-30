# powerio-study

A solver-independent study graph for composing multi-stage power-system
workflows. The compiler validates dependency references, artifact types and
acyclicity, then emits a deterministic topological order. Numerical solvers
remain in their owning crates or external backends; this crate defines the
shared contract between study stages.

The initial operation vocabulary covers network import and normalization,
admittance construction, power flow, optimal power flow, contingency analysis
and contingency aggregation. Independent ready stages are ordered by stable
step ID, making plans reproducible.

This is an orchestration and validation layer, not a numerical solver.
