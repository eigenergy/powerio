# AC power flow and admittance after format conversion

[Measured results and full matrix](RESULTS.md)

For each input file, compare three files after one round trip:

| File | How it is obtained | Which tool reads it for the comparison |
| --- | --- | --- |
| Original | The reference file in its original format | A solver that reads that format |
| Converted | PowerIO reads the original and writes the selected output format | A solver that reads the output format |
| Converted back | PowerIO reads the converted file and writes the original format | The solver used for the original file |

The matrix reports all three pairwise comparisons. For example, MATPOWER
solves the original case14 and the file converted back from Egret. Egret solves
the intermediate JSON file. Agreement after converting back alone can miss an
error that affected the intermediate file. This is a numerical application of
[translation validation](https://weizmann.esploro.exlibrisgroup.com/esploro/outputs/conferenceProceeding/Translation-validation/993262143603596).
This checks a specific conversion on a specific case and operating point. Run
it after changing a reader, writer, or the intermediate representation.

There are two additional file checks. One asks PowerIO to recover the original
files exactly. The other asks PowerIO to write a new case from the grid data it
parsed, then compares the grid data after reading the new files. The second
check compares fields in the parsed data, so it can flag changed names, defaults,
or metadata even when the power flow agrees. The returned file can be formatted
differently from the original. The power flow comparison uses numerical results.

## Reference cases and tools

[corpus.json](corpus.json) lists one reference case per format or profile,
including where an input still needs to be found. The initial cases include the
vendored MATPOWER case14 and IEEE 13-bus OpenDSS files and the upstream MG-RAVENS
three-bus example. The benchmark keeps downloads and generated files under
`target/`. The report records the source file hashes, solver versions, and Git
revision. Cross-format comparisons stay within the same electrical model family.
The first snapshot is used where a format stores a series.

Independent tools include MATPOWER in GNU Octave, Egret with Ipopt, PowerModels,
PowSybl, Surge, pandapower, PyPSA, PowerFlows, OpenDSS, and
PowerModelsDistribution, PNNL GridLAB-D, LightSim2Grid, and Tellegen. PowSybl also reads PSS/E
RAW and RAWX files. PNNL GridLAB-D reads the GLM syntax it shares with Arras.
The Linux workflow uses the official GridLAB-D 5.3.0 executable. The default
local setup uses the GridLAB-D 6.0.0 Python package. Set `GRIDLABD_BIN` to
use an installed executable and record that version in the report.
The report identifies both file readers in every comparison. If a format
has no configured independent reader, PowerModels can solve a balanced
network exported by PowerIO and Tellegen can solve a multiconductor network
parsed by PowerIO. These comparisons check the resulting electrical model.
They count separately from comparisons that use independent readers for
both files. Tellegen's BMOPF reader also uses PowerIO.
LightSim2Grid uses pandapower's file reader and admittance. Its additional
comparison checks the AC power flow solution.

The MG-RAVENS example uses the nominal demand in its three load records.
Tellegen solves a copy of the parsed model with the example's load schedule
disabled for this static comparison. The results also compare its nine
physical phase nodes with the upstream OpenDSS example at the same nominal
demand. The original file and the files written for the conversion tests
retain their respective schedules. PowerIO reads all three inputs. The
benchmark resolves each load's active and reactive multipliers by name and
checks their times and samples across all three comparisons. Missing
references, invalid samples and unknown controls fail this static check.

CI requires agreement on all 12 node voltages and angles for that BMOPF
round trip. MATPOWER case14 must preserve voltage, angle and admittance
on all 14 buses through XIIDM, JIIDM, PSS/E RAW 33 and 35, RAWX, Egret
and PowerModels. RAW 34 and CGMES have the same requirement on return to
MATPOWER. The two other CGMES directions must preserve admittance.

### Release checks

The report separates exact original file recovery, fields changed on
fresh write and readback, and independent electrical results. The two
[seed cases](../validation/native-fidelity.md) have pinned SHA-256 digests
and a fixed number of applicable electrical checks. Missing comparisons
reduce measured coverage. `report.json` records each residual and limit
in `seed_checks`. The summary also gives the number of checks that passed.

* PyPSA must recover all twelve original files byte for byte.
* Fresh MATPOWER case14 must preserve both voltage quantities, active and
  reactive flow on 20 branches and admittance. Doubling branch 1–2
  reactance must fail the admittance test.
* Fresh IEEE 13-bus OpenDSS export represents a fixed snapshot. The
  benchmark disables controls on a copy of the original **before** its
  first solve. It checks voltage magnitude and admittance over all 41
  labelled nodes and active and reactive flow for 38 branch pairs.
  The fifth metric, voltage angle, misses the 5.73e-8 degree tolerance in
  the pilot. It counts as a failure in the score. An absent measurement
  or a difference above 1.58e-7 degrees also blocks the run. Setting the
  second tap of Reg1 to 1.05 in a second copy must fail the voltage and
  admittance checks. The emitted deck is unchanged in both tests.
  A separate control moves the twelve emitted line declarations after the
  capacitors, as in the original. Every statement is unchanged. The
  671–692 switch has a series resistance of 1e-7 ohm and the nodal matrix
  has a condition number near 2e8. Assembly order affects roundoff. The
  reordered solve must pass all five tolerances. It cannot raise the score.
* Replaying automatic regulator actions is unsupported in a fresh file.
  The original controlled-source comparison stays in `direct`. Its
  v0.12.7 discrepancy of 137.63 V remains visible and bounded. A voltage
  difference requires diagnostics for all three omitted controls.

The [v0.12.7 run](https://github.com/eigenergy/powerio/actions/runs/49923381545)
covered 40 profiles, 37 available inputs, 25 solved sources, 905 voltage
comparisons, 619 pairs with independent readers and 860 admittance comparisons.
[The IIDM element maps](https://github.com/eigenergy/powerio/actions/runs/50940780505)
raise the last three floors to **919, 631 and 874**. For both XIIDM and
JIIDM, require full agreement on PowerModels case30 and Egret case14 in
both the direct and target-to-return comparisons. The direct OPFData check
requires numerical agreement and shares a reader. Surge case14 requires
admittance agreement. Its four voltage and power comparisons still differ,
by up to 4.3641e-7 pu, 0.00042921 degrees, 0.003945 MW and 0.001591 MVAr.
The gate bounds each discrepancy and checks its reported status.

Surge 0.1.9 distributes the balancing mismatch by default. PowSyBl uses
single-slack balancing here. Run Surge again on the original and each
returned file with `distributed_slack=False`. Keep the original solves in
the matrix and require all five metrics to agree on 14 nodes and 20
branches in each of the four controls. Both solvers still read their
own files. The control changes only the balancing policy.

Auxiliary checks such as the fixed-tap test do not count toward those
floors. Pass `--previous path/to/report.json` to
**both** `benchmark.py` and `check_coverage.py` for a release comparison.
CI requires a successful main report. It tries the base commit first,
then earlier main pushes if that run is pending or its artifact has expired.
Compare separately against the last published release at candidate freeze.

The gate rejects lost coverage or agreement on any comparison and larger
residuals above tolerance. For an already failing metric, relative changes
up to one part per million allow for solver roundoff. Pass tolerances stay
fixed. Review input hashes in `changes.json`, including generated metadata,
and requalify any change to solver versions, settings or tolerances before
replacing a baseline.

For the IEEE 13-bus OpenDSS write, PowerModelsDistribution (PMD) also
solves the [0.12.7 deck](../../tests/data/dist/opendss/ieee13-v0.12.7/)
and a copy with the second winding of Reg1 changed from 1.00 to 1.05.
All three solves use the same PMD process and source solution. The tap
change must be detected in magnitude and angle on the 41-node comparison.
The report keeps the hashes, CPU, Julia and BLAS settings and both raw
comparisons. `solutions.json` retains the individual voltage vectors.

The original source solve alone varied by 5.56e-8 V between two Linux
runs of the same revision ([#1073](https://github.com/eigenergy/powerio/issues/1073)).
For the two already differing PMD voltage metrics, compare against the
same-run release residual when both writers produced the release bytes
and PMD returned exactly the same voltage vectors. The release solve
must stay within the measured Linux and macOS maxima. A report without
output hashes can qualify only with the measured residual pair from
0.12.7 or main at `64b90054`. Keep any increase in `changes.json` and
the CI log. Changed outputs use the usual historical comparison. Both
raw statuses and the separate OpenDSS comparison with controls enabled
remain visible.

PowerSystems runs all requests in one Julia process. Its ten-minute
budget includes PowerFlows compilation on a cold runner. If the batch
times out, every request is unavailable and the coverage gate fails.

The full electrical job runs on main, manual dispatch and changes to its
inputs. The ordinary conversion matrix gate also runs for lockfile changes.

Branch flow errors use only uniquely matched endpoint pairs. The report
lists excluded parallel pairs and circuit counts on both sides. Missing
measurements and unequal multiplicities still give incomplete coverage.

PowerSystems can assign a new number to an existing bus on return. The
comparison uses a complete one-to-one name mapping when available, including
the geographical name retained in the input. PyPSA mixed labels are names
even when an individual label looks numeric. For a conversion through UCTE,
match the complete set of retained or generated node codes, then use the
return writer's map keyed by the intermediate bus UIDs or the preserved
codes in the returned network. An ambiguous join leaves the comparison
unavailable even if both files use the same numbers.

For the MG-RAVENS to OpenDSS route
the benchmark requires the same nine physical phases as the upstream case.
OpenDSS represents the internal source impedance in the circuit. A static
projection without profiles can still yield voltages, and missing schedules
are reported independently. A dangling reference remains an error.

A comparison can be unavailable because the reference file, a solver, or a
reliable way to match the buses is missing. The matrix also reports cases that
PowerIO could not convert or that the solver accepted but could not solve.
Success requires all reported quantities to be available and within their limits.

## Numerical comparisons

- Bus voltage magnitude uses a maximum absolute difference of 1e-9 per unit
  for transmission and 0.001 V for OpenDSS conductor voltages. Voltage angles
  are compared within 1e-9 radians after subtracting one common reference
  angle per comparison. For multiple islands, the angle comparison is marked
  unavailable until the solver results identify matching islands.
- Branch active and reactive power at both ends use limits of 1e-7 MW and
  1e-7 Mvar. Branches must have unambiguous endpoints. The report counts the
  branches compared and records the worst difference. Parallel branches with
  no shared identity do not count as compared.
- The admittance comparison is the relative matrix 2-norm,
  `||Y_output − Y_reference||₂ / ||Y_reference||₂`, with a limit of 1e-9.
  It uses solver matrices aligned by bus or conductor label. Per-unit
  matrices on different system MVA bases are rescaled to the reference.
  OpenDSS's matrix is its `SystemY` after solving, which includes source and
  load contributions. It is compared only with another OpenDSS `SystemY`.
  PowSybl's matrix is assembled from the solver's internal network dump.
  The harness checks the branch stamps against the terminal powers PowSybl
  calculates at the solved voltages. If PowSybl overwrites an island's dump,
  the harness requests it separately when its voltage levels and connected
  equipment are entirely within that island. PowerModelsDistribution's `Y0` excludes
  generator and load contributions and is converted to siemens using the
  voltage base for each node.
- Voltage limits, controls, and operating modes are part of a case. The
  benchmark records tool results and their differences. For transmission,
  tools with an option to disable reactive limit enforcement use it. The
  tools can still differ in defaults, controls and models. The results record
  those differences for investigation.

## Run the benchmark

Run from the repository root with Python 3.12. Install GNU Octave, Ipopt,
Zstandard, and Julia separately.
With Conda on macOS, set `OCTAVE_HOME` to the Octave environment directory if
Octave needs it. The Surge wheel on macOS also needs SuiteSparse libraries.

```sh
cargo build --locked -p powerio-cli
python3.12 -m venv .venv-power-flow
.venv-power-flow/bin/python -m pip install -r evals/power-flow/requirements.txt
julia --startup-file=no --project=evals/validation -e 'using Pkg; Pkg.instantiate()'
julia --startup-file=no --project=powerio-dist/tools/pmd -e 'using Pkg; Pkg.instantiate()'
julia --startup-file=no --project=target/pf-julia-powersystems -e 'using Pkg; Pkg.add([PackageSpec(name="PowerSystems", version="5.12.5"), PackageSpec(name="PowerFlows", version="0.25.5"), PackageSpec(name="JSON")])'
.venv-power-flow/bin/python evals/power-flow/prepare_corpus.py \
  --powersystems-project target/pf-julia-powersystems
export MATPOWER_PATH="$PWD/target/ac-power-flow-corpus/matpower-8.1"
bash evals/power-flow/install_matpower.sh
export PMD_PROJECT="$PWD/powerio-dist/tools/pmd"
export POWERSYSTEMS_PROJECT="$PWD/target/pf-julia-powersystems"
export TELLEGEN=/path/to/tellegen
.venv-power-flow/bin/python evals/power-flow/benchmark.py --output target/power-flow-report
.venv-power-flow/bin/python evals/power-flow/check_coverage.py target/power-flow-report/report.json
```

The GitHub Conversion Matrix workflow builds Tellegen at
`7f7551b1839695165e86183969ef918a093856ba`. To use the same version locally,
check out that commit and run `cargo build --locked -p tellegen-cli` from its
repository, then point `TELLEGEN` at the resulting executable.

Each invocation keeps its converted files and solver inputs in a fresh
`run-*` subdirectory. The report files at the output root describe the
latest completed run. Pass `--previous` to regenerate `changes.json`.

Open `target/power-flow-report/matrix.md` for the matrix. The detailed
`report.json` includes the numerical differences, changed grid fields, input
hashes, and conversion warnings. `solutions.json` records the measured values.
`measured-differences.json` lists the checks outside tolerance with their
conversion diagnostics and changed grid fields.
To examine one conversion after changing PowerIO, rebuild it and run:

```sh
.venv-power-flow/bin/python evals/power-flow/benchmark.py \
  --source matpower-case14 --target egret-json \
  --output target/power-flow-after --previous target/power-flow-report/report.json
```

Use `changes.json` to see which measurements changed and which stopped
running. Since this second command selects a single cell, the comparison will
also show the cells that were left out. Use the same cases and target formats
in both runs when comparing code revisions.

Use `--merge-buses switches` or `--merge-buses exact` to test PowerIO's bus
merging during the forward balanced conversion. Use `--missing-gen-cost
quadratic --default-gen-cost 0.01,2,0` to check the generated files with that
cost policy. The report records these options. A topology change can prevent
node-by-node comparison when there is no one-to-one bus correspondence.

GitHub also adds the electrical results to the existing Conversion Matrix PR
comment. Download its evidence from the link in the comment. The workflow includes
`changes.json` with the previous main revision for comparison. Use the named differences and the conversion diagnostics to
pick a reader, writer, or model change to test. A second run then shows any
new differences or checks that stopped running.
