# powerio-study (consumer prototype)

This directory preserves the deterministic study-DAG validation experiment
from PR #970. It is a workspace-only prototype, not a supported PowerIO
component or a 0.12.6 release artifact.

The compiler checks step identifiers, dependency structure, artifact-kind
compatibility, deterministic topological order, strongly connected cycle
members, and that aggregated contingency stages share one base-case
power-flow node. It accepts either a normalized-network or precomputed
admittance input for a power-flow stage.

The graph is not a reproducible power-system calculation description. It does
not carry or validate the actual PowerIO source, operating point,
specifications, outage definitions, solver settings, or result-to-input
association. Consumers must keep those as explicit PowerIO values and
validate each solution against the exact input instance. The generic operation
vocabulary and execution interface must not be treated as a stable portable
study contract.

The execution harness is experimental: it checks backend output kinds,
releases transient artifacts after their final use, continues independent
branches after a failure, and retains successful contingency outcomes. A
failed dependency is reported for its descendants; it does not erase
successful sibling results.

Run its focused tests with:

```sh
cargo test -p powerio-study
```

The package is marked `publish = false` and is not re-exported by the
`powerio` facade. Revisit publication and facade ownership only after the
consumer experiment and decisions in #982 and #985 are complete.
