# powerio-gas

The typed gas network records junctions, directed equipment, receipts, and an
optional schedule. Rates are kg/s in case orientation, pressure is bar absolute,
and inventory is kg. The explicit JSON reader retains source provenance in a
typed PowerIO module. Gas case handling stays separate from the electrical
facade and its portable value registry.

The explicit MATGAS reader handles numeric, fixed-topology SI snapshots and
per-unit cases with explicit SI bases. Supply nominations are preserved.
Unsupported tables and omitted shaft power produce diagnostics. The reader
does not execute MATLAB or choose a reference pressure for an unanchored case.
