# WaterModels.jl test networks

Copied byte for byte from
[lanl-ansi/WaterModels.jl](https://github.com/lanl-ansi/WaterModels.jl) at
commit `3f56ea01bef4b6c71c75993bc287b5f07b1d5394`:

- `snapshot/` and `multinetwork/` — `test/data/epanet/{snapshot,multinetwork}`,
  every file under 20 KB (the larger `balerma.inp` and `klmod.inp` are not
  vendored). Each isolates one component: a pipe under Hazen-Williams or
  Darcy-Weisbach, LPS or GPM units, a negative demand, a PRV, a check valve,
  a shutoff valve by status or control, a short pipe, a tank, one or several
  pumps, an efficiency curve; three files exercise the reader's handling of a
  bad section, no sections, and a leading comment.
- `examples/` — `examples/data/epanet/shamir.inp` (the Shamir design
  network) and `van_zyl.inp` (the van Zyl pump scheduling network).

Copyright (c) 2016, Triad National Security, LLC; distributed under the
BSD-3-Clause-style license reproduced in `LICENSE.md`, whose notice
redistributions must retain.
