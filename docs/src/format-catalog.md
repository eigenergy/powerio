# Format catalog

Choose the token for the file and the electrical model you need. **Read**
means the facade has a reader. **Fresh write** means `emit` has a writer
for at least one supported value. The last column gives the version,
profile or limitation to check before conversion.

The table covers the CLI and a Rust build with `sincal` and `gridfm`.
In Rust, use `powerio::grid_formats()` to discover the current build and
`supports_family` to select a family. The catalog test compares the tokens
and read and write columns with that iterator. The `sincal` feature is on
by default. Enable `gridfm` for Parquet. A token returned by
`resolve_format` alone does not establish that a feature is enabled.

## Grid exchange

| Token | Read | Fresh write | Format and profile |
| --- | --- | --- | --- |
| `matpower` | Yes | Yes | [MATPOWER case files](format-fidelity.md#matpower) |
| `matpower-acdc` | Yes | Yes | [PowerModelsACDC MATPOWER extension](matpower-acdc.md) with explicit DC equipment |
| `psse` | Yes | Yes | [PSS/E RAW](format-fidelity.md#psse) revisions 32–35 in, 33 out |
| `psse34` | Yes | Yes | PSS/E RAW, revision 34 out |
| `psse35` | Yes | Yes | PSS/E RAW, revision 35 out |
| `psse-rawx` | Yes | Yes | PSS/E RAWX 35 |
| `powermodels-json` | Yes | Yes | PowerModels JSON |
| `pandapower-json` | Yes | Yes | [pandapower](format-fidelity.md#pandapower-json) balanced and three-phase input. Fresh output is balanced |
| `pypsa-csv` | Yes | Yes | [PyPSA CSV directories](format-fidelity.md#pypsa-csv-folders), electrical profile |
| `egret-json` | Yes | Yes | [Egret JSON](format-fidelity.md#egret) |
| `powerworld` | Yes | Yes | [PowerWorld AUX](format-fidelity.md#powerworld) |
| `pslf` | Yes | Yes | [GE PSLF EPC](format-fidelity.md#pslf) |
| `xiidm` | Yes | Yes | [PowSyBl XIIDM](format-fidelity.md#xiidm-and-jiidm) 1.0–1.17 in, 1.17 out |
| `jiidm` | Yes | Yes | PowSyBl JIIDM 1.0–1.17 in, 1.17 out |
| `cgmes` | Yes | Yes | [CIM CGMES](format-fidelity.md#cgmes) 2.4.15 and 3.0 in, 3.0 out |
| `ucte` | Yes | Yes | [UCTE-DEF](format-fidelity.md#ucte-def) 2003.09.01 and 2007.05.01 in, 2007.05.01 out |
| `powersystems-json` | Yes | Yes | PowerSystems.jl serialized System data formats 4 and 5 in, 5 out |
| `sienna-json` | Yes | Yes | [SiennaSchemas SystemDocument](sienna.md) 0.1.0–0.4.0 |
| `sienna-0-1-json` | Yes | Yes | SiennaSchemas 0.1.0 output |
| `sienna-0-2-json` | Yes | Yes | SiennaSchemas 0.2.0 output |
| `sienna-0-3-json` | Yes | Yes | SiennaSchemas 0.3.0 output |
| `sienna-0-4-json` | Yes | Yes | SiennaSchemas 0.4.0 output |
| `surge-json` | Yes | Yes | [Surge JSON](format-fidelity.md#surge-json) |
| `ieee-cdf` | Yes | No | [IEEE Common Data Format](format-fidelity.md#ieee-common-data-format) |
| `pwb` | Yes | No | PowerWorld PWB binary cases |
| `opfdata-json` | Yes | No | [DeepMind OPFData](format-fidelity.md#deepmind-opfdata-json) AC OPF solutions |
| `goc3-json` | Yes | Yes | [GO Challenge 3](format-fidelity.md#doe-go-challenge-3-json) problem with optional solution in, complete solution out |
| `sincal-balanced` | Yes | No | [SINCAL](sincal.md) balanced project, explicit selection |
| `sincal-multiconductor` | Yes | No | SINCAL conductor-resolved project, explicit selection |
| `dss` | Yes | Yes | [OpenDSS](distribution.md), fresh output uses fixed controls and written taps |
| `gridlabd` | Yes | Yes | [PNNL GridLAB-D](distribution.md#gridlab-d-profiles-and-projects) GLM projects |
| `gridlabd-arras` | Yes | Yes | Arras GridLAB-D GLM projects |
| `cim-dist` | Yes | Yes | [Distribution CIM](distribution.md#distribution-cim) CIM100 cim17v40, GridAPPS-D profile, directory or document in, document out |
| `pmd-json` | Yes | Yes | PowerModelsDistribution ENGINEERING JSON |
| `pmd-math-json` | Yes | Yes | [PowerModelsDistribution MATHEMATICAL JSON](format-fidelity.md#pmd-mathematical-json) |
| `ravens-json` | Yes | Yes | [MG-RAVENS](format-fidelity.md#mg-ravens-json) balanced and multiconductor profiles |
| `bmopf-json` | Yes | Yes | [BMOPF](distribution.md#bmopf-schema) proposed 0.2.0 schema, older drafts converted on read |
| `gridfm` | Yes | Yes | [GridFM Parquet directories](format-fidelity.md#gridfm-parquet-datasets), use the `gridfm` CLI command to write |

## Other documents

These tokens use `resolve_format` outside the grid iterator.

| Token | Read | Fresh write | Format and profile |
| --- | --- | --- | --- |
| `psse-con` | Yes | Yes | [PSS/E](contingency-files.md) contingency sets |
| `psse-sub` | Yes | Yes | PSS/E subsystem sets |
| `psse-mon` | Yes | Yes | PSS/E monitored element sets |
| `powerworld-pwd` | Yes | No | [PowerWorld display](geo-and-display.md) as a geographic layer |
| `geo-json` | Yes | Yes | PowerIO geographic layer, `.geo.json` |
| `epanet-inp` | Yes | Yes | EPANET water networks, available in Rust and the CLI |

## Replay, storage and electrical checks

* **Source replay.** An unchanged module can reproduce a retained source
  when the target and original profile match. Check for
  `Fidelity::ExactSameFormat`. PyPSA CSV, CGMES and GridFM can replay
  a retained directory. SINCAL supports project replay and has a separate
  experimental Rust writer. A RAW revision change runs a writer. An old
  BMOPF draft is upgraded. [Semantic edits](getting-started.md) must
  detach retained bytes.
* **PowerIO IR.** Use `serialize` and `deserialize` for the
  [supported structural types](ir-reference.md). IR stores typed data
  and provenance without the original file bytes. It has no layout
  for a water network. Re-emission after IR restoration requires a
  fresh writer.
* **Electrical results.** A reader or writer does not imply that
  every model is solver-ready. Review [electrical readiness](electrical-readiness.md),
  diagnostics and the [conversion evidence](conversion-evidence.md).
  Native voltage and admittance checks apply to the tested profile and
  operating state. A fixed-tap OpenDSS snapshot cannot reproduce
  automatic regulator actions.

Python also provides Sienna JSON/HDF5 bundles and PyPSA NetCDF/HDF5
transports. See [Sienna exchange](sienna.md) and
[time series](time-series.md).
