The unmodified `case-6.m` (3,405 bytes, 74 LF characters) and its license are from [GasModels.jl commit 13912ebb](https://github.com/lanl-ansi/GasModels.jl/tree/13912ebbe35399027b52bcbdc1135dcf4096d77e). The source is [test/data/matgas/case-6.m](https://github.com/lanl-ansi/GasModels.jl/blob/13912ebbe35399027b52bcbdc1135dcf4096d77e/test/data/matgas/case-6.m). See [LICENSE.md](LICENSE.md) for redistribution terms.

SHA-256 of the fixture: `b04a6e8bd9b003aa44a21fae8f25f654fe2f2317b0c3fb2ebf0f32031c90bd8f`.

The integration test checks values obtained with `GasModels.parse_matgas(path)` in GasModels.jl 0.13.5. For the first SI pipe the expected coefficient in bar²/(kg/s)² is `1e-10 / GasModels._calc_pipe_resistance(pipe, 1.0, 1.0, 1.0, data["sound_speed"])`. All five transfers are dispatchable with zero nominal withdrawal. Their ranges, nominations and prices are checked individually in the typed projection.

Reproduce these results with the [evaluation runner](../../../../evals/matgas/README.md), Julia 1.12.6, and the pinned source above. `GasModels.parse_matgas` read each original file. For a successful PowerIO projection, the comparison checked node IDs, endpoint orientation, absolute pressures after equipment bounds, pipe coefficients, compressor limits, and the bounds, nominations, dispatch flags and prices of active terminals. Each accepted case also retained its original bytes and round-tripped through gas JSON.

| Original case | PowerIO result |
| --- | --- |
| `case-6.m` | 6 junctions, 4 pipes, 2 compressors. All five transfer nominations are zero. Their upper bounds are 30, 40, 20, 30 and 10 kg/s. All four pipe coefficients matched the Julia reference exactly in this run. |
| `gaslib-40-E.m` | 40 junctions, 39 pipes, 6 compressors. Maximum relative pipe-coefficient difference was 5.59e-16. |
| `direction.m` | Refused the active resistor connecting junctions 1 and 42. |
| `case-6-ne.m` | Refused the active expansion pipes and compressors. |
| `case-6-storage.m` | Refused the active storage row. |
| `A1.m` | Refused the active expansion pipes. Its zero minimum junction pressures are also outside the current gas schema. |

Four additional controls tested individual conversions. Removing the stated sound speed from a copy of `gaslib-40-E.m` exercised the fallback on all 39 pipes (maximum relative difference 6.26e-16). A copy of `direction.m` with its resistor removed, an inactive valve added and an explicit regulator direction flag exercised status filtering and the direction diagnostic. Equivalent SI and explicitly based per-unit transfer inputs produced the same signed interval of −8 to +10 kg/s, zero nomination, bid of 3 and offer of 2 currency/kg. The Rust interval test covers zero, forward and reverse flow at two durations. All comparisons concern the parser and its projection into the proposed schema.
