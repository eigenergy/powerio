The unmodified `case-6.m` (3,405 bytes, 74 LF characters) and its license are from [GasModels.jl commit 13912ebb](https://github.com/lanl-ansi/GasModels.jl/tree/13912ebbe35399027b52bcbdc1135dcf4096d77e). The source is [test/data/matgas/case-6.m](https://github.com/lanl-ansi/GasModels.jl/blob/13912ebbe35399027b52bcbdc1135dcf4096d77e/test/data/matgas/case-6.m). See [LICENSE.md](LICENSE.md) for redistribution terms.

SHA-256 of the fixture: `b04a6e8bd9b003aa44a21fae8f25f654fe2f2317b0c3fb2ebf0f32031c90bd8f`.

The integration test checks values obtained with `GasModels.parse_matgas(path)` in GasModels.jl 0.13.5. For the first SI pipe the expected coefficient in bar²/(kg/s)² is `1e-10 / GasModels._calc_pipe_resistance(pipe, 1.0, 1.0, 1.0, data["sound_speed"])`. All five transfers are dispatchable with zero nominal withdrawal. Their ranges and prices remain in the source.
