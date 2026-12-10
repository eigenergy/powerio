# EPANET example networks

`Net1.inp`, `Net2.inp`, and `Net3.inp` are the example networks distributed
with EPANET, copied byte for byte from
[OpenWaterAnalytics/EPANET](https://github.com/OpenWaterAnalytics/EPANET)
`example-networks/` at commit `57d8bd8ad60e89b57f2a1ac591f05c8e13589866`.

The networks come from the EPANET 2.0 distribution by Lewis Rossman (US EPA,
a public domain contribution per the repository's `AUTHORS`); the repository
is licensed under the MIT License, reproduced in `LICENSE`.

- `Net1` — one reservoir, a pump, a tank, nine junctions; 24 h demand pattern.
- `Net2` — a tank-fed network with a fluoride tracer study (no pumps).
- `Net3` — two sources (a lake behind a pump station and a river), two
  pumps, three tanks, controls; the EPANET manual's larger example.
