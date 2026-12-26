# MATGAS parser comparison

In a Julia 1.12 project, use `Pkg.develop(path=...)` with the [GasModels.jl checkout at commit `13912ebb`](https://github.com/lanl-ansi/GasModels.jl/tree/13912ebbe35399027b52bcbdc1135dcf4096d77e) and add `JSON`. Run:

```sh
python evals/matgas/compare.py /path/to/GasModels.jl /path/to/julia-project
```

The runner uses six source cases, four controls and an actual GasModels writer output. It checks values at relative and absolute tolerance 1e-12, exact JSON round trips and refusal IDs. Inputs and results are temporary.
