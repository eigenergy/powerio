# Changelog

## Unreleased

- PyPSA CSV lines with a `type` take r, x and b from `line_types.csv` or from
  PyPSA's standard types. They were read with the r, x and b of their row,
  which PyPSA leaves out, so the impedance was zero. An unknown type is
  reported.
- PyPSA CSV transformers have the admittance that PyPSA calculates: `type`,
  the T model and `tap_side` are read, and half of the shunt stands at each
  end. The writer states the shunt of both ends.

## 0.12.10

- Python now shows the direct path form `powerio.parse("case.m")` in its
  signature and help. PowerSystems JSON exports give duplicate component
  names unique keys within each type and report each rename (#1132, #1135).
- PSS/E RAW and RAWX accept a fixed three-winding transformer when its
  only missing bus is on the open winding. The reader reports the
  two-winding equivalent. Replay preserves the original record (#1056, #1135).
- PowerIO IR now writes compact JSON and still reads indented files
  (#1130, #1131, @frederikgeth). Repeated DC, AC Jacobian and GridFM
  calculations reuse unchanged network inputs (#14, #1076, #1131).
- Rust DC solvers can borrow the grounded matrix and its row mapping and
  calculate just the right hand side after an injection update
  (#1126, @BurhanAbdullah).
- PyPSA NetCDF and HDF5 exports now import the network once per time series.
  Sienna bundles store numeric arrays as base64 in IR. Older lists still
  load. Use an updated wheel to export new arrays (#1133, #1134).
- Sienna and PowerSystems imports keep fewer duplicate electrical fields
  in IR. Read electrical values from the typed network. Source-only fields
  and associations stay in the module. Older IR files with full documents
  still load (#824, #1136).
- Rust and Python users can query source properties across unpacked CIM
  profiles and write them back with the read-only `CimProfiles` view
  (#848, #1138).
- CGMES reads and fresh exports run faster on flat XML. The electrical
  converter still accepts the broader CGMES syntax (#848, #1137).
- BMOPF reads older drafts with fewer allocations and looks up regulator
  voltages by bus. PowerModels and egret JSON also use fewer allocations
  for named rating sets. The meaning of zero and unlimited ratings stays
  the same in each format (#848, #1127, #1142, @BurhanAbdullah).

## 0.12.9

- PowerIO IR reads and writes skip a second JSON copy when all source map
  and diagnostic targets refer to the whole case. This lowers peak memory
  when reading large cases (#1128, #1129, @klamike, @frederikgeth).
- PSLF EPC, PSS/E RAW 34 and 35, and RAWX 35 readers retain bus locations
  from source coordinates and substation assignments (#1118, @klamike).
- Sparse matrices with more than 2³² possible positions can now be
  assembled on 32-bit targets such as WebAssembly without overflowing
  a 32-bit coordinate key (#1119, @klamike).
- PyPSA voltage-only imports now store operating point angles in radians.
  Reimport affected source files. Python keeps solved voltages across
  snapshots when writing PyPSA NetCDF and HDF5 (#1124).
- Balanced SINCAL line currents now reach PowerModels JSON in per unit
  when both terminal voltages are known, positive and equal (#841, #1125).
- On macOS, C clients can link the packaged library with an application
  runpath. The library now identifies itself as `@rpath/libpowerio_capi.dylib`
  on both Apple Silicon and Intel (#1117, #1120). Relink existing clients
  that recorded the build machine's absolute library path.
- Rust applications that use SINCAL and pin `rusqlite` 0.43 need to align
  their SQLite dependencies with `rusqlite` 0.44. Applications without
  SINCAL can disable the default feature (#1116).
- The DYR guide lists all 12 typed models and explains which checks
  link models to generators (#958, #1123).

## 0.12.8

### Network identity and units

- AC Jacobian refresh rejects a changed bus order, admittance inputs or
  incompatible power injection before changing the cached matrix (#1026).
- A cached balanced index now rebuilds its bus order, load, shunt and HVDC
  totals after the network changes (#1038).
- Scenario lookup follows whole-entry edits and reordering. Construction and
  IR writing check nested time-series types. IR writing also checks ID
  uniqueness and probabilities (#1025).
- IR writing keeps initial-point values with their bus, device or terminal IDs
  when orders differ. It rejects incompatible identities before writing
  (#1045).
- DC power flow serialization refuses explicit specifications that the network
  cannot reproduce. Store the AC instance to retain its boundary conditions
  (#1049).
- Fresh exchange writes of normalized networks restore physical powers and
  angles. Repeated normalization keeps the units unchanged (#1046).
- PowerModels converts branch, switch and storage current limits to the output
  base. Typed fields retain the source units. Unsupported conversions emit a
  diagnostic (#1040).
- A shared format check tracks which writers lose a zero thermal limit. Zero
  still means a zero bound and infinity means unbounded, independently of
  equipment status (#1106).
- DC power flow and C bus specifications report MW and degrees for normalized
  inputs. Typed edits convert powers and phase shifts to the destination
  units. Rust AC instances expose `physical_specification` (#1048).
- The editing guide shows how to invalidate retained bytes with `value_mut` or
  `stage_edit`. Use `map_value` only when the original source still represents
  the result (#1028).

### Transmission and interchange

- Pandapower reverse and zero DC transfers preserve the power flow losses, bus
  order and directional limits. Lossy links report the distinct native OPF
  constraint (#843).
- Offline pandapower generators and external grids no longer set a bus to PV
  or slack. A later PV row leaves a shared pandapower or PyPSA slack in place.
  PowerWorld export keeps the AVR setting of disconnected machines (#1039).
- An unavailable PowerModels switch cannot join its buses. Fresh writes
  include both availability and contact position (#1085).
- Fresh exports report unsupported storage current limits and Sienna branch
  current limits. Surge output respects edits that clear a storage limit
  (#1086).
- CGMES reads and writes angle references per AC island. Missing and competing
  references produce diagnostics (#1036).
- PowerSystems and Sienna report when `SLACK` maps to the same bus role as
  `REF`. Source replay preserves the spelling. Fresh output writes `REF` for
  an available reference bus (#713, Burhan Abdullah in #1065).
- PowerSystems writes edited native curves with optional inputs and absent
  import or export offers. A stated zero stays zero (#1101).
- An explicit PowerSystems `nothing` leaves a source's reactive power
  unbounded. The omitted field still defaults to zero. Sienna export diagnoses
  reactive limits that `Source` and `RenewableNonDispatch` cannot represent
  (#1099).
- XIIDM and JIIDM export add voltage levels for buses missing from a partial
  substation hierarchy, keeping their generators and branches connected
  (#837).
- XIIDM and JIIDM element maps identify the emitted bus, line, transformer and
  generator rows and report missing or ambiguous matches (#954).
- Generator and battery controls in XIIDM and JIIDM share the same target
  check and retain their signed power limits. Missing targets report one
  warning per control (#1109).
- IIDM export preserves PSS/E two-terminal DC losses at the stated transfer,
  uses LCC stations and reports control approximations or missing data
  (#1054).
- Fresh UCTE output avoids the ambiguous country prefix `4` for unnamed areas
  when a spare code exists. Stated codes stay intact (#1059).
- PowerModels, pandapower, PSLF, PowerWorld, Surge and PyPSA writers report
  how many static var compensators they omit (#741). The same writers except
  PowerModels also report omitted balanced switches (#1083).
- CLI conversion of an unchanged PyPSA CSV directory preserves every source
  file. Generator cost options still invoke the modeled writer (#1027).
- Three-winding star expansion treats roundoff from a cancelling pairwise sum
  as zero, so AC and DC operators diagnose a zero winding impedance (#1053).

### Distribution and transformer preparation

- A BMOPF regulator uses the sum of its two leakage impedances at fixed and
  variable taps. This changes results away from the neutral tap (#1018,
  Frederik Geth in #1020).
- Each BMOPF `center_tap` secondary is limited to half the unit's `s_rating`,
  including applicable magnetizing current (#1018, Frederik Geth in #1021).
- Multiconductor OPF preparation refuses a BMOPF `n_winding` unit with unequal
  winding phase counts. Parsing remains available (#1018, Frederik Geth in
  #1022).
- `build_mc_ac_opf_preparation_with_unbalance` returns selected voltage
  unbalance limits alongside the IVR preparation. The existing builder still
  refuses active caps (#1019, Frederik Geth in #1023).
- The OpenDSS snapshot honors the final enabled state of devices and controls.
  Disabled equipment no longer contributes demand, injection, shunt admittance
  or transformer windings to BMOPF (#1066).
- OpenDSS parsing preserves a normally open switch when either terminal is
  fully open and the switch uses the default electrical parameters (#991,
  Burhan Abdullah in #1017).
- Split-phase service transformers keep both coil directions and the shared
  neutral through CIM and MG-RAVENS. PMD Math keeps winding nameplates
  separate from emergency limits (#835).
- BMOPF export splits a two-phase OpenDSS delta load into its two adjacent
  coils. It reports the split and refuses an incomplete equivalent (#778).
- OpenDSS export writes a balanced, grounded CIM source with its sequence
  impedance and folds a generated RAVENS impedance branch exactly once (#797).
- OpenDSS export writes exponential load exponents from BMOPF as model 4 and
  reports the voltage band limits (#1062, jay23606 in #1064).
- OpenDSS output preserves edits to both active and reactive demand when a
  retained power factor disagrees with the new load (#1063).
- BMOPF export keeps separately named shunt rows when an OpenDSS capacitor and
  reactor share a name. Generated wye-wye coils also avoid explicit
  transformer names (#1069).

### Bindings, documentation and validation

- C and Julia network views convert powers and angles back to physical units
  on normalized inputs. Julia now assembles the same admittance matrix from
  either unit basis (#1057).
- `pio_balanced_network_expand_transformers_3w` exposes the analysis network
  with star buses and per-winding states for AC matrix assembly (#1051).
- The conversion scorecard distinguishes source replay, fresh writes,
  independent electrical checks and known losses. It checks the new IIDM
  comparisons, isolates slack participation in Surge and pairs the IEEE 13-bus
  PMD solve with the 0.12.7 write (#957, #1073).
- The getting-started guide runs the same case in Rust, Python and Julia. The
  format catalog matches the public API and the architecture guide checks
  required and optional dependencies against Cargo (#958). Standalone GridFM
  GraphKit datasets use consecutive scenario IDs starting at zero. The CLI
  help and matrix guide explain the requirement (#1077, #1112).
- The web converter classifies the legacy BMOPF diagnostic in opt-in
  statistics and waits for ZIP discovery before testing queued exports (#1035,
  #1041).
- PowerSystems and Sienna fresh writes use less memory by copying only the
  retained fields and moving native records into the output (#848, #1110,
  #1111, #1113). Measure parse, retention, IR and fresh writes with
  `--sienna-retention` (#824, #1107).
- The `dc_contingency` example prepares independent DC line outages from one
  case and PSS/E selections. It retains duplicate names by position,
  distinguishes unresolved actions and keeps solving downstream (#1105).
- The matrix benchmarks compare AC Jacobian assembly with checked network,
  voltage and injection updates on the same operating point (#1076, #1114).

## 0.12.7

- The web converter updates Vite to 8.4.4 for GHSA-p4f5-76q4-ffq7 (#1007).
  Files selected immediately after Clear all stay in the new batch.

- BMOPF export keeps three-phase delta–delta transformers as two `DELTA`
  windings in `n_winding`, preserving the connection between buses (#993).

- MATPOWER export reports each omitted static var compensator with
  `EMIT.MATPOWER.RECORD_DROPPED`, its identity and its bus.

- PSS/E RAW revisions 32–35 retain loads and later equipment after bare
  zero section terminators. RAW and RAWX reject missing FACTS terminals
  and identify each unsupported series device by name and buses.

## 0.12.6

- The PowerModels JSON writer reports `EMIT.POWERMODELS.BUS_RETYPED` when
  PowerModels.jl would make a PQ bus with an in-service generator PV or a
  reference bus with no in-service generator PQ during validation. The
  document keeps the stated types (#1000).

- The OpenDSS reader reports the source and solution frequencies when a mismatch suppresses
  a voltage source's EMF. Static and sequential imports now name the component
  error when the electrical model cannot be built (#968).

- The C ABI checks the byte length of typed input arrays before borrowing them, including named buffers, updates and voltage angles (#918).

- The PowerWorld `.pwb` reader decodes switched shunt nominal MW and
  transformer phase shift. It reads voltage limit set A on supported bus
  layouts and retains 0.9/1.1 defaults elsewhere (#868, #874).

- OpenDSS scalar series reactors now carry a current limit into BMOPF only
  when the input specifies `EmergAmps`. An unrated reactor no longer gets a
  limit from the constructor’s default bank rating (#992, #1001).

- Distribution CIM writes per-phase positive-sequence equivalents for reciprocal coupled shunts and drops zero-sequence-only records with a diagnostic. MG-RAVENS preserves positive- and zero-sequence diagonals for coupled shunts, and legacy delta documents retain the geometry-loss warning.

- OpenDSS emission folds isolated MG-RAVENS source impedance into a native Circuit only when the generated bus/branch identity matches.

- XIIDM/JIIDM emission rejects duplicate document-global equipment identifiers, including boundary, tie-line, and DC equipment records.

- PowerWorld `.pwb` and `.aux` preserve remote generator targets. AUX also
  preserves disabled voltage control and warns before falling back to
  the terminal bus for an unknown target (#868, #876).

- OpenDSS emission bounds stashed phase counts to the available terminal map and reports invalid counts instead of emitting an overflowing conductor count.

- `serde_json` 1.0.157 is now the minimum required version, and the lockfile
  uses it. It resolves RUSTSEC-2026-0649, where deserializing a `RawValue`
  from a `Map` skipped JSON validation, and RUSTSEC-2026-0650, where crafted
  input could bypass the nesting limit and overflow the stack. The yanked
  `pin-project-lite` 0.2.17 is updated to 0.2.19 in the lockfile.

- XIIDM/JIIDM emission now rejects generated bus identifiers that collide with emitted equipment identifiers.

- Passthrough-bus reduction preserves current ratings on the equivalent branch,
  taking the lower A/B/C limit across series sections.

- GridLAB-D static emission validates retained OpenDSS line-unit codes (0 through 8) before omitting them; malformed or unknown codes remain blocking rather than being silently discarded.
- GridLAB-D canonical emission from an OpenDSS static snapshot treats retained LineCode declarations and validated `nominal_phase_kv`/`basemva` source metadata as source-only only after their electrical values have been materialized in the typed network. Only validated, electrically inert or frequency-aligned `Set` options are diagnosed and omitted; circuit-changing options remain blocking. Retained `kv`/`phases`/`pf`/`model` load metadata is accepted across qualified load configurations only when it agrees with the typed values and voltage law. Retained Open/Close/Enable/Disable commands, unrecognized commands, extra neutral/earth conductors and untyped electrical equipment remain blocking (#836).

- New crate `powerio-water`: a lossless EPANET `.inp` reader and writer
  (`epanet-inp`) and `HydraulicSnapshot`, the SI view a solver works on;
  `parse` and `emit` handle `.inp`, and `serialize` refuses water networks.
  A `[COORDINATES]` comment naming an EPSG code sets the network's
  `coordinate_system`.

- `powerio-core` gains `crs`: common projected coordinate systems by EPSG
  code, converted to and from longitude and latitude.

- OpenDSS, MG-RAVENS and BMOPF interchange preserves fixed-interval load
  schedules with separate active and reactive multipliers. MG-RAVENS also
  carries generator phase connections and dispatch, winding taps and pairwise
  transformer tests, and coupled shunts. Canonical MG-RAVENS output preserves
  lines with unknown impedance together with their conductor and spacing records.
  `--neutral-conductors-from` reads missing neutral assignments from a matching
  OpenDSS feeder for MG-RAVENS conversion (#969).

- Read and fresh-write the PowerModelsACDC MATPOWER-extension variant as typed AC/DC equipment,
  with IR protection and explicit refusal by unsupported calculations.

- PowerSystems JSON writes the first in-service local regulator's setpoint on each
  PV or reference bus and reports conflicting setpoints. Reading the file
  restores the original bus voltage magnitude (#955).

- Add `McSequentialSimulation` (`powerio.McSequentialSimulation`), checked
  simulation clocks, typed load/growth profiles, capability qualification, and
  `import_dss_sequential_simulation` for controls-off OpenDSS modes (#818).

- OpenDSS `Load` records now evaluate `kva=` specifications (`kW = kva * |pf|`)
  during static `parse` as well as sequential simulation import (#818).

- Canonical OpenDSS output omits a load's `growth=` reference with
  `EMIT.DSS.EXTRAS_DROPPED`, as it already does for `daily=`, `yearly=`, and
  `duty=`, since GrowthShape objects are not regenerated (#818).

- PSS/E RAW and RAWX output gives every branch between one pair of buses its
  own circuit id. PSS/E names a non-transformer branch and a two winding
  transformer alike by their two buses, in either order, and the circuit id,
  but the writer numbered each section and each direction apart: the
  antiparallel branches of `case2869pegase` and `case_ACTIVSg2000`, and the
  line beside a transformer in `case_ACTIVSg2000`, were each written twice as
  circuit `1`. A retained circuit id is reserved before any positional one,
  so a line without one never takes a transformer's source id; when two
  records retain one id, the second is renumbered and reported under
  `EMIT.PSSE.VALUE_SUBSTITUTED`. The `.con` and
  `.mon` binding follows the same numbering, so a statement no longer names
  two branches (#939).

- PSS/E RAW and RAWX output writes a branch with a tap of exactly 1, no phase
  shift, no tap control, and charging at its to end as a BRANCH record. As a
  transformer record its charging became the magnetizing admittance, which
  PSS/E connects at winding 1's bus, so half of `case118`'s 68-116 charging
  (0.082 pu) moved from bus 116 to bus 68. `EMIT.PSSE.ELEMENT_RELABELED` lists
  the restated branches. A transformer with another ratio or a shift still
  puts its to end charging at winding 1's bus, and `EMIT.PSSE.VALUE_COLLAPSED`
  now reports it for MATPOWER's symmetric `b` too (#940).

- New tests show what PowerIO preserves when it rewrites MATPOWER case14
  and the IEEE 13-bus OpenDSS feeder in their original formats
  ([#957](https://github.com/eigenergy/powerio/issues/957)).

- The Python Sienna and PyPSA file readers share HDF5 link and storage checks
  and report unsupported null datasets before loading their contents (#918).

- The conversion benchmark compares AC power flow and admittance for
  original, converted, and converted-back files using external solvers
  ([#957](https://github.com/eigenergy/powerio/issues/957)).

Thanks to @BurhanAbdullah, @frederikgeth, @MohamedNumair, @qian-harvard
and @samtalki for the changes in this release.

## 0.12.5

- Surge JSON output gives parallel branches distinct circuits. Every branch
  was written with circuit `"1"`, so two branches between the same buses
  shared one `(from_bus, to_bus, circuit)` key. A circuit the source states
  (a PSS/E `CKT`, for example) is kept; otherwise each bus pair numbers its
  branches `"1"`, `"2"`, ..., with a reversed branch counted on the same pair.
  The Surge reader now reads a branch circuit other than `"1"`, so a fresh
  Surge or PSS/E write keeps it, and no longer reports it as retained only in
  the source text (#915).

- Surge JSON output states bus shunts on the bus and branch charging once. The
  writer put every bus shunt only in `fixed_shunts`, which Surge does not add
  to its admittance matrix, so a Surge solve of case14 or case118 ran with no
  shunts; it now writes each bus's in service shunt total on the bus record
  and keeps a `fixed_shunts` record only for equipment with an identity of its
  own (a Surge or PSS/E shunt id, switching control, out of service status, a
  second shunt on one bus, or a shunt on a bus whose shunts cancel). The
  writer also repeated each end's half of the line charging in
  `b_shunt_from` / `b_shunt_to`, which Surge adds on top of `b/2`; those
  fields now carry only charging beyond the even split, zero for a plain pi
  branch. The reader matches: it reads end charging as `b/2 + b_shunt_*` and
  `g_pi/2 + g_shunt_*`, so a Surge branch with `b` and zero end shunts keeps
  its charging, and it no longer counts an in service `fixed_shunts` record
  twice. Files written by PowerIO 0.12.4 and earlier still read with their old
  meaning and report `READ.SURGE.LEGACY_LAYOUT` (#919).

- PyPSA CSV output describes the source case's power flow (#920). A PV or
  slack bus's `v_mag_pu_set` in `buses.csv` is the Vg of its first in service
  generator; PyPSA holds those buses at the bus setpoint and has no generator
  voltage setpoint, so case9's slack bus was held at 1.0 instead of 1.04.
  Generators on one bus with different Vg are reported. A bus with a zero base
  voltage is written at `v_nom = 1` kV, and its lines and shunts are rebased
  on the same value, with `EMIT.PYPSA.VALUE_SUBSTITUTED`; `v_nom = 0` made
  PyPSA read every impedance there as infinite or zero. `transformers.csv`
  states `model = pi`, the source's branch model, instead of leaving PyPSA's
  T model default. The writer adds `buses-v_mag_pu.csv` and `buses-v_ang.csv`
  (radians) with the case's bus voltages, which `pf(use_seed=True)` starts
  from. The reader takes bus voltages and angles from these files, so a PyPSA
  CSV round trip keeps them. A folder with one snapshot whose only series
  files are these two used to parse as a one point operating point series and
  now parses as one `BalancedNetwork` carrying that voltage state. A generator
  without a `v_mag_pu_set` column takes its bus's setpoint, as PyPSA does. A
  `buses.csv` without a `v_nom` column, which PyPSA writes when every bus has
  its default of 1 kV, reads at 1 kV with `READ.PYPSA.VALUE_DEFAULTED`; it
  used to be refused, so a case with zero base voltages could not come back
  through PyPSA's own import and export.

- PowerSystems JSON output writes a line angle difference limit at or beyond
  90 degrees as ±pi/2, PowerSystems' unconstrained value. An unconstrained
  MATPOWER limit of -360/360 used to be written as ±2 pi radians, which
  PowerSystems.jl reads as degrees and turns into a ±6.3 degree limit. The
  source limits stay in the retained extension, so a PowerSystems JSON round
  trip still reads -360/360. A constrained limit between 90 and 360 degrees
  is reported with `EMIT.SIENNA.VALUE_SUBSTITUTED` (#921).

- PowerSystems JSON output writes a zero-tap branch whose end buses differ in
  base voltage by more than 1% as a `TapTransformer` with tap 1 and reports it
  with `EMIT.SIENNA.ELEMENT_RELABELED`. It used to be written as a `Line`,
  which PowerSystems.jl refuses to build. Reading the file back restores the
  zero-tap branch (#921).

- `emit` returns an element map that says which written row each bus,
  branch, and generator became (#916). `EmitResult::element_map()` in Rust,
  `EmitResult.id_map` in Python, `pio_emit_result_element_map` in the C ABI,
  and `powerio convert --id-map PATH` give it as JSON: for each element `uid`,
  in module order, the target table, the 0-based row index in that table as
  written, the target's own key for the row where it has one, and for a branch
  whether the row's first end is the element's `to` bus. The writer records
  each row as it writes it, so two parallel branches or two generators on one
  bus no longer have to be told apart by position. The `matpower`, `psse`,
  `pandapower-json`, `pypsa-csv`, `surge-json`, `egret-json`, and
  `powersystems-json` writers record maps, and `serialize` returns the
  identity map over the IR network's `buses`, `branches`, and `generators`.
  Other targets, and an emission that returns the retained source bytes, have
  no map. An element a writer writes no row for maps to `null` with
  `EMIT.ELEMENT_MAP.UNMAPPED`. `key` is always a string; look egret and
  pandapower rows up by key. The guide's Element maps section gives each
  target's tables, indices, and keys. No written byte changes.

- Each release publishes the browser bindings to npm as `powerio-wasm`, at
  the same version as the Python wheel and the crates. The package is the
  converter's `wasm-pack --target web` build with SINCAL support, and
  `npm install powerio-wasm` replaces building the Rust crate and a wasm32
  Clang for SQLite locally (#917).

- The locked Arrow/Parquet dependency set is updated to 60.2.0 to resolve
  RUSTSEC-2026-0595 affecting encrypted Parquet Bloom-filter metadata (#909).

- Sienna emission aggregates named branch and three-winding rating-set loss warnings
  by affected component count (#908, @BurhanAbdullah).

- pandapower JSON: unrated transformer `sn_mva` substitutions are reported in one counted diagnostic with representative bus pairs instead of one warning per transformer (#922, #923, @BurhanAbdullah).

- XIIDM and JIIDM: a three winding transformer leg ratio tap step `rho` divides the winding tap, as it does for a two winding transformer. The reader and writer multiplied it in, so a leg tap away from 1 was inverted on the way to and from PowSybl. A PSS/E `WINDV2` of 1.025 is now written as `rho` 1 / 1.025, as PowSybl's PSS/E importer writes it (#912, @stkotum).

- CGMES: a line, series compensator, load, machine, shunt, static var compensator or equivalent injection with a terminal at SSH `ACDCTerminal.connected` false reads out of service, also when SV or SSH states `inService` true. `inService` is availability. The reader kept such an open line joining its buses and such a load drawing power. Transformers already read this way (#913, @stkotum).

- PyPSA: a `StorageUnit` `p_set` and `q_set` are injections, positive when the unit discharges. The reader now negates them into the storage `ps` and `qs`, which are positive when the unit charges. The writer negates them back. A discharging PyPSA unit read as a charging one in every other format. A charging unit wrote as a discharging one (#914, @stkotum).

- XIIDM and JIIDM: a `shuntNonLinearModel` section states the accumulated g and b with it and all previous sections active, as PowSybl reads it. The reader added the first `sectionCount` sections and the writer stated each block step on its own, so a shunt with sections of 0.002 and 0.004 S and `sectionCount` 2 read as 0.006 S and PowSybl read a written 10 plus 20 MVAr shunt as 20 MVAr. The reader now takes the shunt admittance from section `sectionCount` and the per step blocks from the differences of consecutive sections. The writer states running sums (#943, #944, @stkotum).

- XIIDM and JIIDM: a two winding transformer writes the sum of both terminal charging values into its one `g` and `b` shunt. The writer kept only the from side, so half of a MATPOWER transformer `BR_B` disappeared. A nonzero to side now reports `EMIT.XIIDM.VALUE_COLLAPSED` or `EMIT.JIIDM.VALUE_COLLAPSED`, as the CGMES writer does (#945, #946, @stkotum).

- Surge JSON: a storage unit's `p` and `q` are generator output, positive when it discharges, next to `pmin` as the negative charge limit. The reader took them as `Storage.ps` and `qs`, which are positive when charging. The writer did the inverse. So a charging unit became a discharging one in both directions. Both now flip the sign of `p`, `q`, `qmin` and `qmax`, as the XIIDM battery mapping does (#947, #948, @stkotum).

- Storage power in a normalized network: `to_normalized` keeps storage `ps` and `qs` in MW and MVAr, as PowerModels does. `calc_stated_state_mismatch`, `build_ac_opf_preparation` and `BusMerge::calc_removed_flows` read them as per unit and were off by `base_mva` at every storage bus. They now convert them, so a network and its normalized copy give the same results. `BalancedNetwork::storage_power_scale` states the factor (#949, #950, @stkotum).

- The three-phase pandapower reader maps the `trafo`, `shunt` and `switch`
  tables (#846; #879, #880, #900, #901, @stkotum). Transformers of vector group `Dyn` or `YNyn` get a correction
  in zero-sequence-only shunts. Their zero sequence then matches the T model of
  pandapower. A `YNyn` LV winding whose correction has a series part gets a
  neutral terminal of its own. `READ.DIST.PANDAPOWER_NONPASSIVE_CORRECTION`
  reports a correction with a negative real part. Ratio and symmetrical tap
  changers on the HV or LV side set the winding taps. A second changer `tap2`
  multiplies the first, as in pandapower. With `tap_dependency_table` the
  reader takes `vk_percent` and `vkr_percent` from `trafo_characteristic_table`
  at `tap_pos`. Ideal and phase-shifting changers keep the nominal ratio. So do
  the ratio and the angle of a characteristic row.
  `READ.DIST.PANDAPOWER_APPROXIMATED` reports each of them. An in-service
  transformer with `tap_dependency_table` and no `id_characteristic_table` is
  refused, as pandapower refuses it. A shunt draws the power of its step. With
  `step_dependency_table` that power comes from `shunt_characteristic_table`.
  A bus-bus switch becomes a `DistSwitch`. A closed one with `z_ohm` becomes a
  1 m line instead. An open line or transformer switch moves the element end
  to an auxiliary bus. A three-phase network keeps the balanced reading for
  fewer rows. These are `gen`, `storage` and `dcline` rows, a `trafo` row of
  another vector group and a `shunt` row whose step has no characteristic row.
  An in-service stepped `shunt` that names no table keeps it too. The balanced
  reader must still accept the document. `powerio batch` names only in-service
  `trafo3w`, `impedance` and unmapped `trafo` rows as a connectivity change. A
  switch no longer counts. The OpenDSS writer keeps a closed switch ideal when
  its extras also carry a `name` or `type`.

- The C ABI refuses a byte buffer whose stated length exceeds the largest
  Rust slice (`isize::MAX`) with `BIND.CAPI.INVALID_ARGUMENT` before reading
  it (#903, @BurhanAbdullah).

- Python: `AcOtsInstance.branch_order` and `initial_closed` give the stable
  branch IDs and initial switch positions in the order of every topology
  vector, and `AcOtsSolution.ac_solution` returns the typed AC OPF solution on
  the selected topology (#906).

- The SINCAL reader's bundled SQLite binding `rusqlite` is updated to
  0.43.0 (#893).

**PowerWorld**

- The `.aux` writer uses the field names PowerWorld Simulator defines and
  requires to create each object. Simulator 24 loaded the earlier output with
  no load, shunt, or generator (it requires `LoadSMW`/`LoadSMVR`, the
  `SSStatus`/`SSCMode`/`SSNMVR` switched shunt fields, and
  `GenAGCAble`/`GenAVRAble`), no transformer tap (`LineXFRatio` is not a
  Simulator field), no bus voltage limit, and no slack bus, so the case it
  held did not solve. The writer now states `LoadSMW`/`LoadSMVR`, fixed
  switched shunts, generator AGC and AVR flags (AVR follows the bus type, so
  a machine on a PQ bus holds its Mvar output as in MATPOWER), `BusSlack`,
  bus specific voltage limits, `LineTap`, and ratings B and C as
  `LineAMVA:1`/`LineAMVA:2`. It also states the system base as Simulator's
  `SBase` option, which the reader now reads, and names an unnamed bus by its
  number because Simulator refuses a blank bus name; both PowerWorld readers
  read a name equal to the bus number as no name. The reader still accepts
  the names earlier releases wrote (#868; #869, #870, @qian-harvard).
- The `.aux` writer numbers loads, shunts, and generators per bus. Simulator's
  device IDs are two characters and it truncates a longer one, so the
  positional IDs of the whole table merged devices from the hundredth on:
  ACTIVSg200 written from PSS/E loaded 139 of its 160 loads. Both readers
  read an ID equal to its per bus position as the default (#868; #869, #870, @qian-harvard).
- The `.aux` writer gives a reversed parallel branch its own circuit.
  Simulator identifies a branch by its two buses in either order plus its
  circuit, so the two `case2869pegase` lines written 5289 to 3113 and 3113 to
  5289, both as circuit 1, loaded as one branch, and Simulator logged
  nothing. Both readers count positional circuits the same way (#868; #869, #870, @qian-harvard).
- A case with a branch whose resistance and reactance are both at or below
  Simulator's default zero impedance threshold (0.0002 pu) states the
  threshold at Simulator's floor (0.00005 pu). Simulator otherwise regulates
  the buses such a branch joins as one group and overrides all but one
  generator set point; `case2869pegase` solved 5.6e-5 pu away from MATPOWER.
  A branch at or below the floor is reported, and so are the values
  Simulator substitutes: a nominal voltage that is not positive (it loads
  138 kV) and area or zone 0 (it loads 1) (#868; #869, #870, @qian-harvard).
- `evals/validation/validate_powerworld_simauto.py` loads written cases into
  Simulator through SimAuto and checks the load log, the object counts,
  every written field, and a power flow against PowerIO's own network. All
  17 MATPOWER, PGLib, PSS/E, and PowerWorld fixtures pass with Simulator 24
  (#868; #869, #870, @qian-harvard).

- The `.pwb` reader reads PowerWorld Simulator 24's default save layout
  (header word 577), Simulator 20 layout (`PWB20`) saves of small cases, and
  generator limits saved as unlimited. These files used to fail to
  parse (#868; #872, #875, @qian-harvard).
- The `.pwb` reader places a generator that regulates a remote bus on its own
  terminal bus in files with header words 338, 368, 425, 508, and 537
  (Simulator 17 through 22 layouts). It used to place such a machine on the
  bus it regulates (#868; #872, #875, @qian-harvard).

**Python**

- `powerio.powerworld.write_pwb` writes a PowerWorld `.pwb` case through
  PowerWorld Simulator's SimAuto server on Windows: it emits the module as
  `.aux`, has Simulator load it, and has Simulator save the binary case, in
  the running Simulator's layout or an older one (`version=23`, which
  `powerio.parse` reads back). A field or object that Simulator's load log
  reports lost raises `powerworld.SimAutoError` with code
  `BIND.PY.SIMAUTO`, and nothing is written. The new `simauto` extra
  installs pywin32; `import powerio` imports nothing new (#868; #869, #870,
  @qian-harvard).

## 0.12.4

- `check_sddm` reports false for a matrix with a NaN or infinite stored value. A NaN off the diagonal, or a NaN or infinite diagonal, passed before, so the CLI, the TUI and the pipeline's `sddm` field could state true for such a matrix.

- OpenDSS output writes one single phase generator per phase when a
  generator's phase powers or reactive limits differ. OpenDSS splits a multi
  phase generator equally over its phases. The writer used to sum the phase
  powers into one balanced generator and report nothing (#861).

- OpenDSS output writes a closed PMD switch with all zero impedance and shunt
  matrices as the ideal switch pair with `EMIT.DSS.IDEAL_SWITCH_EQUIVALENT`.
  It used to write a zero impedance line, which OpenDSS rejects with error 183
  (#862).

- pandapower JSON: the writer states `tap_dependency_table = false` for every transformer. pandapower 3.0 and later warned on `runpp` that the column was missing.

- `AcPfInstance::from_network` gives a bus coded PV with no in service generator the PQ specification, as MATPOWER and pandapower give a bus with no generator. Only generators count as voltage controllers here; an HVDC line terminal does not. The bus was held at its stated voltage with reactive power no device supplies. `AcPfInstance::voltage_control_diagnostics` names those buses.

- XIIDM: a document in a declared single-byte encoding is converted to UTF-8 once before it is read. The byte offset in a read error for such a document now counts bytes of the converted text. A byte that is invalid in the document's encoding is refused wherever it is, including in a comment or a skipped element, which read before.

- quick-xml moves to 0.42. No API changes.

## 0.12.3

- OpenDSS: a read that stops at the include or property limit states the limit and `DssReadLimits` in the error text.

- `McAcOpfSolution` can carry the generator active dispatch per coil, the layout of generator cost
  and bounds (`with_generator_coil_active_powers`, `generator_coil_active_powers`, IR field and C
  quantity `generator_coil_active_power`). `generator_active_power` stays per terminal. The IR schema is 0.12.3.

- OpenDSS: `DssReadLimits` raises the include byte limit (64 MiB) and the retained property limit (4,194,304) for a case too large for the defaults, such as a SMART-DS region. Set it with `ParseOptions::dss_limits` or `powerio_dist::parse_with_dss_limits` in Rust, `dss_max_include_bytes` and `dss_max_properties` in Python's `powerio.parse`, or `--dss-max-include-bytes` and `--dss-max-properties` in the CLI. The defaults are unchanged.

- OpenDSS: a second `New` for an existing general object (a linecode, a loadshape, wire data and the like) edits it without a message in OpenDSS. The reader now reports it as one `READ.DSS.OBJECT_REDEFINED` remark per class with a count, not one `PARSE.DSS.SOURCE_MALFORMED` warning per statement. A duplicate circuit element keeps its warning.

- OpenDSS: lines that fetched the same state of a linecode share one evaluation of it. A region whose feeders each declare the same linecodes again read in 2 s where it took 16 s.

- `MulticonductorNetwork::bus` finds a bus through a name index it builds after repeated lookups, where every lookup searched the whole bus table. A pass over the transformers of a 224,389 bus OpenDSS region took 3.4 s in that search; one pass over 10,000 transformers on 50,000 buses now takes 24 ms where it took 335 ms. Results, case insensitive matching and the first match among equal names are unchanged.

## 0.12.2

- Retained OpenDSS regulator controls have a distinct diagnostic from invalid property values. Missing transformer references still report a dropped reference. This lets snapshot consumers explicitly use written taps while keeping control records.

- Distribution transformer admittances support finite three-winding units and apply stated OpenDSS small grounding admittances, including nondefault coefficients. Synthetic OpenDSS comparisons cover winding connections, taps and floating neutrals. Single-phase DSS regulators keep their nameplate leakage calculation; BMOPF stated-ohm regulators retain their existing primitive.

## 0.12.1

**Matrices and preparations**

- `DcOpfPreparation::calc_bus_branch_incidence`, `calc_generator_bus_incidence`, `calc_matrices`
  and `calc_branch_flow` derive the incidence, the generator to bus map, every DC OPF matrix and
  the branch flows from a preparation already in hand, and `calc_solver_branch_flow_matrix` is
  public. Every incidence matrix in `powerio-matrix` (the sensitivity factor, `DcOperators`, the
  preparation) is now one counting sort straight into CSR, and every DC flow from angles and flow
  offset is one calculation, so `calc_branch_flow` and `DcOperators::calc_branch_flow_dc` agree on
  shared columns.
- `Grounding` (sorted, distinct references and the reduced index map of `ground_at_each`, with
  `reduced`, `full` and `full_of_reduced`) is public. `GroundedIndexMap`, its single-reference
  case, now reads the same index map and stays for compatibility through 0.12.x.
- `AcOpfPreparation::calc_admittance_matrix` and `AcPfPreparation::calc_admittance_matrix` stamp
  `Y` in dense bus order with every diagonal stored; `AcBranchData::calc_branch_admittance`,
  `calc_branch_flows` and `clear_jumper_charging` give the pi model blocks, terminal flows at given
  voltages, and the jumper charging rule over the prepared columns. The pi model block, its
  scatter into `Y` and the self-loop fold are each formed once, for `calc_admittance_matrix`, `Bp`,
  `Bpp` and both preparations; a self-loop folded into a preparation's bus shunt can move in the
  last place.
- `PowerFlowJacobian::from_admittance` and `update_from_voltages` build and refresh the Jacobian
  from `(G, B, vm, va)`. `PowerFlowJacobian::calc_bus_power_injection` returns a
  `BusPowerInjection` (`S = V conj(Y V)` with the currents behind it) and `update_from_injection`
  refreshes the Jacobian from it, so a Newton step forms the injection once for its mismatch and
  its Jacobian; the free `calc_bus_power_injection` is the same calculation. The Jacobian fill no
  longer searches or evaluates trigonometry per entry: on a 78,484 bus case a build takes 6 ms
  instead of 73 ms and a refresh 1.4 ms instead of 7 ms.
- `DcOpfPreparation::calc_phase_shift_withdrawal` recomputes `p_shift` (`A` times the branch flow
  offsets) from the preparation's branch columns, so a caller that edits a weight or a shift keeps
  the nodal phase shift in step. The preparation's `p_shift` and
  `DcOperators::calc_bus_phase_shift_injection` are that one scatter.
- `AcBranchData::calc_branch_admittance_series_derivative` gives the derivatives of a branch's pi
  model block with respect to its series conductance and susceptance: the same block formula at a
  unit series admittance with no charging.
- `calc_line_primitive_admittance`, `calc_shunt_primitive_admittance` and
  `calc_capacitor_primitive_admittance` give a multiconductor line's, shunt's and capacitor bank's
  primitive admittance over its terminals; `calc_multiconductor_admittance_matrix` scatters exactly
  these. A line's series and shunt halves now enter the nodal sum together, which can move an
  entry in the last place. `calc_passive_primitives` lists every line, shunt and capacitor bank
  with its primitive and `(bus, terminal)` rows, `scatter_primitive_admittance` is the one scatter
  of a primitive into a nodal system, and `MulticonductorNodeIndex::terminals` and
  `resolve_position` expose the flat terminal index underneath the node index.
- `powerio_dist::calc_capacitor_susceptance(network, capacitor)` is the one capacitor bank stamp
  (`q_rated / coils / V²` over the coils of `calc_element_connection`):
  `calc_capacitor_primitive_admittance` is `j` times it, and the PMD and PMD MATHEMATICAL writers
  and the LinDist3Flow preparation read it where each kept its own. Behaviour changes in those
  three: a WYE bank's return is the bus's neutral (`calc_wye_neutral_position`) and a WYE bank
  that maps no neutral returns each phase through ground, where they took the last mapped
  terminal as the neutral; a refused bank is reported with the stamp's reason; LinDist3Flow's
  three terminal DELTA bank is `q_rated / 3 / V²` (it was `q_rated / (3 V²)`), which can move it
  in the last place. `calc_coil_susceptance_matrix` (each coil's susceptance on its terminal's
  diagonal and, for a coil with a return terminal, that diagonal and less between them) is the
  one coil stamp (it panics unless given one susceptance per coil): the capacitor stamp, the
  BMOPF per coil capacitor lowering, the OpenDSS capacitor and reactor bank reader and the OpenDSS
  common return capacitor bank read it, each coil's susceptance from
  `powerio_core::electrical::calc_rated_admittance`, and `calc_mapped_neutral_position` (the
  WYE neutral among an element's mapped terminals for given bus terminals and conventions) is the
  rule `calc_wye_neutral_position` applies over a network. Behaviour changes in the BMOPF per coil
  capacitor lowering (a `q_rated` array): a WYE bank returns through the one mapped terminal its
  bus (by `terminal_names` and the document's `terminal_conventions`) does not call a phase,
  where it took the last mapped terminal, and through the last terminal only when every mapped
  terminal is a phase; two non-phase terminals are refused as ambiguous. Its coils are those of
  `calc_connection_channels` for one rating per coil, so a WYE or single phase bank with one
  rating per terminal (each coil to ground), a DELTA bank of terminal pairs and a DELTA ring of
  more than three terminals now read, where only a WYE bank with one more terminal than ratings
  (or one terminal), a two terminal DELTA or single phase bank and a three terminal DELTA ring
  did. The OpenDSS common return bank's values are unchanged.
- `calc_transformer_primitive_admittance(network, transformer)` gives a finite leakage
  transformer's primitive admittance over its physical terminals (`TransformerPrimitive`), the
  OpenDSS `CalcY_Terminal` path: WYE and DELTA windings, fixed taps, the magnetizing branch and
  finite neutral impedances, for two winding units of one to three phases, the BMOPF centre tap
  and the BMOPF single phase autotransformer, with each solidly grounded neutral listed.
  `calc_multiconductor_admittance_matrix` now stamps every transformer that states leakage instead
  of refusing it, and writes a solidly grounded neutral as an exact zero voltage row of the
  augmented system; a two winding unit that states no leakage is an ideal constraint as before. A
  single phase autotransformer stating its series impedance in its extras now stamps that
  impedance; it was read as an ideal ratio. A source row that already fixes a grounded neutral at
  zero settles it (no second, rank deficient row), and a nonzero source voltage there is refused
  (`GroundedNeutral::needs_zero_voltage_row`, the one rule for that meeting).
- `calc_passive_primitives` returns `NetworkPrimitives`: every line, shunt, capacitor bank and
  leakage transformer (`PassiveFamily::Transformer`) with its primitive, the solidly grounded
  neutrals (`GroundedNeutral`) and the ideal transformers left for exact constraints, the one
  element list `calc_multiconductor_admittance_matrix` scatters.
  `calc_capacitor_primitive_admittance` takes the network, reads the bank's coils from the one
  connection rule and states a one terminal WYE bank's coil voltage as its nameplate; the
  multiconductor OPF writes this same stamp per unit. A WYE bank whose terminals the bus
  conventions all call phases has coils to ground, as the OPF read it.
- `calc_transformer_leakage_impedances` takes a `TransformerLeakageBase`: OpenDSS nameplate
  percentages, a BMOPF n-winding unit's phase bases, or a regulator's stated ohms. It is the one
  leakage derivation behind `calc_transformer_winding_admittance`, the transformer primitive, the
  multiconductor OPF transformer descriptor and the multiconductor to balanced lowering, whose
  n-winding, regulator and lowered leakage can move in the last place. A regulator's stated series
  resistance or reactance must be nonnegative.
- The multiconductor OPF transformer descriptor reads every winding quantity from
  `powerio_dist::transformer`, the same as the primitive, so the power flow and the OPF stamp the
  same unit: coil voltage and turns (`calc_coil_voltage`), the reduced leakage
  (`calc_reduced_leakage`, against the first winding), the delta orientation, the magnetizing
  branch, the neutral grounding and a regulator's stated ohms. Visible changes: a canonical
  (OpenDSS) mixed WYE/DELTA unit takes OpenDSS's orientation (a DELTA high voltage winding with the
  default `leadlag` is `-1`; it was `+1`); `leadlag`, `%noloadloss` and `%imag` are read rather
  than refused; a negative `r_neutral` is OpenDSS's floating neutral rather than a refusal; a solid
  neutral (both impedances zero) on a terminal the network does not ground is refused rather than
  left floating; and a stated `no_load_shunt` on the rated winding of a single phase or centre tap
  unit enters that port's current as `g_no_load` did. `McOpfTransformer::calc_physical_tap`,
  `calc_tap_multiplier` and their derivatives state the one tap multiplier convention.
- `AcOpfAssemblyOptions::with_synthesized_limit_window` and the same on `DcOpfAssemblyOptions`
  take a `SynthesizedLimitWindow`: `Stated` (the default, as before) or `SelectedBounds`, which
  synthesizes an unrated branch's limit over the selected angle difference bounds, PowerModels'
  order (pad, then `calc_thermal_limits!`). The preparations record it as
  `synthesized_limit_window`, written only when it is not `Stated`.
- `build_ac_opf_preparation` no longer scans every bus identity per prepared bus: case78484 builds
  in 32 ms instead of 3.8 s. A constraint selection naming elements is matched through a set.
- `BranchSusceptanceFormula::calc_susceptance_sensitivity_to_series_susceptance`,
  `IndexedNetwork::is_analysis_branch`, `calc_dense_island_labels` (the islands of
  `IndexedNetwork::calc_island_labels`, numbered `0..k` by first bus, over any edge list such as a
  preparation's branch columns), `correct_angle_difference_bounds_with_pad`,
  `IslandReferencePolicy::DesignateMissing` (keep every stated reference, designate only where an
  island has none), `IslandReferencePolicy::DesignateMissingSupplied` (the same, counting only
  references that host an in-service generator and demoting the others to PQ) and
  `IslandReferenceReport::de_energized_islands` (with each island's unserved load). Island
  partitions, island labels, the preparations' reference coverage check and the multiconductor node
  merge share one component labeling.
- Fix: the `CANONICALIZE.ISLAND.DE_ENERGIZED` and `CANONICALIZE.ISLAND.HVDC_FED_DE_ENERGIZED`
  findings of a normalized network printed its per unit unserved load and HVDC infeed labelled
  MW (0.25 MW for 25 MW on a 100 MVA base); they now state MW, `base_mva` over
  `per_unit_base`. `DeEnergizedIsland`'s unserved load keeps the network's own unit. Shipped in
  0.12.0.

**Shared formulas**

- `powerio_core::electrical` (re-exported as `powerio::electrical`, `powerio_tx::electrical` and
  `powerio_dist::electrical`) holds the scalar formulas both network families share:
  `calc_impedance_base` (`V² / S`, `None` for an unusable base) and `calc_admittance_base`
  (`S / (V · V)`, the same refusals), `calc_power_factor_sine`,
  `calc_reactive_ratio` (with `ReactiveRatioForm`: `Sine`, `√(1 − pf²)/pf`, or `OpenDss`,
  OpenDSS's `√(1/pf² − 1)` signed as `pf`) and `calc_power_factor_coefficients` with
  `calc_reactive_ratio_derivative` and `calc_power_factor_coefficients_derivative`, and the
  voltage power law term `calc_voltage_power_term` (and `calc_voltage_power_terms`) with its
  ratio floor `LOAD_VOLTAGE_RATIO_FLOOR`. The per unit bases of the BMOPF, PMD, CGMES, UCTE,
  XIIDM, Sienna, balanced MG-RAVENS, SINCAL, OpenDSS (source, motor), GridLAB-D (regulator) and
  multiconductor OPF code, every `Q = P tan(acos pf)` of the OpenDSS (load, generator, storage),
  GridLAB-D, SINCAL, PSS/E (VSC converter) and multiconductor OPF code, and every load law
  evaluation call it. The OpenDSS load, generator and storage readers take the `OpenDss` form,
  the pinned engine's arithmetic, and every other caller the `Sine` form. Behaviour changes,
  each in the last place: a GridLAB-D regulator's resistance, an OpenDSS no-load percentage
  written from a terminal coil shunt, an OpenDSS generator's reactive power from `kW` and `pf`
  (`tan(acos pf)` became the engine's `√(1/pf² − 1)`) and a PSS/E VSC converter's reactive
  power. OpenDSS load and storage reactive power is unchanged. The admittance bases of the CGMES reader and writer, the balanced MG-RAVENS reader and
  writer, the Sienna reader (`NATURAL_UNITS`), the BMOPF writer's no-load shunt and the
  GridLAB-D FBS default core call `calc_admittance_base`, bit for bit as before.
  A base formed over a zero, negative or nonfinite voltage or power (or whose quotient
  overflows) is no longer a number: where 0.12.0 formed `V² / S` directly, a zero voltage gave
  a zero base, a zero power an infinite one and a negative power a negative one. The CGMES and
  XIIDM writers and the SINCAL balanced writer now refuse a network whose base MVA is not
  positive and finite (`check_base_mva`), where they wrote the values that base gave; an OpenDSS
  `VSource` whose impedance base is unusable is refused by name rather than as a nonfinite
  recalculation; the BMOPF writer omits a transformer's no-load shunt whose admittance base
  underflows to zero or overflows, as it omits one over a non-positive base. Elsewhere such a
  base makes the converted value `NaN`, which a later finiteness check refuses where the reader
  or writer has one: a PMD MATHEMATICAL bus or winding with a zero base voltage or power, a GridLAB-D regulator
  with a zero rating or voltage, a SINCAL multiconductor transformer or equivalent with a zero
  rated voltage, the multiconductor to balanced lowering at a zero base voltage, and a UCTE,
  CGMES or XIIDM reader's element at a zero nominal voltage (each wrote or read zero or an
  infinity before).
- `powerio_core::electrical::calc_branch_impedance_base` (`V₁ V₂ / S`, the base of a branch
  between two voltage bases; `calc_impedance_base` is its case `V₁ = V₂`, bit for bit as before)
  is the XIIDM line reader's and writer's two sided base. The XIIDM reader states a line's
  per unit impedance as `r / (V₁ V₂ / S)` where it formed `r · (S / (V₁ V₂))`, and the writer
  `r · (V₁ V₂ / S)` where it formed `((r V₁) V₂) / S`; both can move in the last place.
- These inline `V² / S`, `S / V²`, `P / V²` and `Y · V²` call `powerio_core::electrical` (the
  entries below name further ones):
  the XIIDM shunt reader (`calc_rated_power`, `g · (V · V)` where it formed `(g · V) · V`, which
  can move a shunt's or section's admittance in the last place) and writer
  (`calc_rated_admittance`, unchanged); the Sienna `NATURAL_UNITS` shunt (unchanged); the PMD
  MATHEMATICAL reader's `%noloadloss` and `%imag` (`calc_rated_power(g, V) / S`, where it formed
  `((g · V) · V) / S`, which can move them in the last place: the `ut_trans_2w_yy_math` example's
  `%noloadloss` reads `3.333333333333334` where it read `3.3333333333333335`) and its writer's
  no-load conductance and susceptance (PMD's `noloadloss · snom / vnom²` through
  `calc_rated_admittance`), whose per unit values, iterated to the fixed point of that read and
  rewrite, can move in the last place (the CIM `tank_feeder` example's magnetizing susceptance); the LinDist3Flow constant
  impedance load coefficients (unchanged); the OpenDSS capacitor and reactor bank reader (each
  coil's `calc_rated_admittance` stamped by `calc_coil_susceptance_matrix`, unchanged except that
  a WYE bank of zero rated `kvar` now stamps `+0.0` where a reactor stamped `−0.0`) and writers
  (the shunt writer's `kvar` is `calc_rated_power(b, V) · coils / 1e3`, where it formed
  `b · V · V`, which can move it in the last place; the common return bank's is unchanged), all
  reading one OpenDSS bank coil voltage rule (`kv / √3` for a WYE bank of two or three phases,
  `kv` otherwise); the GridLAB-D DELTA_DELTA scale (unchanged); the OpenDSS writer's one ohm
  cancellation leakage of an ideal transformer (`100 / Z_base` where it formed
  `100 S / (V t)²`, which can move it in the last place); the GridLAB-D regulator's winding
  resistance (unchanged, except that a regulator whose nominal voltage squares past the `f64`
  range is now refused even with zero resistance, as it was with a positive one); the SINCAL
  balanced transformer's series impedance rebase (`Z_base(Un2, Sn) / Z_base(V_bus, S_base)`),
  core admittance (`calc_rated_admittance` at the tapped winding voltage times the bus impedance
  base) and capacitor (`calc_rated_power(calc_rated_admittance(P, Un), V_bus)`), each of which can
  move in the last place; and the SINCAL multiconductor transformer's impedance base and core
  admittance (unchanged; a base that overflows or underflows is refused as `transformer impedance
  base overflows or underflows`, where the message was `impedance base: arithmetic overflow` or
  `transformer impedance base underflows`).
- `powerio_core::electrical` also holds the rating conversions: `calc_rated_admittance`
  (`P / (V · V)`, the susceptance of a rated reactive power or conductance of an active one,
  which `calc_admittance_base` and the capacitor stamps read) and its inverse `calc_rated_power`;
  `SQRT_3` with `calc_wye_phase_voltage` (`V_LL / √3`) and `calc_wye_line_voltage` (`√3 V_LN`);
  `calc_line_apparent_power` (`factor · V · I` with `ApparentPowerOrder`: `FactorFirst`, or
  `CurrentFirst` for PowSybl's `convertToMva`) and its inverse `calc_line_current`;
  `calc_quadrature` (`√(m² − r²)` as `√((m − |r|)(m + |r|))`, and as `m √((1 − q)(1 + q))` where
  that product overflows; `calc_power_factor_sine` is its unit magnitude case); and `calc_impedance_from_ratio` with `calc_impedance_ratio_divisor`
  (an impedance from its magnitude and an `R / X` ratio, or an `X / R` ratio split as OpenDSS
  `VSource` splits it, `ImpedanceRatioForm`). The CGMES and PSS/E shunt and SVC conversions, the
  CGMES, UCTE, PowSybl PSS/E and SINCAL current ratings, the multiconductor to balanced
  lowering's current limit, the OpenDSS source's short circuit levels and Thevenin writer, every
  OpenDSS, MG-RAVENS, PMD, GridLAB-D, pandapower, SINCAL multiconductor and transmission to
  distribution line to neutral conversion, the SINCAL transformer, source and rated shunt
  impedance splits and the OpenDSS source's short circuit impedance read them, with unchanged
  values. `powerio_tx::lcc` takes a converter's no overlap reactive power as
  `P · calc_reactive_ratio(cos θ, Sine)`, where it formed `P tan(acos cos θ)`. Behaviour changes,
  each in the last place: that LCC reactive power; the SINCAL multiconductor transformer's
  short circuit reactance and magnetizing current (`m √((1 − q)(1 + q))` before), which moves its
  port admittances in the last place and turns cancellation residues (such as `−3.7e-17`) into
  exact zeros, so the OpenDSS writer can choose another equivalent for such a SINCAL element (the
  `synthetic-multiconductor` example's shunt 33 is now written as 15 coupled two-port blocks,
  where it was reciprocal branches such as `r1=-10808639105689190`) and the GridLAB-D writer's
  refusal text for it changes; the CIM and
  MG-RAVENS `NoLoadTest` magnetizing current read (`√(i² − p²)` before) and with it the exciting
  current the writers state so that it reads back exactly (the MG-RAVENS `IEEE13_Assets.dss`
  transformer now writes `1.252996408614167`, the exporter's own value, where it wrote
  `1.2529964086141667`); and the PSS/E `CZ=3` winding
  reactance and `CM=2` magnetizing susceptance (a fused multiply add before; a resistance or
  conductance above the magnitude still gives zero reactance or a substituted zero
  susceptance). The SINCAL balanced transformer reactance, magnetizing power and capacitor
  reactive power are unchanged, and are now finite where the product of the sum and difference
  overflowed (magnitudes above about `1.3e154`).
- `powerio_tx::load_voltage`: `LoadVoltageTerm` (`new`, `calc_power`, `is_below_floor`),
  `Load::calc_voltage_terms` and `Load::calc_power_at` (`LoadPowerAtVoltage`),
  `calc_load_nominal_voltage` and `LoadVoltageError` evaluate a balanced load's voltage model with
  its derivative. `powerio_tx::pi_model::PiModel` (`new`, `calc_block`, `calc_folded`) is a
  branch's pi model, `DcBranchColumn` with `BranchSusceptanceFormula::calc_dc_column` and
  `calc_phase_shift_radians` a branch's DC column, `Branch::calc_current_bound` its current bound
  over an angle window, `BalancedNetwork::per_unit_base` and `IndexedNetwork::per_unit_base` the
  power base a normalized network divides by, and `DeEnergizedIsland` one island an island
  reference report finds without supply.
- More of the shared conversions have one implementation in `powerio_core::electrical`.
  `calc_squared_voltage_impedance` (`V² / S` over a stated squared voltage, real or complex, also
  the power an impedance draws) and `calc_squared_voltage_admittance` (`S / V²`, real or complex)
  are the one quotient each: `calc_branch_impedance_base` and `calc_rated_admittance` read them,
  and so do the distribution ZIP conversions and `calc_load_nominal_admittance`, which formed
  their own complex quotients, the rated OpenDSS `Reactor`'s reactance (`kV² · 1000 / (kvar /
  phases)`, its coil voltage by the one OpenDSS bank coil voltage rule) and the transformer
  magnetizing admittance base (`S / (phases · V · V)`, behind the transformer primitive and the
  multiconductor OPF descriptor), all bit for bit as before. `calc_impedance_rebase` (with
  `RebaseOrder`) is the one per unit rebase of a value by `Z_base(from) / Z_base(to)` (its swap
  for an admittance), in the operation order each reader formed, so all are unchanged:
  `BaseQuotient` (the two bases by `calc_impedance_base`, `NaN` for an unusable one) for the
  SINCAL balanced transformer's series impedance, `PowerRatio`
  (`value · (S_to / S_from) · (V_from / V_to)²`) for the PSS/E `CM=2` exciting current and the
  integrated transmission and distribution transformer lowering's impedance scale, and
  `InversePowerRatio` (`value / (S_from / S_to) · (V_from / V_to)²`) for the PSS/E `CM=2` no load
  loss. `calc_log_voltage_power_term` is the one load law term over a log voltage ratio
  (`c e^{γ ℓ}` with its derivative), for a model that lifts voltage to its log. Further callers of
  `calc_rated_admittance` and `calc_rated_power`: the balanced MG-RAVENS shunt reader and writer
  (unchanged), and the GridLAB-D capacitor reader (`rating / (V · V)` where it formed
  `rating / V / V`) and writer (`b · (V · V)` where it formed `(b · V) · V`), which can move in
  the last place.

**Matrices for callers**

- `GroundedLaplacianFactor::from_edges` grounds the given buses (and every bus no edge touches)
  and factors the reduced weighted Laplacian of an edge list once, with the PTDF builder's sparse
  factorization; `solve` gives the DC angles, `calc_edge_flows` the edge flows and `solver_path`
  the factorization used. `calc_edge_laplacian_product` is the matrix free `L x`, and
  `calc_edge_flows` the edge flows at any angles (those of an iterative solve over that product).
- `McOpfLoadLaw::calc_power` gives a load law's per unit power and voltage slope, and
  `McOpfLoadLaw::calc_impedance_admittance` the constant admittance `conj(Σ P + j Σ Q) / nominal²`
  of a law whose every exponent is two (`calc_load_nominal_admittance`).
  `McOpfDroop::calc_terms` states a volt-var or volt-watt curve as `McOpfDroopTerms` (a constant
  and its softplus corners, `McOpfDroopHinge`: coefficient, knot, width), the one statement of the
  curve a symbolic model builds its expression from; `McOpfDroop::calc_control`
  (`McOpfDroopValue`) sums those terms, which can move its value in the last place, and
  `calc_parameter_derivative` and `calc_monitored_voltage` give its parameter sensitivities and
  monitored voltage. `MC_OPF_DROOP_SMOOTHING` is the curve's softplus width as a share of its mean
  knot voltage, the rule the preparation sets and those sensitivities differentiate. `McOpfTransformer::calc_physical_tap_derivative` and
  `calc_tap_multiplier_derivative` are the tap convention's derivatives.
- `calc_bus_totals` and `calc_bus_hosts` sum an element column onto buses and mark the buses
  that host one; `calc_prepared_bus_specifications` converts an instance's bus specifications to
  preparation units; `calc_reference_constrained_system` is the DC operators' grounded system
  with each reference at its stated angle; `AcOpfPreparation::calc_banded_vm_setpoints` gives the
  voltage setpoints inside their bands; `AcBranchData::calc_branch_flow_partials`, `len` and
  `is_empty` and `AcBranchFlows` the AC branch flows and their partials;
  `DcOpfPreparation::calc_angle_difference`, `calc_branch_flow_weight_derivative` and
  `calc_device_withdrawal` the DC angle difference, flow weight derivative and device
  withdrawal; `SynthesizedLimitWindow::is_stated` whether a window is the default;
  `Grounding::new`, `len` and `is_empty` build and size a grounding; and `PassivePrimitive` (with
  `PassiveFamily::noun`) is one element of `NetworkPrimitives`.
- `assemble_multiconductor_admittance(network, primitives)` assembles the multiconductor nodal
  system from a `calc_passive_primitives` list the caller already holds (one that also reads each
  element's primitive for its port currents lists them once); `calc_multiconductor_admittance_matrix`
  is that list followed by this assembly. A source terminal that is its own reference (earth, a
  terminal its bus grounds, or the stated reference terminal) with a nonzero prescribed voltage is
  now refused; without a stated reference such a terminal was skipped silently. Zero there is
  still accepted and writes no row.
- Three phase pandapower: `powerio_tnd::formats::pandapower::{parse, PandapowerModule, TOKEN,
  unmapped_connections}` and `powerio_tx::format::is_three_phase_pandapower`.

**Distribution**

- `powerio_dist::transformer` is the one home of transformer winding physics:
  `calc_transformer_leakage_impedances` and `TransformerLeakageBase`, `calc_reduced_leakage`,
  `calc_transformer_winding_admittance`, `calc_coil_voltage`, `calc_delta_direction`,
  `calc_transformer_phase_shift`, `calc_winding_connection`, `calc_transformer_magnetizing`
  (`TransformerMagnetizing`), `calc_winding_neutral_grounding` (`WindingNeutralGrounding`),
  `calc_coil_shunt_primitive`, `calc_regulator_series_ohms`, `transformer_extra_number`,
  `transformer_states_no_leakage`, `is_transformer_regulator` and
  `calc_transformer_primitive_admittance` (`TransformerPrimitive`), which `powerio-matrix`
  re-exports. Its failures carry `BUILD.DIST.TRANSFORMER_INVALID` and
  `BUILD.DIST.TRANSFORMER_UNSUPPORTED` (category data). The primitive reads `leadlag` (Lead or
  Euro reverses the delta orientation) instead of refusing it, finds a WYE winding's neutral by the
  bus terminal conventions, and places BMOPF `g_no_load`/`b_no_load` on the second winding (the
  first of a regulator), divided across the phases of a `single_phase`, `wye_delta` or `delta_wye`
  unit, as the OPF did. The multiconductor to balanced lowering takes its leakage and its
  connection shift from the same module, so a `leadlag` of Lead or Euro and the BMOPF
  orientations lower with their own shift, and a two winding unit stating more than one short
  circuit reactance is refused rather than truncated. The SINCAL writer's expected transformer
  primitive is this primitive.
- `calc_element_connection` (with `calc_wye_neutral_position` and `orient_delta_ring`) is the one
  rule for the coils of a load, capacitor, inverter, source or winding connection: a WYE neutral
  is the one mapped terminal the bus conventions do not call a phase.
  `lindist3flow_carries_connection` is the one LinDist3Flow connection rule.
- `powerio_dist::voltage_zones::calc_voltage_zone_labels` is the one network voltage zone
  partition (lines and the switches its `ZoneSwitches` admits: `Closed` or `All`), read over
  closed switches by the multiconductor to balanced lowering, the GridLAB-D writer and the load
  nominal voltage inference and over every switch by the MG-RAVENS writer's bus base voltages,
  whose own fixed point flood is removed: the bases are unchanged, except that a network with a
  line or switch naming a bus it does not declare (which `calc_voltage_zone_labels` refuses)
  now leaves every bus on its own seed, where the flood still carried bases across the other
  lines and switches, and
  `calc_flooded_zone_bases` the one zone base flood across transformers, read by the lowering
  and the PMD MATHEMATICAL writer.
- `DistLoadVoltageModel::power_scale_in_voltage_bands` evaluates any load law inside an OpenDSS style
  set of voltage bands (`u²` at or below `v_low_pu`, the constant power current transition up to
  `v_min_pu`, `(u/max)²` above `v_max_pu`); a bounded exponential law is its exponential law in
  those bands and the bounded ZIP law reads the same bands, so a bounded exponential factor can
  move in the last place. The bounded exponential law's middle band evaluates each exponent with
  the one term evaluation (`calc_voltage_power_term`), so a non-integer exponent below one follows
  its tangent below a voltage ratio of `1e-3`. `calc_load_nominal_admittance` is a branch's
  `conj(S) / V²`. `calc_zip_nominal_power` and its inverse `calc_zip_coefficient` (with `ZipLaw`
  and `ZipVoltage`, a real magnitude or a phasor) are the one GridLAB-D ZIP conversion between a
  constant current or impedance coefficient and its power at nominal voltage (`S = V conj(I)`,
  `S = |V|² / conj(Z)` and their inverses, the impedance coefficient being the reciprocal of
  `calc_load_nominal_admittance`): the GridLAB-D load, explicit connection and triplex readers
  and writers read them, with unchanged values.
- `powerio_core::union_find` (the workspace's one union-find and component labeling:
  `UnionFind` with `new`, `find`, `union`, `union_keep_smaller` and `into_labeling`, and
  `calc_component_labels`) is public, re-exported as `powerio_tx::union_find`, and
  `powerio_tx::geo::calc_haversine_km` with `EARTH_RADIUS_KM` is the one great circle distance.
  `UnionFind::union` keeps its first argument's representative.
- `powerio_core::dense::invert_dense_matrix` (re-exported as `powerio_dist::dense`) is the one
  small dense inverse (real `f64` or complex `Complex64`, the `DenseScalar` trait with
  `magnitude`, `unscaled_magnitude`, `is_finite`, `reciprocal` and `ratio_quotient`), and
  `powerio_core::dense::eliminate_dense_matrix` the same elimination stating why it refused
  (`DenseRefusal`: `Singular` or `NonFinite`). Its `DensePivot` states the elimination order:
  `Partial` (Gauss-Jordan with row pivoting, every inverse the model uses) or
  `OpenDssDiagonal` (OpenDSS's `TcMatrix.Invert` sweep on the largest unused diagonal entry,
  with its `Cabs` magnitude and ratio complex division). The OpenDSS source and Line primitive
  check (errors 325 and 183) is that elimination in `OpenDssDiagonal` order, with exactly the
  refusals of 0.12.0. Of these, the pinned engine (DSS C-API 0.14.5 `Ucmatrix.pas`) makes one:
  no unused diagonal entry is nonzero (so a zero self impedance with nonzero mutuals is
  refused). The other is PowerIO's own guard, which the engine does not have: an unused entry
  that turns nonfinite during the elimination is refused (`Line primitive elimination became
  nonfinite`), where `TcMatrix.Invert` raises no error and returns a NaN primitive, so the
  engine's solve does not converge (`rmatrix=[1|1e200 1] xmatrix=[1|0 1]`). A pivot left at
  rounding noise is accepted, and so is a pivot whose unscaled `Cabs` magnitude overflows to infinity (a finite
  self impedance above about `1.34e154`, on a one or a multi conductor element), as the engine
  takes it (`RMY = inf` is a nonzero pivot); a NaN entry is never a pivot. And
  `powerio_dist::kron::calc_kron_reduced_impedance` the one Kron reduction, behind the line and
  switch series admittances, the open line Schur complement, both geometry readers, the PMD
  leakage round trip, neutral Kron reduction and the multiconductor to balanced lowering.
  `powerio_dist::overhead::calc_carson_impedance` (over a `CarsonEarth`, the earth return terms
  of a frequency and resistivity) and `calc_potential_coefficient` are the one simplified Carson
  equation and Maxwell coefficient behind the OpenDSS and GridLAB-D geometry, and
  `calc_earth_return_log_depth` the one earth return depth, its `EarthDepthForm` stating the
  spelling: `OpenDss` (`ln(658.5 √(ρ / f))` metres) behind the OpenDSS geometry's Carson earth
  and the OpenDSS line's earth return coefficient `Kxg`, and `GridLabD` (GridLAB-D's rounded
  `ln(ρ / f) / 2 + 7.6786` feet) behind the GridLAB-D Carson earth, bit for bit as before. The
  OpenDSS line code and line correct their matrices for frequency (`Rg (f/f₀ − 1)`,
  `½ Kxg ln(f/f₀)`) in one place. A whole line's susceptance is scaled `(b · length) · f/f₀`, the
  order of `Line.CalcYPrim` (`YValues.im * LengthMultiplier * FreqMultiplier`), where it was
  `b · (length · f/f₀)`: identical at the base frequency, it can move in the last place off it.
  The GridLAB-D overhead, underground and triplex readers and the triplex writer build its
  Carson coefficients in one place, the underground reader eliminates its cable returns through
  the one Kron reduction, and the concentric neutral ring, its equivalent GMR and distance, the
  tape shield radius and the cable capacitance are each one calculation behind the OpenDSS
  `CNData` and `TSData` line constants and the GridLAB-D underground reader. The OpenDSS
  overhead and cable line constants form each conductor's internal impedance, the conductors'
  self and mutual block and the reduction to line matrices in one place. Geometry, cable,
  Kron and lowered impedances can move in the last place.
- `powerio_dist::dense::invert_dense_matrix(matrix, pivot, singular_pivot, relative_pivot)`
  refuses, in `DensePivot::Partial` order, a pivot that is NaN or infinite (the one by one case
  included), `singular_pivot` or smaller, or
  `relative_pivot` times its column's largest original magnitude or smaller. The dense PTDF
  fallback calls it with `relative_pivot = n ε`, its own rule (a column cancelled to rounding
  noise is singular); the transmission bus merge's recovery of the flows on a meshed component
  of zero impedance links calls it with `singular_pivot` `1e-13` times the system's largest
  entry, its own floor, and multiplies the inverse into the injections, where it kept a second
  Gaussian elimination: those link flows can move in the last place, and of equal pivot
  candidates the first is taken where the last was. Every other caller passes zero, so only
  exact singularity is refused. The
  OpenDSS source and Line primitive check stays the native engine's refusal predicate (the
  diagonal pivot order of `TcMatrix.Invert`, errors 325 and 183), not an inverse: a primitive with
  a zero self impedance and nonzero mutuals is refused as OpenDSS refuses it, and one whose pivot
  is left at rounding noise is accepted as OpenDSS accepts it.
- `calc_terminal_role` (`TerminalRole`: phase, neutral, earth) is the one terminal
  classification: BMOPF terminal conventions when stated, else `n`/`N` and the fourth of exactly
  `1` to `4` neutral, and ground `0` earth. `DistBus::phase_indices`, the new
  `DistBus::terminal_role` and `neutral_indices`, `calc_wye_neutral_position`, the BMOPF
  validator's neutral check and centre tap common terminal, the BMOPF writer's neutral bound
  check and authored terminal conventions, the PMD MATHEMATICAL writer's delta pair and Kron
  reduction checks, and the multiconductor to balanced lowering read it. The BMOPF writer lists
  an earth `0` under `earth` in the conventions it authors (it was listed as `neutral`) and no
  longer counts it as the neutral a `vng_max`, `vpn_min` or `vpn_max` bound needs; the PMD
  writer calls a `4` neutral only in an exact `1` to `4` set and no longer pairs an earth `0`
  as a phase, and `MulticonductorNetwork::terminal_conventions` returns the stated
  conventions. Behaviour changes: `phase_indices` no longer counts a terminal `0` as a phase; the
  lowering reads the network's terminal conventions and the four wire `4`; a BMOPF centre tap
  whose secondary maps a `4` its bus neither grounds nor calls neutral takes its last terminal as
  common. The multiconductor node index (`MulticonductorNodeIndex`, behind the nodal admittance
  and power flow) and the multiconductor OPF's terminal grounding read `DistBus::terminal_role`
  as well, so a terminal the network's BMOPF conventions list under `earth` is grounded there as
  `0` is, where only `0` and a terminal the bus grounds were.
- The distribution CIM and MG-RAVENS readers state their terminal convention: every neutral they
  read is terminal `4` (`powerio_core::cim::NEUTRAL_TERMINAL`, the terminal of the CIM letter `N`),
  so `MulticonductorNetwork::terminal_conventions` of a network read from either returns the CIM
  wire convention (`4`, `n` or `N` is the neutral on every bus) unless the network states BMOPF
  conventions. The CIM and MG-RAVENS writers' neutral tests and the readers' own neutral tests
  are `calc_terminal_role` over that convention, unchanged for networks read from CIM, MG-RAVENS
  or OpenDSS. Behaviour change (a fix): the writers' tank phase clock now takes a winding whose
  first terminal is `n` or `N` as neutral first, as it took `4`, so a GridLAB-D
  `SINGLE_PHASE_CENTER_TAPPED` transformer (windings `[3, n]`, `[1, n]`, `[n, 2]`) writes its third
  end with `TransformerEndInfo.phaseAngleClock` 6 and `PowerTransformer.vectorGroup` `YNyn0yn6yn0`,
  where it wrote clock 0 and `YNyn0yn0yn0`, which PowerIO's own MG-RAVENS reader refused (`end 3
  phaseAngleClock 0 is not represented by its winding layout`) so the written feeder did not
  convert onward; it now round trips. The CIM reader's private
  copy of `phase_terminal` is `powerio_core::cim::phase_terminal`. The PMD MATHEMATICAL reader
  names the Kron neutral it restores once. Behaviour change (a fix, present in 0.12.0): a single
  phase bus `[1, 4]` (or `[2, 4]`, `[1, 2, 4]`) read from CIM or MG-RAVENS has its `4` classified
  as the neutral by `phase_indices`, `neutral_indices` and every reader of the network's
  conventions (the BMOPF writer's authored `terminal_conventions`, phase arrays and neutral
  bounds, the PMD and PMD MATHEMATICAL writers, Kron reduction, the WYE neutral of a load,
  capacitor, source or winding connection, the multiconductor admittance, OPF and power flow,
  and the multiconductor to balanced lowering), where it was counted as a phase because only an
  exact `1` to `4` set made `4` neutral. The BMOPF writer's authored conventions classify each
  label over the network's conventions (they read none). A network read from any other format
  is classified as before.
- `powerio_dist::transformer::calc_coil_voltage_ratio`, `calc_winding_phase_count` and
  `calc_winding_impedance_base` (a winding's coil voltage squared over its per phase power) are
  the one coil voltage, base phase count and winding impedance base: the BMOPF n-winding reader
  and writer, the PMD MATHEMATICAL reader and the multiconductor OPF descriptor read them. A
  BMOPF n-winding unit reads every WYE winding's rated voltage over the unit's phase count, as
  `calc_coil_voltage` divides it (a single phase WYE winding of a polyphase unit read a coil
  voltage `√3` below its `v_nom`), and the OPF counts a WYE winding's base phases from its
  terminal map. The OPF tells a regulator by `is_transformer_regulator`. The MG-RAVENS reader and
  writer and the PMD MATHEMATICAL reader form a winding's own base with `calc_impedance_base`,
  and the BMOPF writer's no-load shunt and the OpenDSS no-load percentages take the tapped coil
  voltage as `calc_coil_voltage` times the tap (it was the rated voltage times the tap over the
  coil ratio), which can move them in the last place for a tapped polyphase WYE winding.
- `DistLoadVoltageModel::calc_power_terms` states every unbounded load law (constant power,
  current and impedance, exponential, ZIP) as power law terms and `nominal_voltage` reads a
  channel's nominal; `power_scale` and `power_scale_where` evaluate those terms with the one term
  evaluation, and the multiconductor OPF load law is the same terms in per unit. Behaviour
  changes: the multiconductor OPF refuses a load law with a missing ZIP fraction or exponent, or
  a single entry for several coils, which it defaulted (`alpha_p = 1` when every alpha was
  absent, a missing exponent `0`) or broadcast, as the BMOPF schema requires every coefficient
  per sub-load; a non-integer exponent below one follows its tangent below a voltage ratio of
  `1e-3` (`LOAD_VOLTAGE_RATIO_FLOOR`).
- `powerio_dist::sequence` is the one symmetrical component transform pair:
  `calc_phase_from_sequence` (with `calc_sequence_self` and `calc_sequence_mutual`, each taking a
  `SequenceThird`), `calc_sequence_from_phase`, `calc_sequence_matrix` and
  `calc_sequence_components` with its inverse `calc_phase_components` (the GridLAB-D sequence
  voltage substation reads it; its phase b and c voltages can move in the last place, `a²` being `a · a`
  where it was `conj(a)`), each over a `SequenceRotation`: `Fortescue` (`e^{j 2π/3}` from its
  polar form, every reader that follows no engine), `Rectangular` (`−½ + j √3/2`, the SINCAL
  multiconductor transformer port expansion) or `OpenDssMathutil` (upstream OpenDSS
  `mathutil.pas`'s truncated `−½ + j 0.866025403` with the closed form inverse of that matrix,
  which the IndMach012a user model reads; `mathutil.pas` inverts it numerically with
  `TcMatrix.Invert`, which differs from the closed form in the last place, so these values match
  the engine's to within that rounding). `calc_phase_matrix_from_sequence` (`A diag(d₀, d₁, d₂) A⁻¹`)
  is the one sequence diagonal to phase expansion: the SINCAL multiconductor transformer ports and
  the OpenDSS IndMach012a motor, which kept their own transforms, read it with unchanged values
  (a motor admittance entry that was `−0.0` can now be `+0.0`). For OpenDSS's unequal sequence
  (`Z1 ≠ Z2`) source there are its rounded rotation `OPENDSS_ALPHA` with
  `calc_circulant_phase_entry` and its inverse `calc_circulant_sequence_from_phase`. The
  circulant entry now sums in `VSource.RecalcElementData`'s order, `(α² z + α z′) + z₀`, where
  it summed `(z₀ + α z₁) + α² z₂`: an unequal sequence source's mutual impedances can move in
  the last place and now match the engine bit for bit (with `Z1 = [0.1234567, 1.2345678]`,
  `Z2 = [0.3456789, 0.9876543]`, `Z0 = [0.5678901, 3.4567891]` one mutual resistance is
  `0.18238521672667643`, where it was `0.18238521672667649`, and one mutual reactance
  `0.717742919995242`, where it was `0.7177429199952421`). The OpenDSS line code, line, source reader, source writer
  and Thevenin code, the pandapower reader, the SINCAL multiconductor writer and the
  multiconductor to balanced lowering read them. `SequenceThird` states how the reference engine
  takes the third: OpenDSS `LineCode` multiplies by its rounded `OneThird` (`Reciprocal`), its
  `Line` and `VSource` divide by three (`Divide`), a `VSource` given its sequence impedances
  takes the mutual reactance as the self reactance less `X1` (`SelfLessPositive`), and the
  SINCAL multiconductor line and rated shunt readers divide each sequence value before
  combining them so a large finite value does not overflow (`DivideFirst`). The line code, line,
  source, pandapower and SINCAL line values are unchanged; a SINCAL three phase rated shunt's
  self admittance was the mutual `(Y0 − Y1) / 3` plus `Y1` and is now `2 (Y1 / 3) + Y0 / 3`, its
  mutual `Y0 / 3 − Y1 / 3`, which can move them in the last place. The rated shunt's reactive
  factor is `calc_power_factor_sine`.
  `VoltageSource::calc_line_to_line_voltage(phases, form)` is the one source line to line base,
  its `LineVoltageForm` naming the phasors it reads: `PositiveSequence` (`√3 |V₁|` for three
  phases, the phasor difference for a split phase pair), which the multiconductor to balanced
  lowering reads, or `FirstPhase` (the first phase's magnitude times the polygon chord, the form
  an `EnergySource` stating one magnitude takes), which the MG-RAVENS writer reads for a source's
  `nominalVoltage` and its bus's `BaseVoltage` seed where it kept its own chord helper. One phase
  is its magnitude `|V|` under `PositiveSequence`, as before, and `√3 |V|` under `FirstPhase`, an
  `EnergySource` magnitude being line to neutral. `calc_polygon_chord`
  (`2 sin(π / n)`) is the one line to line over line to neutral ratio of `n` evenly spaced
  phasors, behind the OpenDSS source's per phase magnitude, the Thevenin writer, and the CIM and
  MG-RAVENS source readers and writers (unchanged values). The MG-RAVENS writer states a source's
  `nominalVoltage` without `basekv` at the fixed point of the reader's `basekv` round trip
  (`(v / 1e3) · 1e3`, the one its `basekv` path took), where it took the fixed point of dividing
  and multiplying by the chord, and seeds its bus's `BaseVoltage` with that same stated value,
  where it seeded the unrounded product; either can move in the last place (no matrix fixture
  changes).
  `powerio_dist::sequence::calc_balanced_phase_angle(phase, phases)` is the one balanced phase
  rotation (`0`, `−2π/3`, `+2π/3` for three phases, stated in `(−π, π]`): the GridLAB-D nominal
  phasors and sequence voltage substation reference phase, the SINCAL multiconductor source writer
  and source mapping and the integrated transmission and distribution coupling read it with
  unchanged values, and the multiconductor OPF's start point, whose third phase started at
  `−4π/3` and now starts at `+2π/3`, so its start can move in the last place. The multiconductor
  OPF's sequence voltage bound rows are the columns of `calc_sequence_components` (Fortescue),
  where it formed `cos`, `sin` of `k s 2π/3` over three, which can move them in the last place. The
  CIM and MG-RAVENS readers and writers expand a source's or line's sequence values through
  `calc_phase_from_sequence` and form a winding's base with `calc_impedance_base` (unchanged
  values; a base whose square overflows is now refused as unusable).
- More distribution rules have one implementation. The phase to sequence inverse of the OpenDSS
  switch writer's sequence overrides and the CIM source writer is
  `powerio_dist::sequence::calc_sequence_from_phase` (unchanged values).
  `powerio_dist::transformer::calc_stated_neutral_grounding` is the one reading of a winding's
  `r_neutral` and `x_neutral` (unstated, floating for a negative resistance, solid for zeros, else
  an impedance): `calc_winding_neutral_grounding` checks it, and the MG-RAVENS writer's grounded
  end and vector group, the BMOPF writer's open neutral, the multiconductor ideal transformer
  profile, the OpenDSS ideal transformer projection and the GridLAB-D transformer, service,
  coil bank and regulator writers' solid neutral tests read it (unchanged).
  `powerio_core::cim::NEUTRAL_TERMINAL_NAMES` is the one list of terminals the CIM letter `N`
  names: `terminal_phase` and the distribution CIM and MG-RAVENS wire conventions read it. The PMD
  MATHEMATICAL reader and writer share one dense inverse. The OpenDSS source's `Isc3`, `Isc1` and
  zero sequence quadratic share one short circuit relation (`kV · 1000 / factor / x`, the engine's
  order), the Thevenin writer's short circuit level candidates read `V² / Z` from
  `calc_squared_voltage_impedance`, and the OpenDSS geometry's Deri and full Carson loop term is
  `powerio_dist::overhead::calc_conductor_loop_reactance`, the free space term of
  `calc_carson_impedance` (all unchanged). `McOpfLoadLaw::new` constructs a load law.
  Behaviour changes: the GridLAB-D writer finds a load's, inverter's and transformer winding's
  WYE neutral by `calc_wye_neutral_position` and a load's phases by `calc_terminal_role` over the
  network's terminal conventions, where it matched the literal `n`. It now refuses such an element
  unless the conventions make the last terminal of its map the only terminal of that map that is
  not a phase, and a neutral (not an earth) the bus carries. So a network whose BMOPF conventions
  do not call `n` a neutral, or also call another terminal of the element's map (`1`, `2` or `3`)
  a neutral or an earth, is refused where 0.12.0 matched `n` and wrote it (with
  `{"neutral": ["n", "3"]}` a load mapped `[1, 2, 3, n]` has an ambiguous neutral), and such a
  terminal is left out of a load's phases. A network whose conventions leave `n` the one terminal
  of each such map that is not a phase writes as before;
  `calc_balanced_phase_angle` returns `+0.0` for phase zero (and every multiple of `phases`),
  where it returned `−0.0`, so a phasor built on it has a `+0.0` imaginary part there.
- The conversion matrix baseline records the CIM wire convention's neutral above: MG-RAVENS
  (multiconductor) to PMD MATHEMATICAL now Kron reduces 12 neutrals
  (`TRANSFORM.DIST.NEUTRAL_KRON_REDUCED=12`, it was 9) and reports 4
  `EMIT.PMD_MATH.VALUE_SUBSTITUTED` (it was 3).
- The GridLAB-D writer's bus nominal voltages are the voltage zones seeded by each source's
  phase magnitude and carried across transformers by `calc_flooded_zone_bases`.
- `calc_connection_channels` (`ConnectionChannel`) is the one channel rule of a typed connection,
  and `MulticonductorTerminalIndex` (`TerminalIndexError`, with `build`, `resolve`,
  `bus_terminals`, `len` and `is_empty`) the one flat terminal index.
  `MulticonductorNetwork::identifier_key` is the key a network's source identifies an element
  by (ASCII lowercase for OpenDSS). `powerio_prob::McAcPfInstance::calc_inferred_load_nominal_voltages` reports the load
  nominal voltages the instance infers.
- Fix: the BMOPF writer states a DELTA winding's `delta_roll` from the one
  delta orientation (`calc_delta_direction`). An n-winding unit that stated
  no roll was written with `-1` and read back with that roll, against the
  `+1` BMOPFTools default the model used, so a round trip reversed the ring;
  it is now written `+1`, and an invalid stated roll is no longer written.
- BMOPF reads an older draft's lowercase enum values (`constant_power`, `wye`, `pv`, ...) as the
  schema's tokens before any check, so a `constant_power` load without `v_nom` is no longer
  `READ.BMOPF.SEMANTIC_INVALID` and lowercase capacitor, inverter and regulator tokens read.
- OpenDSS tape-shielded cables: `TSData` and the `tscable` and `tscables` properties of
  `LineGeometry` and `Line` are read, and the geometry line constants calculate the tape shield
  (resistance from its diameter, thickness and lap, GMR to the middle of the tape) as OpenDSS's
  `TSLineConstants` does, beside the overhead and concentric-neutral models. A geometry mixing
  `CNData` and `TSData` cables is refused. A line on a tape-shielded geometry was
  `READ.DSS.GEOMETRY_UNRESOLVED` before.
- Distribution CIM and MG-RAVENS segments without a `PerLengthImpedance` that name a
  `WireSpacingInfo` derive their impedance from conductor properties (`OverheadWireInfo`,
  `WireInfo`, `ConcentricNeutralCableInfo`, `TapeShieldCableInfo`) on their `WirePosition`s,
  calculated by the same OpenDSS line constants under OpenDSS's default earth (Deri, 100 ohm-m).
  A neutral phase the segment's terminals do not state is Kron reduced. A position no phase
  names a wire for leaves the impedance unknown, so the segment stays refused
  (`READ.CIM_DIST.IMPEDANCE_UNRESOLVED`, or untyped in MG-RAVENS), now with the position named.
  The MG-RAVENS `IEEE13_Assets` example names no neutral wire on nine of its eleven segments
  (650632, 632670, 670671, 671680, 632633, 632645, 671684, 684611, 684652), which stay refused;
  its complete concentric neutral segment 692675 matches OpenDSS to 2e-5 (the exporter's
  1609.3 m mile), 645646 states a `PerLengthImpedance`, and the same conductors stated
  completely match to 1e-13 of each matrix's largest entry.
- Transformer phase clocks in distribution CIM and MG-RAVENS are the vector group shift the
  physics stamps (the delta orientation of `powerio_dist::transformer`), read and written. A
  delta–wye unit is clock 1 when the high voltage winding leads (OpenDSS's default `leadlag`)
  and clock 11 when the low voltage winding leads: a source stating `leadlag=euro` or `lead`
  (Dy11), or a step-up unit whose first winding is the low voltage delta, was written as clock
  1. Both readers read clock 11 on a delta–wye unit as `leadlag` euro, where they refused it,
  and refuse any other clock with the represented clock named; a unit with an unknown `leadlag`
  is refused by both writers. MG-RAVENS reads `phaseAngleClock` instead of reporting it
  unmapped, its writer states each end's clock where it wrote 0, and its vector group carries
  each winding's clock (`Dyn1`, `Dyn11`) instead of a fixed `0`. The CIM `PowerTransformerEnd`
  form states its clocks whenever OpenDSS's default convention does not represent them: the
  European ones, and clocks neither convention represents (a Y-D-D unit whose deltas roll
  opposite ways), which the reader then refuses with the winding named.
- Fix: MG-RAVENS reads and writes a `NoLoadTest` as distribution CIM does, through one
  function. CIM100, which MG-RAVENS profiles, types `NoLoadTest.loss` as `KiloActivePower` and
  `excitingCurrent` as the whole exciting current, which the MG-RAVENS exporter writes as
  `sqrt(%imag² + %noloadloss²)`. The MG-RAVENS reader took the loss in W (1000 times low) and the
  whole exciting current as the magnetizing `%imag`, and its writer stated the loss in W and the
  magnetizing current; it shipped in 0.12.0. A 500 kVA unit with `%noloadloss=0.6 %imag=1.1`
  now writes a 3 kW test exciting 1.253 percent and reads back as stated. The `IEEE13_Assets`
  example's `fdrxfmr` test states a 0.03 kW loss where its source's `%noloadloss=0.6` is 3 kW,
  though its exciting current (1.253) carries the 0.6, so it reads as the test states:
  `%noloadloss` 0.006 and `%imag` 1.253, not the source's 0.6 and 1.1.
- The distribution CIM reader names why it drops a transformer tank or end: an end that states
  the misspelt `TranformerTankEnd.TransformerTank` (which no CIM or MG-RAVENS profile defines,
  so it is still not read) or no `TransformerEnd.Terminal`, and a tank that states its catalog
  as `TransformerTank.TransformerTankInfo` rather than through an `Asset`, as the MG-RAVENS
  `IEEE13_Assets.xml` example does for every tank. A `RatioTapChanger.stepVoltageIncrement` of
  100 percent or more (that example states 106.875) is reported and the nominal tap used, where
  it was read as a percent step.
- MG-RAVENS equipment the reader keeps untyped while the document states it in service (a
  segment whose wires cannot be calculated, a switch or segment with fewer than two terminals, a
  tank without a datasheet, ends or a clock either convention represents, a delta load with
  unresolvable branches, an X/Y phase) is blocked as
  `READINESS.RAVENS_DIST.EQUIPMENT_UNRESOLVED`: numerical use and conversion to another format
  refuse it, as they refuse a CIM segment without impedance, instead of writing the feeder
  without it. In 0.12.0, line impedance could not be computed from conductor properties and positions. Converting the MG-RAVENS
  `IEEE13_Assets` example to OpenDSS succeeded with ten of its eleven segments missing. The MG-RAVENS round trip keeps the equipment.
- Fix: `powerio convert` reports the reader's findings before the error when the conversion is
  refused, in text and in the `--diagnostics-format json` array; it printed only the error, so
  converting the CIM `IEEE13_Assets` example to OpenDSS showed `BUILD.DIST.ELECTRICAL_INCOMPLETE`
  without the `READ.CIM_DIST.IMPEDANCE_UNRESOLVED` finding naming each segment's missing wire.
- MG-RAVENS reports a single phase wye load stating `grounded` false whose neutral no
  equipment but such loads reaches (`READ.RAVENS_DIST.VALUE_CONFLICT`): its neutral floats, so
  it does not draw its stated power. The load is kept as stated; the CIM reader grounds such a
  load with its own finding.
- Read three-phase pandapower networks, those with `asymmetric_load`,
  `asymmetric_sgen` or `res_bus_3ph` rows, into a `MulticonductorNetwork`
  under the `pandapower-json` token (#846). A three-phase network with rows
  in a table only the balanced reader maps (`trafo`, `shunt`, `gen`,
  `storage`, `dcline`) still reads balanced, as in 0.12.0, when that reader
  accepts it. The balanced reader warns that it drops the per-phase detail.
  `powerio batch` skips a three-phase network read without a transformer or
  switch that joins or splits its buses, and `corpus ingest` reads three-phase
  networks by the same route. Writing such a network to pandapower JSON
  returns the retained source bytes of the unchanged module. Any other
  multiconductor network fails with `EMIT.DIST.PANDAPOWER_UNSUPPORTED`. The reader reports elements it does not
  map through the `READ.DIST.PANDAPOWER_*` codes. A duplicate index in any
  mapped table is refused. The 0.12.1 IR schema adds `pandapower-json` to the
  distribution source formats. This step maps buses, lines, external grids,
  loads and static generators. Transformers, shunts and switches are reported
  as unsupported until their steps land, and a report names the
  connectivity a dropped transformer or switch changes. An element on an
  out-of-service bus is kept with `in_service` false.

## 0.12.0

PowerIO 0.12.0 starts the 0.12.x release series. Before 1.0, the public
numerical types and the outstanding conventions and milestone work need a
maintainer decision. See [From 0.11 to 0.12](docs/src/migration-0.12.md) for
every change that needs action.

**Dynamics**

- Typed PSS/E DYR model views (`typed_model`) for 12 machine, exciter,
  governor and stabilizer models, linked to generators by `(bus, machine id)`
  with `DynamicStudy::machines()`. As in PSS/E, a later record of one role for
  a unit replaces the earlier one (`LinkIssue::Replaced`); machine ids match
  exactly, then case-insensitively when one generator on the bus matches
  (#871, @sebeich).

**DC formulations**

- Explicit tap-adjusted series-susceptance and PowerModels DCP conventions
  across DC matrices, instances and bindings; the default is unchanged
  (#820, @frederikgeth).
- Behaviour change: DC OPF preparation with the default `series_susceptance`
  formula (and the other series-admittance formulas) keeps a purely resistive
  branch (r > 0, x = 0) as a zero-weight row, matching the DC operator
  builders; it is no longer reported as `ZeroImpedance` or skipped by
  `skip_zero_impedance` (#820).

**Interoperability**

- Share repeated CGMES class and property names during parsing through a bounded
  per-document cache, reducing temporary allocations while keeping uncommon
  and long extension names accepted. The cache changes no public model or API.
- Reuse parsed CGMES property buffers, preserve duplicate-property ordering and
  conflict errors, and release temporary growth capacity before constructing
  the electrical network. Source replay, diagnostics and canonical output are
  unchanged.
- Reuse a recognized CIM namespace during CGMES parsing with a bounded
  per-document cache, preserving namespace rebinding, mixed-version checks,
  and acceptance of long namespace URIs.
- Build the Python balanced network's derived analysis index on its first
  topology or matrix query. Counts and metadata no longer allocate that index;
  subsequent analysis queries reuse it. Updated and derived handles retain
  their own immutable network and index state.
- `reduce_passthrough_buses` keeps the sections' named rating sets on the
  equivalent branch instead of dropping them: a set both sections state takes
  the smaller rating, and an invalid one stays invalid, so validation still
  refuses it after the fold.
- Combine Exact and Lossless as Preserved in the conversion-matrix overview,
  explain representation changes, adjustments, omitted data and incomplete
  checks, and retain the original JSON grades and byte-replay evidence.
- Preserve pandapower native bus voltage magnitudes and angles through IR and
  canonical output, indexed independently of generator voltage targets.
  Report unavailable states and unsupported result columns without claiming
  convergence. Canonical output uses the 3.2.1 package profile and its 3.1.0
  data format, with modern split P/Q ZIP-load fields instead of an invalid
  mixture of legacy and modern columns. Default native imports and power-flow
  execution are checked by the validation suite.
- Egret keeps shunt service flags and diagnoses omitted component identities.
  Foreign result extras cannot fill native PowerModels fields in the wrong
  units. Operating-point columns clear inherited branch results. Time-series
  emission accumulates varying fields incrementally, applies scalar loss checks
  and deduplicates identical findings. Nested non-finite extension values remain
  diagnosed. The reviewed CIM frequency and XfmrCode selector fixes from 0.11.10
  are included.
- CGMES active limits take precedence over equipment defaults, and transformer
  current limits use their own terminal voltage. Distinct defaults lost during
  canonical output are diagnosed. Imported ratio/phase tap-changer identities
  and names survive canonical output, including older IR metadata.
- Preserve two-winding CGMES transformer circuits across different rated/bus
  voltage bases and secondary ratio taps using the common parameter base and
  primary-shunt L model. Diagnose nonconforming source conventions, secondary
  shunt projection loss and active phase magnitudes or tap-step deviations
  omitted by the calculation projection. Reject invalid active ratios and
  arithmetic overflow while retaining detailed tap records.
- Preserve native Egret branch results and canonically emit electrical time
  series after IR round trips, including labels and optional durations.
  Reject unsupported variation and invalid time axes. C and Julia expose
  time metadata without serializing networks; the native Egret ModelData
  oracle checks emitted snapshot values.
- Publish exact-commit conversion evidence and a ranked findings backlog from
  the same graded cells as the PR matrix. Baseline changes remain reviewed;
  independent native-consumer evidence is stated separately.

- Read and write SiennaSchemas SystemDocument 0.1 through 0.4 through the
  shared module API, CLI, and bindings. Preserve source identifiers and report
  fields outside the electrical mapping.
- Read native PowerSystems.jl data formats 4 and 5, and write format 5.
  Resolve UUID references and device units independently of display settings.
- Retain bounded Sienna JSON/HDF5 bundles through PowerIO IR, including
  association records, array shapes, and stored values. Map switched-shunt
  blocks and voltage or reactive control bands in each schema release.
- Add optional Python PyPSA NetCDF/HDF5 transports and TransitionZero source
  and sink entry points, with electrical time series and IR retention of
  pipeline extension records and companion series.
- Python `PioModule.extension_keys`, `extension(namespace)`, and
  `with_extension(namespace, value)` read and attach module extensions
  without serializing the typed value. The Sienna bundle and TransitionZero
  transports use them instead of round-tripping the module through IR text.
- A two-winding transformer's secondary-terminal charging written to Sienna
  as a `FixedAdmittance` carries an `ext` marker that the reader folds back
  into the branch, so a round trip adds no bus shunt. The reader folds it
  back only while the shunt and its transformer share one status; a native
  edit that disables the generated shunt leaves a disabled bus shunt and an
  uncharged branch, in Sienna documents and in PowerSystems JSON.
- The Sienna reader indexes `TransformerCircuit` rows by id, and canonical
  emission of an edited document indexes its retained rows and source
  generator rows by id, so parsing and re-emission stay linear in the
  component count.
- Reuse parsed Sienna and PowerSystems documents for module retention, and
  decode the native adapter's intermediate document directly. Full source
  extensions and same-format fidelity are unchanged (review by @MohamedNumair).
- Annotate the current PowerIO IR schema with physical units, per-unit bases,
  and sign conventions. The schema and the field documentation state the
  converter setpoint conventions as their sources do: a reduced-model
  `HvdcConverter::reactive_power_setpoint_mvar` is injected into the AC bus
  (PowSybl `vscConverterStation`), and the detailed
  `VoltageSourceConverter::reactive_power_setpoint_mvar` and its reactive
  limits use load convention at the point of common coupling (PowSybl
  `voltageSourceConverter`, CGMES `VsConverter.targetQpcc`).
- Correct the contributor IR compatibility guidance and canonical HVDC format
  descriptions.

**Breaking changes**

- PowerIO IR documents state the release whose schema they follow: the
  header's `"version"` is now `"0.12.0"` instead of the integer `2`.
  `powerio::IR_VERSION` becomes that release as a string, `IR_MIN_VERSION` is
  removed, and `IR_SCHEMA_ID` names `pio-ir/0.12.0/schema.json`. A reader
  accepts documents from its own release series (any 0.12.z) and the
  `"version": 2` documents every 0.11 release wrote, with their meaning;
  0.11 readers refuse 0.12 documents. Every release now publishes its own
  `docs/schema/pio-ir/<release>/schema.json`, and the files under `pio-ir/2/`
  keep their bytes. `powerio.versions()["powerio_ir"]["version"]` and the
  `powerio_ir.version` that `pio_schema_report` returns are now the release
  string (#701).
- Replace the C ABI number with the PowerIO release (#701). `PIO_ABI_VERSION`,
  `pio_abi_version()`, and the `abi` key of `pio_schema_report` are removed
  with no alias. The header states the release it was generated from as
  `PIO_VERSION_MAJOR`, `PIO_VERSION_MINOR`, and `PIO_VERSION_PATCH`, and
  `pio_version_numbers()` returns the release of the loaded library. A
  program compiled against the header of release 0.12.Z works with any
  0.12.x library at 0.12.Z or newer; within a release series the C ABI only gains
  symbols, which `scripts/check-capi-header.py` checks against the latest
  release header. `scripts/check-capi-v7.sh` is now `scripts/check-capi.sh`.
- `Transformer3W` gains `magnetizing_connection` (`StarPoint` or
  `Winding1Terminal`). The PSS/E readers state `Winding1Terminal`, and the
  star lowering connects that admittance from winding 1's bus to ground
  outside its ratio, where PSS/E connects `MAG1 + jMAG2`; 0.11 placed it at
  the star point, off by about `|Ym|` in `Y_bus` for an off-nominal winding 1
  (#741). The IR states the field only when it is not the star point, so 0.11
  documents keep their meaning. Writers that cannot place it where the source
  did report `VALUE_SUBSTITUTED`. The C view and Julia row end with the new
  field.
- XIIDM and JIIDM batteries read their generation-positive `targetP`,
  `targetQ`, and reactive limits as negated storage withdrawal (`ps`, `qs`,
  `qmin`, `qmax`), and a converter station's terminal `q` as the negated HVDC
  injection `qf`/`qt`; the writers state the inverse (#700).
- Remove the Python `parse_display`, `DisplayData`, `PwdDisplay`, and
  `PwdSubstation` and the MCP server's `display` tool. `parse` reads a `.pwd`
  display to a `GeoLayer` under the input byte limits (#612). The Rust
  `parse_pwd_file` helper is gone; `PwdDisplay` and `to_geo_layer_from_pwd`
  remain.
- Remove the inert `arrow` Cargo feature of `powerio-capi`; a build command
  that names it no longer resolves (#673).
- Remove `IndexedNetwork::to_petgraph`, and with it `powerio-tx`'s petgraph
  dependency, so no pre-1.0 graph crate type is in the public API.
  `IndexedNetwork::branch_edges()` yields `(branch, from, to)` for each
  in-service branch over dense bus indices; build a graph with any library
  from it.
- `powerio-prob`'s SOCWR solution names its branch flows as the other
  solutions do: the `SocwrOpfValues` fields and the `SocwrOpfSolution`
  accessors `branch_from_active_power`, `branch_from_reactive_power`,
  `branch_to_active_power`, and `branch_to_reactive_power` are now
  `branch_from_active_flow`, `branch_from_reactive_flow`,
  `branch_to_active_flow`, and `branch_to_reactive_flow`, with no alias. The
  PowerIO IR keys and the quantity names the C ABI's solution value accessor
  takes follow; the IR reader still accepts the 0.11 keys.
  `SocwrOpfSolution::bus_order` and `branch_order` return a `Vec`, as every
  other solution's do, instead of an iterator, and are `#[must_use]`. See
  [Renamed for consistency](docs/src/migration-0.12.md#renamed-for-consistency).
- `powerio-dist` removes every version-bearing BMOPF name:
  `BmopfSchemaVersion`, `BmopfEmitOptions::schema_version`,
  `with_schema_version` and `sideload_coordinates`, and
  `BMOPF_SCHEMA_VERSION`; `BMOPF_PROPOSAL_URL` becomes the function
  `bmopf_proposal_url()`. The `bmopf-json@<version>` output tokens are refused.
  **BMOPF** below gives the details.
- Use numeric zero for a zero flow bound and positive infinity for no bound
  across the balanced Rust, Python, C, and Julia APIs. Translate format-specific
  conventions at import/export and preserve 0.11 IR meanings on read (#841).
  Sienna and PowerSystems JSON state an unlimited required rating as
  PowerSystems' `INFINITE_BOUND` and read it back as unlimited. See
  [Numeric thermal ratings](docs/src/migration-0.12.md#numeric-thermal-ratings).
- The PyPSA readers bound a line or transformer's flow by `s_nom * s_max_pu`,
  as PyPSA does. 0.11 read `s_nom` alone, ignored `s_max_pu`, and read an
  absent or zero `s_nom` as no bound; 0.12 reads it as a zero bound and
  reports the in service branches it holds at zero with
  `READ.PYPSA.THERMAL_BOUND_ZERO`. An extendable branch
  (`s_nom_extendable`) is bounded by `s_nom_max * s_max_pu`, unbounded by
  default, and reported with `READ.PYPSA.VALUE_APPROXIMATED`.
- Python table rows state a nonfinite value as a float in every table. The
  `hvdc`, `storage`, `static_var_compensators`, `areas`, and distribution
  rows carried the IR's `"Infinity"` and `"-Infinity"` strings in 0.11, while
  branch and winding ratings were already floats.
- The Rust MSRV is 1.89, as in 0.11.10.

**Collections**

- Add bounded collection manifests, explicit source-bundle scopes, deterministic rebuilt ZIP packaging, and structured collection/selection origins separate from electrical values.
- Add explicit nested collection ZIP inspection with isolated namespaces, shared cumulative entry and expansion budgets for admitted content, a per-operation input and decompression work bound, native ZIP layer accounting, and cooperative cancellation.
- Add owned C collection handles, bounded folder/ZIP/memory acquisition, metadata inspection, and selected parsing into typed modules, with a matching Julia companion.
- Python `Collection` inspects bounded ZIP/folder/memory inventories and parses
  independent selections with typed modules, dependencies and explicit lifetime.
- The converter uses shared collection selections for overlapping masters and
  mixed cases, defers parsing until requested, and reuses bounded worker input.
  ZIP upload scopes remain independent when display names collide, XML-only
  network batches stay selectable, and empty directory records are verified.
- `powerio collection inspect/parse` lists ZIP/folder inputs and processes
  explicit entries, dataset roots, or document groups with independent results.
- Collection selections can explicitly group CIM/CGMES documents and GO
  problem/solution roles without merging unrelated inputs.
- Collection inspection discovers separate PyPSA and GridFM dataset roots;
  explicit directory selections preserve internal time/scenario values.
- Inspect bounded ZIP/folder collections and explicitly select independent
  standalone inputs or OpenDSS masters over shared immutable companions.
- The public `powerio::collection` structs and enums, and the
  `powerio-archive` `EndRecordRefusal` and `DeclaredSizeFailure` enums, are
  `#[non_exhaustive]`, so 0.12.x can add fields and variants. Build options
  from `Default` (or `CollectionCase::new`) and set fields.
- Add shared `SourceTree` file and directory views with explicit admission limits
  and independent successful-read dependency tracking for each selection (#774).
- CGMES and SINCAL share bounded ZIP acquisition primitives while preserving
  their format-specific namespace, diagnostic, and source replay policies.
- Add `powerio-archive`: bounded ZIP indexing and verified member reads with
  explicit limits and namespace checks, as shared infrastructure for #774.
- Parse explicitly selected SINCAL MDB inputs with acquired-table companions
  through collections, preserving root confinement and work budgets.
- Python `Collection.parse` raises `TypeError` when `sincal_multiconductor` or
  `sincal_balanced` is given the wrong options type, instead of reading the
  wrong family's options or failing with an `AttributeError` (#845, by
  @BurhanAbdullah).

**Distribution**

- OpenDSS Transformer and XfmrCode winding arrays now leave the last winding
  selected, matching native scalar-property replay and preserving the intended
  winding resistance and neutral grounding (#813).
- Reject nonzero RAVENS transformer impedance or no-load loss when its input
  voltage, rating or test power base is unusable, instead of reading it as an
  ideal transformer. Name the affected tank, winding and field in the error.
- Reject an explicitly invalid balanced RAVENS `baseMVA` before per-unit
  conversion, and diagnose skipped loads, shunts, generators, sources, lines
  and transformer windings that lack usable terminals.
- Project Kron-reduced PMD delta loads onto three phase coordinates, preserving
  each conductor pair and ZIP part. Keep the explicit-conductor model when a
  three-phase basis is unavailable. Refuse RAVENS transformer impedance
  emission when a nonpositive or nonfinite winding rating makes its base
  undefined.
- The `cim-dist` reader reads CIM16 LV feeders stated with sequence
  impedances and no per phase class. A header-less CIM document with the
  IEC 61968 customer classes (`ServiceLocation`, `UsagePoint`) now routes to
  `cim-dist` instead of failing as CGMES. Enumerations written as text
  (`<cim:Terminal.phases>A</cim:Terminal.phases>`) read like references, so
  a single phase fuse is no longer read as a three phase switch. A segment
  takes its ampacity from the `WireInfo.ratedCurrent` its `AssetDatasheet`
  names, with a finding for a stated value that is no positive current. The
  Diagram Layout gives segment routes and bus locations in the coordinate
  reference system the diagram names, taking a node's or terminal's own
  drawing first and reporting a drawing that places nothing. A CIM16 document
  set without a `BaseFrequency` reads at 50 Hz. `Circuit`, `CompositeSwitch`,
  and `PSRType` are reported as context.
- Forward `powerio-prob/schema` to the distribution model so standalone schema builds include the LinDist3Flow preparation policy.

**BMOPF**

- There is one BMOPF. PowerIO reads and writes the schema proposed in
  [dsopt-schema#2](https://github.com/distribution-system-opt/dsopt-schema/pull/2),
  vendored from the Task Force repository at commit
  [`6796394`](https://github.com/distribution-system-opt/dsopt-schema/commit/6796394f6a4326b61c7fcf5ab5c0d55181b67d25):
  the proposal reconciled with the Task Force's schema, the Task Force review
  answers (`vng_max`, geometry for every located element) and the review
  fixes to dsopt-schema#2. The pin moves to the release tag the schema's
  `$id` names once the Task Force ratifies it (#844).
- Multiconductor IVR preparation follows the schema's inverter power factor
  sign, the OpenDSS PVSystem and Storage convention: `pf > 0` puts Q on the
  same side as P. Preparation used the opposite sign, so an OpenDSS `pf=0.9`
  inverter absorbed reactive power where OpenDSS injects it; the coefficient
  row is now `a*P - pf*Q = 0`.
- A type-A regulator's `tap_ratio` is the regulated over source voltage ratio,
  as for type B; `regulator_type` records the hardware only. IVR preparation
  read a type-A ratio inverted.
- IVR preparation prices an inverter from its `energy_cost_rate`. It priced
  only from `cost` and refused `energy_cost_rate` as an uninterpreted field,
  so an inverter price read from BMOPF was never honoured.
- The schema removed `voltage_source.cost` and `ibr.cost`. A document that
  still states them reads them as `energy_cost_rate`, and a write states only
  `energy_cost_rate`. A writer drops a negative or nonfinite n-winding neutral
  field with `EMIT.BMOPF.TRANSFORMER_NEUTRAL_DROPPED`, and drops an inverter
  `dc_bus` that states no `dc_terminal_map`, which the schema requires beside
  it; the semantic check names the missing map.
- Output names the bus phase to ground bounds `vpg_min`/`vpg_max` and the
  neutral to ground cap `vng_max` (earlier `vn_max`), and writes geometry in
  the schema's typed slots, `bus.*.geo`, `line.*.geo` and
  `meta.crs`, instead of the `extras.geojson` layer.
- Component locations travel as the `geo` Point of the voltage source, load,
  generator, IBR, shunt, capacitor, switch or transformer they attach to, in
  a WGS84 document, and read back as component locations. A switch or
  transformer `geo` LineString reads as the midpoint of its end positions.
  BMOPF output no longer reports line routes it writes as dropped.
- Output states `meta.schema_version`, which the schema requires, as the
  document's one version identifier and no `meta.$schema`, which the schema
  removed; a PowerIO archive URL no longer appears
  ([BMOPFTools #487](https://github.com/frederikgeth/BMOPFTools.jl/issues/487)).
  The schema's `$id`, the commit, digest and retrieval permalink stay in
  `meta.provenance`. The reader identifies a document by
  `meta.schema_version` (any patch release of the schema's line) and falls
  back to the older drafts' `meta.$schema` classification; a current
  document still carrying `$schema` reads, counted in the one legacy warning.
- An absent `meta.crs` means `OGC:CRS84`, and coordinates are always longitude
  then latitude; `EPSG:4326` reads the same way, and the writer leaves the CRS
  out for WGS84.
- The schema renamed tokens, which the writer follows and the reader takes
  in either spelling: UPPER_SNAKE `wire_data.kind`, `line_geometry.earth_model`
  and `dc_control` (`DROOP`), `STATCOM` for `DSTATCOM`, `PU` for
  `VA_FRACTION`, and the regulators' `voltage_ratio` (with `_min`/`_max` and
  `time_series` keys) for `tap_ratio`.
- Line and linecode `s_max` have one entry per conductor. A per-phase line
  `s_max` from an older document reads per conductor with the neutral
  unbounded; the writer drops an `s_max` of any other length.
- The writer never states a value the schema rejects: a non-positive rating,
  nominal voltage, tap or ratio, a control law of the wrong shape or without a
  `voltage_reference`, or a bus bound the bus cannot carry is dropped with a
  finding, and a record whose required rating or nominal voltage is not
  positive is dropped whole. The reader checks the schema's semantic rules
  (neutral and phase-count bounds, frequency consistency, control
  breakpoints, Volt-Watt and Volt-VAr limits, per-conductor `s_max`, wire
  and load requirements).
- A document from an older BMOPF draft (including the `bmopf-report` drafts
  and the early draft PowerIO 0.11 wrote) reads as BMOPF and is reported once
  with the new `READ.BMOPF.SCHEMA_LEGACY` warning. A current document that
  uses the `v_min`/`v_max` or `vn_max` spelling gets the same single warning.
  Writing a legacy document produces the current schema; only a source that
  states it is echoed byte for byte.
- Removed every version-bearing BMOPF name: the `bmopf-json@<version>`
  output tokens (a token naming a version is refused with a pointer to
  `bmopf-json`), `BmopfSchemaVersion`, `BmopfEmitOptions::schema_version` and
  `with_schema_version`, `BMOPF_SCHEMA_VERSION`, and
  `BmopfEmitOptions::sideload_coordinates`. `BMOPF_PROPOSAL_URL` is now the
  function `bmopf_proposal_url()`, and `BMOPF_SCHEMA_ID` moved from the writer
  to the schema pin; the version reports of the C ABI (`pio_schema_report`)
  and Python (`powerio.versions()`) state the schema's `$id` as
  `bmopf_schema`. The Rust crate and the Python package ship the one schema
  at `schemas/bmopf/bmopf.schema.json`.

**Conversion fidelity**

- PowerModels JSON and egret JSON carry, as keys those tools leave alone and
  PowerIO reads back, what their standard fields cannot: area records, case
  metadata, system frequency (egret), source element identities, branch
  rating sets beyond the three ratings, each element's untyped fields, the
  detailed connectivity hierarchy, bus locations and branch routes with their
  coordinate reference, transformer and switched shunt controls, generator
  regulation and active power control, IIDM HVDC line detail, and for egret
  MATPOWER's generator capability columns and the dcline cost.
- The MATPOWER reader reads a solved case's branch flow columns `PF`, `QF`,
  `PT`, and `QT`, which it used to discard, and the writer states them when
  every branch has a solution.
- The PMD ENGINEERING writer writes back a generator control mode the source
  stated instead of always writing `FREQUENCYDROOP`.
- With these and the format fixes above, the conversion matrix has 25 more
  lossless cells than 0.11, 26 fewer dropped ones, and no cell is worse.

**Carried from 0.11.10**

- Everything in [0.11.10](#01110): the OpenDSS helper line nodes (#765),
  absent line ampacity (#762), names OpenDSS cannot carry (#770), BMOPF
  provenance (#763), the libsqlite3-sys advisory fix through rusqlite 0.41
  with the Rust 1.89 MSRV, and the dependency bumps (#749, #751, #752,
  #753, #754, #760, #793).

**Carried from 0.11.11**

- Everything in [0.11.11](#01111): XIIDM terminals for static var
  compensators and for equipment without a stated terminal in partial
  substation data (#831, #832), Egret `null` points for unlimited branch
  ratings (#828), the winding reactance base of a generated CGMES phase tap
  changer (#829), letter-case fallback for OpenDSS companions supplied as
  named buffers (#812), absolute include detection on every platform for
  GridLAB-D and OpenDSS, the Python classifier cleanup, and the Windows
  architecture map check (#833, #834).
- Unlike 0.11.11, which still reads a native Egret numeric `0` rating as
  unlimited, 0.12 reads it as the zero thermal limit Egret enforces, since
  0.12 ratings use zero for a zero bound and positive infinity for no bound.
  See [Numeric thermal ratings](docs/src/migration-0.12.md#numeric-thermal-ratings)
  (#828, #841).

**Carried from 0.11.12**

- Everything in [0.11.12](#01112): XIIDM and JIIDM extensions for equipment
  that is not written (#837, #839), the native pandapower piecewise cost
  anchor (#840), Python table getters that read only the requested table
  (#842), and the pandapower 3.5.6 validation oracles (#851).

**Contributor credit**

- @frederikgeth authored the collection/archive stack (#775, #776,
  #802 through #812, #814) and identified the shunt-status, scaling, typing,
  naming, and switch-rating review follow-ups.
- @MohamedNumair authored the CIM16/layout and OpenDSS safe-name changes
  (#768, #770), fixed PyPSA HDF5 metadata handling, and contributed the
  convention and retained-document reviews in #821.
- @BurhanAbdullah authored the absent OpenDSS ampacity correction (#790)
  and the collection SINCAL option type check (#845).
- @qian-harvard preserved foreign PowerModels/Egret extension-key values and
  strengthened refusal of executable HDF5 attribute metadata in #821.
- @samtalki integrated the release, compatibility migration, adapters, and
  review follow-ups in #821 and #823. Original contributor commits and
  coauthor attribution are retained.

## 0.11.12

**XIIDM**

- XIIDM and JIIDM output omit an `activePowerControl` or `slackTerminal`
  extension when its target equipment cannot be written, and report
  the format's `FIELD_DROPPED` diagnostic alongside the equipment's existing
  loss report.
  Partial substation data could previously leave an extension referring to
  absent equipment, making the output invalid (#837, #839).

**pandapower**

- Piecewise costs read from `pwl_cost` start at the first power times the
  first marginal slope, matching pandapower's native objective. Previously
  PowerIO started every curve at zero, shifting costs whose first power was
  nonzero. Emission now diagnoses an objective shift by comparing with that
  native anchor, rather than assuming every nonzero first cost is lost (#840).
- The validation oracles and the `bench` extra use pandapower 3.5.6 instead
  of 3.2.2 (#851).

**Python**

- Python table getters read only the requested table. Distribution tables
  remain accessible when a network carries component coordinates; the tagged
  IR wrapper no longer causes a missing-field error (#842).

## 0.11.11

**XIIDM**

- XIIDM written from a network without stored substation data gives each
  static var compensator a terminal on its bus. PowerIO used to reject its own
  output when a compensator came from a PSS/E FACTS record (#831, #832).
- XIIDM written from a network with partial substation data, such as PSS/E
  substation data that names only some equipment terminals, gives each load,
  generator, battery, shunt, static var compensator, line, and transformer
  without a stated terminal a terminal on its bus, and reports each one as
  `EMIT.XIIDM.VALUE_DEFAULTED`. In a node breaker voltage level the terminal
  is a new node joined to the bus's node by an internal connection. Equipment
  that still has no bus or node, such as equipment at a bus outside every
  stated voltage level, is left out and reported as
  `EMIT.XIIDM.RECORD_DROPPED`. Such equipment used to be written without a
  terminal, which PowerIO and PowSybl reject, or, for a load, generator,
  battery, shunt, or compensator outside every voltage level, left out
  without a report (#832).
- XIIDM output reports `EMIT.XIIDM.FIELD_DROPPED` when a static var
  compensator read from PSS/E controls the voltage of a remote bus that has no
  terminal to name. The compensator then controls the voltage at its own
  terminal, to the remote bus's setpoint (#832).

**Egret**

- Egret time-series output writes `null` for an unlimited branch rating
  instead of `0`, which Egret enforces as a zero thermal limit, and the reader
  accepts `null` rating points. PowerIO 0.11.10 and earlier reject `null`
  rating points, so read such output with 0.11.11 or newer. A numeric zero in
  a native Egret file still reads as unlimited, as before; refusing it is
  planned for 0.12 (#828).

**CGMES**

- A phase shift that PowerIO writes as a new phase tap changer states the
  changer's reactance on end 1's base, the base of end 1's own reactance.
  Reading such a file back no longer reports a false tap-step reactance
  deviation when the transformer's tap ratio is not one. No branch value
  changes. Files written by 0.11.0 through 0.11.10 still state the old
  reactance and still read back with the deviation; regenerate them from the
  original network to remove it. The 0.11.10 release notes now also state
  that CGMES files written by 0.11.0 through 0.11.9 with a nonzero to-side
  transformer shunt read back with a different shunt (#829).

**OpenDSS**

- An OpenDSS deck supplied from memory, as a file tree
  (`Source::from_memory_tree`) or as a primary buffer with named companions
  (`Source::with_named_buffer`, Python's named buffers, and C's
  `pio_source_from_memory_with_buffers`), resolves a `Redirect`, `Compile`,
  or `Buscoords` name that differs from a supplied path only in letter case,
  as decks written on Windows often do (`linecodes.dss` against
  `LineCodes.DSS`). Such an include used to fail with
  `READ.DSS.INCLUDE_LOAD_FAILED` and leave an incomplete network. An exact
  name still wins, a name that matches several supplied paths is refused
  rather than guessed, the dependency keeps its supplied path as its id, and
  files read from disk are unchanged (#812).

**GridLAB-D and OpenDSS**

- An include path in a GridLAB-D or OpenDSS case counts as absolute on every
  platform when it starts with `/` or `\` (including a network share such as
  `\\server\share`) or with a drive letter and a separator (`C:\` or `C:/`),
  since a case written on one system can be read on another. GridLAB-D used
  to recognize only a leading `/`, so on Windows a project with an include
  such as `C:\feeder\load.glm` was relocated when it should have been refused,
  and OpenDSS missed `C:\` paths on Linux and macOS and `/` paths on Windows
  (#832).

**Python**

- The package metadata no longer lists Python 3.9 and 3.10, which the
  package has not supported since it began requiring Python 3.11.

**CI**

- The architecture map check recognizes the `tests/` workspace members on
  Windows, where cargo reports paths with backslashes (#833, #834).

## 0.11.10

**OpenDSS**

- Preserve the last winding selected by native DSS array setters, so later
  scalar winding properties apply to the intended winding.

- OpenDSS written from a network whose source cannot be a native `Vsource`,
  such as a distribution CIM or MG-RAVENS feeder, now reduces in
  PowerModelsDistribution. The per-conductor source helpers and the ideal
  switch equivalent number their private bus after the nodes they join, so
  every helper `Line` names the same nodes at both ends, as PMD's Kron
  reduction requires. Phase B and C source helpers used to join node 1 to
  node 2 or 3. The circuit is electrically unchanged (#765).
- Preserve absent OpenDSS line ampacity instead of materializing the
  engine's 600 A default as a typed BMOPF `i_max` or PMD `cm_ub`; retain
  explicitly declared and inherited emergency ratings (#762). PowerIO
  intentionally treats these engine defaults as void, which differs from
  PowerModelsDistribution's parser behaviour. A `switch=yes` Line, with or
  without an unrated LineCode, and an ideal switch written to canonical
  OpenDSS and read again keep an unstated rating unstated.
- OpenDSS output replaces the characters OpenDSS cannot carry in a name
  (whitespace, `,`, `=`, quotes, brackets, `!`, `//`, and a `.` in a bus
  id) with `_` in element, line code, bus, and circuit names and in every
  typed reference to them, and reports each replacement. A network with free
  text names, such as one read from CIM, used to be refused when a bus id
  held such a character and otherwise written verbatim into a deck that
  did not parse back. A generator and an IBR that both write as a dss
  `Generator` share one rename scope, so a renamed IBR cannot take a
  generator's name (#770).

**BMOPF**

- BMOPF reading no longer checks free-form `meta.provenance` entries as schema
  fields, so a provenance key such as `length` raises no
  `READ.BMOPF.FIELD_NOT_A_NUMBER` finding, and the finding's pointer into the
  BMOPF document moves to the `source_pointer` detail, so a module carrying it
  serializes to PowerIO IR (#763).

**Conversion fidelity**

- Canonical pandapower JSON uses the 3.2.1 package profile and its 3.1.0 data
  format, with only the modern split P/Q ZIP-load columns. Mixing those fields
  with legacy aggregate columns could make native format migration fail.
  Legacy input remains readable; default native imports preserve the ZIP
  fractions and scaling and can run a power flow.

- Preserve Egret shunt service flags and keep partial or foreign-shaped result
  fields from acquiring another format's units. Operating-point overrides clear
  inherited branch solutions instead of exporting stale flows. Time-series
  output checks scalar losses, deduplicates identical findings and accumulates
  varying fields without holding every full JSON document in memory.
- Retain the distribution CIM default of 60 Hz when frequency is absent,
  independent of namespace version; explicit frequencies still take precedence.
  Reset XfmrCode winding selection after changing the winding count.
- Report nested non-finite extension values instead of silently deleting them,
  and report identities on component tables Egret does not write.

- CGMES ratings consistently prefer the active value over the equipment
  default. Two-winding transformer current limits use the voltage of the
  terminal carrying each limit, including the low-voltage winding. A differing
  equipment default that canonical output cannot retain is diagnosed.
- Preserve imported CGMES ratio/phase tap-changer identifiers and names in
  canonical output, including modules restored from older IR documents.
- Preserve a two-winding CGMES transformer's terminal admittance when its
  rated winding voltages differ from bus voltages or its secondary ratio tap
  is nonunit. Follow the common parameter base and primary-shunt L model;
  diagnose nonconforming source conventions and secondary-shunt projection
  loss. Reject invalid active ratios and arithmetic overflow. Diagnose active
  phase magnitudes and tap-step impedance/admittance deviations omitted by the
  calculation projection while retaining their detailed records.
- Canonically emit Egret electrical time series through IR, with labels, optional
  durations and native branch results; reject unsupported variation and invalid
  time axes. C and Julia expose typed time metadata without serializing networks.
- Export exact-commit conversion evidence, coverage deltas and a ranked repair
  backlog; require actual Julia binding execution for a green compatibility gate.

- Read CIM16 LV feeders, text enumerations, inherited wire ampacity and
  Diagram Layout coordinates through the existing distribution model (#768).

- Read and write complete native MATPOWER solved branch flow columns. Partial
  flow sets still produce an explicit loss diagnostic.

- Backport PowerModels and Egret retention of areas, metadata, source identities,
  rating sets, extras, detailed connectivity, locations/routes, controls and
  generator/HVDC detail. These extension fields are retained data; they do not
  imply that the native tools solve every retained feature.
- Preserve a stated PMD generator control mode during emission.

**CI and dependencies**

- `rusqlite` moves to 0.41 (#752, #754), which carries `libsqlite3-sys` 0.39
  and SQLite 3.54. `libsqlite3-sys` 0.38.2 bundled a SQLite that could return
  uninitialized page-cache memory when a database file is opened beside a
  crafted `-wal` file (RUSTSEC-2026-0459, CVE-2026-119375), and the advisory
  failed the cargo-deny check on every build. `rusqlite` 0.41 declares Rust
  1.89, so the minimum supported Rust version rises from 1.88 to 1.89, and
  the `uuid` cap the 1.88 floor needed is lifted.
- `arrow` and `parquet` move to 60.1, `zip` to 9.5.0, `uuid` to 1.29, `sha2`
  to 0.11, and `pyo3` to 0.30, and the PowSybl harness's `pandas` to 3.1.0
  (#749, #751, #753, #760, #793). The adapters follow: sha2 0.11 digests no
  longer implement `LowerHex`, rusqlite 0.41 takes the connection mutably for
  serialization and the progress handler, and pyo3 0.30 makes
  `skip_from_py_object` the default.

## 0.11.9

**PSS/E**

- CZ=2 and CZ=3 two winding impedances are read on the bus voltage base
  again, converting only the MVA base. PSS/E states R1-2 and X1-2 on the
  winding voltage base under every CZ, the same base CZ=1 uses, and uses
  NOMV1 only for CW 2/3 ratios and CM 2 magnetizing data, so the
  `(NOMV1 / bus base kV)²` factor 0.11.8 applied (#782) described another
  circuit, a near short circuit where NOMV1 states the other winding's
  voltage. The circuit tests #782 added stay, pinned to this reading.
- A two winding transformer with a nonzero magnetizing admittance records
  the factor its reader applied (the square of the tap) as
  `psse_magnetizing_referral` in its extras. The writer divides by the
  recorded factor, so a tap moved after reading no longer restates
  `MAG1`/`MAG2`, and a consumer that moves the tap can keep the admittance
  at bus I (#799).
- A two winding transformer whose winding 2 ratio on its bus base is not one
  records it as `psse_winding2_ratio`. The branch `tap` is winding 1 over
  winding 2 and `r + jx` includes winding 2's squared referral; the ratio
  lets a consumer separate them (#799).
- `Transformer3W::impedance_correction_control_winding` is public, so a
  consumer that moves the controlling winding of a `ZCOD = 1` transformer
  can find it (#799).
- `Transformer3W::to_star_expansion` (and so `expand_transformers_3w`) gives
  each star leg its winding's own impedance correction table and, once the
  transformer is corrected, its nominal star impedance. Correcting the
  expanded network then scales each leg as the native transformer's
  correction scales it; before, the expanded legs carried no tables. `ZCOD =
  1` tables, which scale the pairwise impedances together, stay on the native
  transformer (#801).

**CI and dependencies**

- `jsonschema` moves to 0.60 (#750), and `actions/checkout` to 7 along with
  the minor and patch action updates (#755, #757).

## 0.11.8

**MG-RAVENS and PMD MATHEMATICAL JSON**

- MG-RAVENS JSON (`ravens-json`) parses and writes
  ([#27](https://github.com/eigenergy/powerio/issues/27)). MG-RAVENS is
  LANL's CIM derived microgrid interchange schema
  (lanl-ansi/MG-RAVENS, Apache-2.0); its two profiles share one token and the
  document's classes pick the reader. The balanced profile is a `powerio-tx`
  format following the upstream MATPOWER converter's conventions and maps to
  `BalancedNetwork`; the multiconductor profile is a `powerio-dist` format
  following `opendss2xml` and maps to `MulticonductorNetwork` (per phase
  segments and loads, `PerLengthPhaseImpedance` matrices, tanks with catalog
  end records and tests, `EnergySource`, machines and power electronics,
  shunt banks, switches). `powerio_tnd::formats::ravens` reads a document
  into whichever network its profile states and refuses a mixed one; the
  facade, the CLI, and `.json` detection route through it. Both writers use
  deterministic mRIDs and are byte stable across write, read, write. The
  multiconductor profile states a grounded terminal as a CIM `Ground`, a
  wye load's return on the neutral and whether it is grounded, a four wire
  segment's neutral conductor, each segment end's own phase code (so a
  lateral landing on another phase keeps both ends), `Yn` for a bank whose
  neutral is grounded, and an unbalanced source as one single phase
  `EnergySource` per conductor (`EMIT.RAVENS_DIST.SOURCE_SPLIT`); a segment with
  a conductor outside the CIM phase identities is dropped with a finding.
  Mohamed Numair wrote both readers and writers; this release ports them
  onto the shared `powerio-dist` and `powerio-tx` hubs (#746).
- PowerModelsDistribution MATHEMATICAL JSON (`pmd-math-json`) parses and
  writes ([#645](https://github.com/eigenergy/powerio/issues/645), proposed
  by Robert Ferrando). The writer follows `transform_data_model`: PMD's
  transformer loss model, sources as generators behind their Thevenin
  impedance, `calc_voltage_bases`, `make_per_unit!`, and Kron reduction of
  grounded neutrals (`PmdMathEmitOptions::kron_reduce`), with the `map` PMD
  writes. The reader folds through the map, restores the neutral a Kron
  reduced wye load returns on as a grounded bus terminal, and restates
  winding impedances on the emergency rating, which it reports since the
  MATHEMATICAL model carries no winding power rating. A load without a
  nominal voltage takes the bus base and an island no stated base reaches
  takes a load's nominal voltage, each with a finding. The tests compare the
  writer field by field against PMD v0.16 exports of five PMD cases, vendored
  under `tests/data/dist/pmd/math/` (BSD-3), and hold write, read, write to
  byte identity. The ENGINEERING reader points a MATHEMATICAL document at the
  new token (#746).
- `powerio_core::cim`: the vocabulary the CIM derived formats share, namely
  deterministic UUIDv5 mRIDs, the phase letter and terminal conversions
  (`1` to `4` and `a` to `n` both read), `PhaseCode` expansion, and MG-RAVENS
  profile detection. The distribution CIM and CGMES formats keep their own
  helpers for now.
- The `.json` classifier sends a document with PMD's `data_model` marker to
  the PMD readers even when its tables are shaped like PowerModels'. RAVENS
  profile detection reads decoded class identities and class containers;
  object names and descriptive text do not select a profile.
- MG-RAVENS and distribution CIM keep each element's `IdentifiedObject.mRID`
  when a feeder converts between them (transformers excepted: RAVENS keys
  them by the enclosing PowerTransformer, CIM by the tank). The multiconductor
  RAVENS reader counts an open delta tank's phase to phase end as one phase,
  reads transformer terminals stated once on the `PowerTransformer` and the
  `TransformerEnd.RatioTapChanger` end pointer (the layout of the upstream
  IEEE 13 example), and both RAVENS directions state
  `ShortCircuitTest.leakageImpedance` as `opendss2xml` writes it and
  PowerModelsDistribution's RAVENS reader inverts it: the pair's percent
  impedance magnitude, resistance included, times the end's base ohms.
- RAVENS preserves disabled voltage regulators, isolated bus voltage bases,
  distribution source impedance, finite transformer neutral impedance,
  conductor order, and load voltage references. Unsupported representations
  produce specific findings. PMD MATHEMATICAL restores eliminated transformer
  neutrals, keeps degree/radian and shunt-unit conventions, and preserves
  leakage impedance and unbounded ratings when recovering transformers.
  Malformed allocation dimensions are rejected before matrix construction.
- Reject nonzero RAVENS transformer impedance or no-load loss when its input
  voltage, rating or test power base is unusable, instead of reading it as an
  ideal transformer. Name the affected tank, winding and field in the error.
- Reject an explicitly invalid balanced RAVENS `baseMVA` before per-unit
  conversion, and diagnose skipped loads, shunts, generators, sources, lines
  and transformer windings that lack usable terminals.
- Project Kron-reduced PMD delta loads onto three phase coordinates, preserving
  each conductor pair and ZIP part. Keep the explicit-conductor model when a
  three-phase basis is unavailable. Refuse RAVENS transformer impedance
  emission when a nonpositive or nonfinite winding rating makes its base
  undefined.
- Apply the complex neutral Schur complement to switch impedances, including
  shared linecodes, before declaring PMD MATHEMATICAL output Kron reduced.
- Restore implicit wye earth returns in RAVENS output while keeping existing
  floating neutrals separate. Preserve switch subclasses supported by the
  upstream schema and both conductor orders in split-phase codes.
- Preserve PMD pairwise voltage bounds during fresh MATHEMATICAL emission and
  rebasing; report their loss in ENGINEERING and RAVENS output.
- Keep non-Kron PMD MATHEMATICAL transformer loss branches on the internal
  phase terminals, including external phase-B and phase-C windings.
- Convert MG-RAVENS line-to-line voltage limits to phase-to-ground bounds
  and back, and keep balanced bus voltage anchors ahead of line base-voltage
  hints. Preserve coupled Thevenin impedance when splitting an unbalanced
  source by emitting one shared impedance branch.
- PMD MATHEMATICAL emission retains purely resistive or reactive source
  impedance. MG-RAVENS emission respects line ampacity overrides, including
  distinct limits on segments sharing a linecode.
- MG-RAVENS reading keeps a segment's ampacity on the segment, so an unrated
  segment sharing its linecode stays unrated. PMD MATHEMATICAL emission takes
  the grounding flags of a source's virtual bus from the parent bus terminals
  the source connects to, so a phase restricted source writes consistent
  `terminals` and `grounded` arrays.
- PowerIO IR documents can record the two new formats: the schema
  `pio-ir/2/0.11.8/schema.json` adds `ravens-json` and `pmd-math-json` to the
  source format names. The IR version stays 2, C ABI 7 is unchanged, and the
  0.11.7 schema file is unchanged.

**OpenDSS, PMD, and BMOPF output**

- OpenDSS lines that keep an assigned LineCode unchanged share one per meter
  linecode named after it instead of one copy per line, so the BMOPF JSON of a
  50,353 line city model falls from 171 MB to 73 MB (#785).
- Preserve cached OpenDSS line impedances after base-frequency or earth
  resistivity edits instead of replacing them with shared LineCode values
  (#787).
- PMD time-series profiles keep PMD's meaning in BMOPF output. PMD's
  `replace` defaults to true, so a bare `values`/`time` profile replaces a
  load's power rather than multiplying it. In BMOPF 0.2.0 output, a PMD load
  shape that states `replace: false`, has no nonzero offset, and has no time
  axis or a numeric one becomes an active BMOPF profile on the loads that
  reference it, with its time axis converted from hours to seconds; the active
  profiles must share aligned finite steps. Any other PMD profile, and every
  profile in BMOPF 0.1.0 output, stays verbatim under `extras.time_series`
  with an `EMIT.BMOPF.RETAINED_SOURCE_ONLY` diagnostic. Every snapshot of a
  PMD multinetwork fixture is validated (#744, #771).
- PMD ENGINEERING JSON: a ZIP load is written as PMD spells it (`ZIP`, with
  `zipv` only when the coefficients are known) and read under both `ZIP` and
  `ZIPV`; a switch keeps its linecode's rating and impedance fields; an empty
  `name` is a network without a name.
- Keep ideal switches at zero impedance in PMD ENGINEERING and preserve the
  exact OpenDSS switch equivalent when only identity metadata is retained.
- Keep nonuniform per-phase ZIP coefficients in PMD ENGINEERING output by
  emitting separate phase loads.
- OpenDSS writer: a network whose name is empty writes `Circuit.converted`,
  as a nameless one does, instead of `New Circuit.`.

**Multiconductor OPF preparation**

- Add bounded fixed-PF coefficients to MC IVR preparation, avoiding the loss
  of tiny signed PF values in `tan(acos(abs(pf)))`. Keep the legacy Q/P ratio
  only when finite; consumers should assemble from the bounded coefficients
  (#743).
- Reject neutral and earth endpoints during MC IVR DELTA coil preparation,
  including THREE_LEG inverters and DELTA transformer windings. Explicit
  terminal conventions are honored; valid phase-to-phase coil order is unchanged
  (#742).

**PSS/E**

- Preserve apostrophes in PSS/E RAWX `caseid.title1`; normalize embedded line
  terminators only (#745).
- Rescale PSS/E CZ=2 and CZ=3 two-winding transformer impedances by
  `(NOMV1 / bus base kV)²` before referring them to the bus base, including
  RAWX. A transformer whose NOMV1 differs from its bus base kV now reads the
  impedance the case states; CZ=1, zero NOMV1 defaults and three-winding
  transformers are unchanged (#772, #782).

**PowerModels**

- PowerModels JSON reads and writes an optional `base_frequency` (Hz), a
  PowerIO metadata extension, so a stated 50 Hz network keeps its frequency
  through parsing, dictionary construction and fresh PSS/E RAW output. Without
  it the default stays 60 Hz; an invalid value is refused (#773, #783).
- Validate PowerModels bus IDs and equipment references before converting
  them into canonical bus identifiers, rejecting missing or out-of-range IDs
  instead of silently casting defaults (#767).

**pandapower**

- Reject pandapower split-table rows whose cell count does not match the
  declared columns, rather than silently defaulting missing electrical values
  (#766).

**Geographic layers**

- Write `GeoLayer::to_geojson` straight from the typed features instead of
  building a `serde_json::Value` per coordinate. The text is unchanged, and a
  city-scale distribution layer writes three to five times faster (#784).

**Python**

- Require Python 3.11 or newer: 3.9 and 3.10 are past end of life. Wheels
  are `cp311-abi3`, and the `bench`, `pandas` and `mcp` extras drop their
  Python version markers (#786).

**CI and tests**

- The x86_64 macOS wheel smoke test runs under an x64 Python 3.12 instead of
  the runner's system Python 3.9, which the `cp311-abi3` wheel does not
  support (#788).
- The macOS jobs of the Python and release binary workflows move from macOS 14
  to macOS 15 (#779).
- The GridFM tests run the release CLI with the pinned CPU PyTorch and GridFM
  GraphKit stack, and Miri runs the C ABI ownership regression (#780).
- Remove the obsolete Julia companion pin now that the required bindings have
  merged upstream (#744).
- `actions/upload-artifact` moves to 7, `actions/download-artifact` to 8, and
  `actions/setup-node` to 7 (#756, #758, #759).
- Pull request CI checks the distribution validation aggregate and the Docs
  workflow's build and deploy conditions (#620). The browser converter tests
  download and reimport all seven distribution outputs (#794).
- The conversion matrix gains the MG-RAVENS profiles and PMD MATHEMATICAL
  JSON as formats and the MG-RAVENS example and a PMD two winding case as
  cases; an OpenDSS readback in the matrix now loads the bus coordinate
  sidecar, and the report names the codes of any error severity finding.
- Compare physical circuits and source constraints for every distribution
  RAVENS corpus conversion, with explicit diagnostics for supported projections.
- Independent validation now checks fresh RAVENS output through PowerIO IR
  against the pinned native schema and converter profile, and compares
  RAVENS-mediated PSS/E and PowSybl imports with direct native imports.
  The conversion matrix retains fixture-labelled field differences and tests
  electrical changes independently of unrelated metadata warnings.
- Add regression coverage proving that preserving a reference bus does not
  mark an island supplied when no in-service balancing generator exists
  (#714).

**Documentation**

- Clarify that `BusType::Ref` follows the source format's reference/slack
  convention; angle reference and balancing-source semantics are not universal
  invariants (#712).
- The `powerio-synth` README points to `tellegen-synth` for synthetic grids of
  real map regions (#764).

## 0.11.7

**AC optimal transmission switching**

- Add typed AC optimal transmission switching to `powerio-prob`
  ([#671](https://github.com/eigenergy/powerio/issues/671)).
  `AcOtsInstance` is an AC OPF base plus switching options:
  - which branches may switch;
  - per-branch opening and closing costs;
  - an islanding policy: `forbidden` keeps every island of the initial
    topology in one piece, so a base that already has several islands stays
    valid and only a split is refused, and `allowed` lets islands split;
  - budgets on open branches and on status changes;
  - branch current limits, either stated per terminal or derived as
    PowerModels' `calc_current_limits!` derives them.

  The instance keeps every physical branch and its initial status.
  - `validate_topology` checks a final status vector and returns its
    switching cost. Under either policy it refuses a topology that leaves
    buses that had a generator in an island with none, because no load is shed
    or de-energized.
  - `fix_topology` derives the AC OPF to solve and reports what it discards.
  - `AcOtsSolution` attaches that AC OPF solution, after checking that it
    solves exactly the fixed problem and that open branches carry no flow.

  The new objective term `branch_switching_cost` adds the switching cost to
  the objective. No solver or formulation is included.
- PowerIO IR reads and writes `powerio.AcOtsInstance` and
  `powerio.AcOtsSolution`, and the objective terms gain
  `branch_switching_cost`. The IR version stays 2. The schema snapshot is
  `pio-ir/2/0.11.7/schema.json`. The schema compatibility test now lets a
  union of constant-tagged alternatives gain alternatives, as it already let
  lists of allowed names gain names.
- New facade functions:
  - `to_ac_ots_instance` and `to_ac_ots_instance_with_options` build or
    reconfigure the instance from a network, AC OPF, or AC OTS module.
  - `ac_ots_instance_from_base` combines an AC OPF base with explicit options.
  - `fix_ac_ots_topology` derives the AC OPF over a final topology.
  - `ac_ots_solution` attaches that AC OPF's solution.
  - `materialize_ac_ots_solution` returns the network with the final statuses
    and solved values, which is what `emit` should write. Emitting an AC OTS
    solution directly is refused.
- Python reads the two types as `powerio.AcOtsInstance` and
  `powerio.AcOtsSolution` and covers the whole workflow
  ([#699](https://github.com/eigenergy/powerio/issues/699)):
  - `PioModule.to_ac_ots_instance()` builds the default instance and takes
    the switching options as keyword arguments: `switchable`,
    `switching_costs`, `islanding`, `max_open`, `max_switched`,
    `current_limits`, and `stated_current_limits`.
  - `AcOtsInstance.options` returns the stated options and
    `AcOtsInstance.branches` one row per branch: its identity, initial
    status, whether it may switch, its switching costs, and its stated and
    applied current limits.
  - `AcOtsInstance.validate_topology(closed)` checks a final topology and
    returns its switching cost, and `AcOtsInstance.fix_topology(closed)`
    returns the AC OPF instance over it with the diagnostics for what it
    drops.
  - `AcOtsSolution.from_ac_opf_solution(instance, closed, solution)`
    attaches an AC OPF solution, with the same checks as Rust and C.
  - `AcOtsSolution` gains `branch_closed`, `switching_cost`,
    `branches_open`, `branches_switched`, `objective`, and
    `solved_network()`, which returns the network with the final statuses and
    solved values, as C's `pio_ac_ots_solution_materialize` does.
- C ABI 7 gains these entry points:
  - instance: `pio_value_ac_ots_instance`, `pio_module_to_ac_ots_instance`,
    `pio_module_to_ac_ots_instance_with_options`, `pio_ac_ots_instance_create`,
    `pio_ac_ots_instance_options`, `pio_ac_ots_instance_branch_at`,
    `pio_ac_ots_instance_validate_topology`, `pio_ac_ots_instance_fix_topology`;
  - solution: `pio_value_ac_ots_solution`, `pio_ac_ots_solution_create`,
    `pio_ac_ots_solution_summary`, `pio_ac_ots_solution_branch_closed_at`,
    `pio_ac_ots_solution_materialize`.

  It also gains the structs `PioAcOtsOptions`, `PioBranchSwitchingCost`,
  `PioBranchCurrentLimit`, `PioAcOtsOptionsView`, `PioAcOtsBranchView`, and
  `PioAcOtsSolutionView`, and the error code `BIND.CAPI.INVALID_ARGUMENT`.
  The generic calculation accessors (network, instance, objective terms,
  constraints, termination, objective, and named quantities) accept the AC
  OTS kinds. PowerIO.jl binds them in
  [PowerIO.jl#178](https://github.com/eigenergy/PowerIO.jl/pull/178).

**HVDC**

- HVDC lines enter the balanced power flow instances and the DC OPF
  preparation as fixed bus injections (#572). The canonical interface is the
  named bus-to-device terminal view `Hvdc::calc_bus_to_device_powers`, which
  returns `HvdcTerminalPowers`: at each end, active and reactive power
  positive from that end's AC bus into the HVDC system (both converters and
  the DC line as one device), the direction AC branch terminal flows use, so
  `p_from + p_to` is the active power lost. The stored `pf`, `pt`, `qf`, and
  `qt` keep MATPOWER's `dcline` signs throughout 0.11.x, in Rust, PowerIO IR,
  and the C ABI; the view converts them in one place (`p_from = pf`,
  `q_from = -qf`, `p_to = -pt`, `q_to = -qt`), and changing the stored
  representation waits for an agreed migration (#700). A line sending 100 MW
  and delivering 97 MW, its converters absorbing 30 and 25 MVAr, has terminal
  powers `(100, 30)` and `(-97, 25)` and a 3 MW loss. Each bus receives the
  negative of its terminal power: `IndexedNetwork::p_hvdc` and `q_hvdc` fold
  each in service line onto its terminal buses, `DcPfInstance` and
  `AcPfInstance` add the injections to each bus's stated net injection, and
  the DC OPF preparation carries them as `p_hvdc`, so `fixed_withdrawal` is
  now `pd + gs + p_shift - p_hvdc` and the bundle adds `p_hvdc.mtx`. A PSS/E
  two-terminal DC line therefore moves its scheduled power between the AC
  systems it joins, and a MATPOWER `dcline` row injects what MATPOWER's
  `toggle_dcline` injects. A line that is out of service, or whose terminal
  bus is isolated or undeclared, injects nothing. `HvdcTreatment::Ignore`
  gives the earlier result through `DcPfInstance::from_network_with_hvdc`,
  `AcPfInstance::from_network_with_hvdc`, `AcPfInstance::new_with_hvdc`,
  `DcOpfAssemblyOptions::with_hvdc_treatment`, and `powerio dcopf --hvdc
  ignore`. `BalancedNetwork::calc_hvdc_injections` lists the injections, and
  the `BUILD.HVDC.FIXED_INJECTION`, `BUILD.HVDC.IGNORED`, and
  `BUILD.HVDC.TERMINAL_INACTIVE` diagnostics state what was injected or left
  out.

  The PowerIO IR change is additive. `powerio.DcPfInstance` and
  `powerio.AcPfInstance` gain one optional field, `hvdc_treatment`
  (`fixed_injection` or `ignore`, in `pio-ir/2/0.11.7/schema.json`); no
  existing field changes layout or meaning, and IR stays at version 2.
  A document without the field, as every earlier release wrote, reads as
  `ignore`, the calculation it denoted when written: a bus specification of
  -40 MW stays -40 MW, also after `with_network` replaces the network with an
  identical one. Writing states the field only for `fixed_injection`, so an
  instance, alone or inside a stored solution, reads back with the treatment
  it was built with, an `ignore` instance writes the layout earlier releases
  read, and an earlier reader rejects a `fixed_injection` document as an
  unknown field rather than calculate it without the injections. The
  instances `from_network` builds use `fixed_injection`.
  `pio_build_dc_opf_preparation` keeps HVDC lines out, because the ABI 7 bus
  view has no column to state their injection. The AC OPF preparation does
  not carry HVDC injections yet, and GridFM output reports HVDC lines as
  omitted.
- The PSS/E reader reads the VSC DC line section, and the RAWX reader its
  `vscdc` table, into `Hvdc` with two VSC converters; until now the section
  was skipped with a `READ.PSSE.SECTION_UNSUPPORTED` diagnostic and its power
  transfer was lost. The MW-controlling converter (`TYPE 2`) states the
  schedule in MW, positive feeding the AC network. The DC voltage-controlling
  converter (`TYPE 1`) takes the remainder after both converters'
  `ALOSS + BLOSS·Idc` losses (at least `MINLOSS`) and the `I²·RDC` drop at
  its scheduled DC voltage. A fixed power factor converter (`MODE 2`)
  injects the reactive power its factor implies: a positive factor injects
  and a negative one absorbs, at a rectifier as at an inverter, as PowSybl's
  PSS/E importer reads it. An AC voltage-controlling one (`MODE 1`) states
  no reactive power and records its setpoint. `MDC 0`, or a converter with
  `TYPE` or `MODE` 0, reads the line out of service with its schedule kept.
  A record without exactly one `TYPE 1` and one `TYPE 2` converter reads as
  zero power with a diagnostic, and an `RMPCT` outside (0, 100] reads as 100
  with a diagnostic. The converter control fields ride in the
  `psse_vsc_converter1` and `psse_vsc_converter2` extras. PSS/E and RAWX
  output write every line whose converters are both VSC into the VSC
  section, restating the MW-controlling converter's `DCSET` from the line's
  terminal injections (`Hvdc::calc_terminal_injections`), and report a line
  whose stated terminal powers the record's own loss model does not
  reproduce.
- `Hvdc::calc_lcc_operating_point` solves a PSS/E two-terminal (LCC) DC
  line at its AC terminal voltages: the DC current and voltages from the
  record's schedule (`SETVL`, `VSCHD`, `RCOMP`, `RDC`, `MDC`), and each
  converter's firing or extinction angle, commutation overlap, and the
  reactive power it draws, from the six-pulse bridge equations over the
  converter's bridges, commutating resistance and reactance, and transformer
  base, ratio, and tap. The `Hvdc` record states no converter reactive power,
  so this is the analysis-time source for it; nothing new is serialized.
  `calc_stated_state_mismatch` uses it by default for every line with a
  converter record (`LccReactivePower::ConverterModel`, or `Stated` for the
  line's stated `qf` and `qt`), also as `powerio verify --stated-state --lcc-q`
  and the Python `lcc_reactive_power` argument: the bridge reactive demand
  replaces the terminal reactive powers of `Hvdc::calc_bus_to_device_powers`
  and is negated once into the bus injection by the new
  `HvdcTerminalPowers::calc_bus_injections`, the path
  `Hvdc::calc_terminal_injections` now takes too. A line without a converter
  record keeps its stated reactive powers. A line whose record uses
  capacitor commutation, states no converter AC base, or schedules a point no
  angle reaches at a positive power factor (an angle below 90 degrees and a
  positive DC voltage) also keeps them, with a
  `BUILD.STATED_STATE.LCC_MODEL_UNAVAILABLE` warning in the new
  `StatedStateMismatch::diagnostics` (reported by the CLI, and returned as
  `diagnostics` in Python). `Hvdc::has_lcc_converter_record` tells the two
  apart.

  The model and the existing PSS/E two-terminal reader price the DC current
  differently. The reader takes `Id = SETVL / VSCHD`, as if `VSCHD` were the
  rectifier voltage, and stores `pf = SETVL` and `pt = SETVL - RDC·Id²`. The
  model follows PSS/E: `VSCHD` is the inverter voltage plus the compounding
  drop `RCOMP·Id`, so `Id` solves `(VSCHD + (RDC - RCOMP)·Id)·Id = SETVL`.
  For `SETVL` 1000 MW, `VSCHD` 500 kV, `RDC` 10 Ω, and `RCOMP` 0, the reader
  has `Id` = 2.0 kA and `pt` = 960 MW, the model `Id` = 1.9258 kA and 962.9
  MW at the inverter. The stated-state check uses the model's current only
  for the converters' reactive power and keeps the reader's `pf` and `pt` for
  the active power. The reader is unchanged here, since aligning it changes
  conversion output.

**PSS/E and other transmission formats**

- PSS/E shunt FACTS devices read as static var compensators. A FACTS device
  record with `J = 0` has only a shunt element, which PSS/E operates as a
  voltage regulating STATCOM, and the RAW and RAWX readers skipped the whole
  section. Each one now becomes a `StaticVarCompensator` at bus `I`: `SHMX`,
  the shunt limit in MVA at unity voltage, bounds the susceptance at
  `±SHMX / kV²` siemens on the bus base, `VSET`, in per unit of the regulated
  bus base, gives the voltage setpoint, `MODE 0` is out of service, and the
  device regulates its own bus or the bus `FCREG` (`REMOT` before revision
  35) names. `SHMX` limits the shunt current, so the PSS/E reactive limit
  moves with the voltage `V` while a susceptance bound moves with `V²`: the
  bound equals it at 1 p.u. and is 5% tighter at 0.95 p.u. and 5% looser at
  1.05 p.u. A remote `FCREG` without a node has no typed home and is
  reported, as are series devices (`J` nonzero), which stay unmodeled. PSS/E
  and RAWX output write each static var compensator back as a shunt FACTS
  record, restating the retained fields, so a case written back states its
  own records; a compensator from another format reports what the record
  cannot state, such as unequal limits, terminal power, or a control other
  than voltage. RAWX reads and writes the `facts` table. RAW and RAWX bind
  detailed FACTS terminals and regulating nodes, including revision 34's
  trailing `NREG`. Both reading and fresh writing diagnose the current-limit
  approximation. Writers reserve retained names before generated names and
  resolve sanitation collisions consistently in the electrical and detailed
  terminal tables.
- PSS/E impedance correction tables keep every point across continuation
  lines: a leading zero in a continuation line that carries several fields is
  read as data, and only a supported standalone terminator closes the table.
  Points whose `T` values do not ascend are sorted, with a warning (#725).
- PSS/E impedance correction writes no longer lose or misstate an edit. An
  impedance edited after `apply_impedance_correction` is now written, and
  used by the next apply, as the nominal value the table scales, with a
  warning; before, the writer restated the value recorded before the edit.
  A RAW 35 three winding ZCOD=1 transformer with no single adjustable winding
  is written at its present impedance with TAB = 0 and a warning, instead of
  a record PowerIO's own reader refuses. A TAB is written only for a table the
  file states, so a cleared correction or a table the source never stated no
  longer reads back as a dropped reference (a warning lists them).
- PSS/E RAWX now reads and writes transformer impedance correction tables
  (the `impcor` table, one `itable, tap, refact, imfact` row per point),
  closing the last reader gap from #592. Before, the reader reported the
  table as unsupported and every transformer read uncorrected, and RAWX
  output wrote the uncorrected impedance with a TAB naming no table. Rows of
  one table may interleave with another's; a row with table number 0 or
  below, or the all zero point that ends a RAW table, is dropped with a
  warning. A corrected network now reaches RAWX with its tables and nominal
  impedances, as RAW 35 output does.
- TARA contingency statements are read at analysis time. The readers keep
  them as text, as before, because the contingency, subsystem, and monitored
  set layouts are fixed within PowerIO IR 2; the new views read that text.
  `ContingencySet::resolve` binds a statement naming buses by quoted name and
  base kV (`BUSNAMES`, `'NAME 345'`) and one naming a branch by quoted name
  (`BRANCHNAMES`), matching exactly first and then without regard to letter
  case and runs of whitespace, and reports a name matching nothing or several
  elements with the new reasons `no_such_bus_name`, `ambiguous_bus_name`,
  `no_such_branch_name`, and `ambiguous_branch_name`. A case action that
  closes with `DISPATCH` binds as the action ahead of the keyword.
  `ContingencySet::calc_default_dispatch` reads `DEFAULT DISPATCH [UP | DOWN |
  FIRSTLEVEL]` blocks and `ContingencyAction::calc_dispatched_action` a case's
  dispatch block into `SUBSYSTEM`, `BUS`, and `PARTICIPATING MACHINES`
  entries, and `Subsystem::calc_dispatch_rules` reads `PARTICIPATE`, `SCALE
  ALL ...`, `BASELOAD`, `TURBINETYPE`, and `EXCEPT` lines into
  `SubsystemDispatchRule`s. Quoted numeric bus operands keep their identities
  through dispatch blocks, and named operands use the same optional `BUS`
  keywords as numeric ones. Post-file-`END` defaults and non-finite scale
  thresholds remain inert text.
- A `.mon` file with a four-value `MONITOR VOLTAGE RANGE` now reports one
  `READ.MON.VOLTAGE_BAND_ORDER_ASSUMED` remark. The reader takes the first
  pair as the post-contingency band and the second as the pre-contingency
  band, as before, but no public source confirms that order: the PSS/E
  manual documents only a low and an optional high value, and PowerGEM's
  TARA grammar accepts the extra pair without naming it. The remark names
  the line and the order, so a caller can check it against the tool that
  wrote the file. The values read and written are unchanged.
- `MONITOR BRANCHES IN SUBSYSTEM` and `MONITOR TIES FROM SUBSYSTEM` now read
  the PSS/E 35.2 spelling `IN KVRANGE lo hi` as the TARA `KVRANGE lo hi`
  tail. Before, such a line was kept as text with
  `READ.MON.STATEMENT_UNRECOGNIZED` and monitored nothing. The writer states
  the `KVRANGE lo hi` form.
- `SharedPsseEquipmentIndex` is a PSS/E equipment index that can be built
  once and kept beside its network, for example in a `OnceLock` next to an
  `Arc<BalancedNetwork>`. `SharedPsseEquipmentIndex::new` takes an
  `Arc<BalancedNetwork>` or an owned network, and `index()` hands out the
  borrowed `PsseEquipmentIndex` without rebuilding it, so `resolve_with` and
  `expand_with` give the same results as before; the borrowed index is
  unchanged (#654).
- Surge JSON has no three-winding transformer record. Writing a case that has
  them now reports each one with `EMIT.SURGE.RECORD_DROPPED`, naming it by
  name, source UID, or position and listing its three buses, instead of
  dropping it without a diagnostic (#686).
- A node breaker XIIDM or JIIDM case now writes PSS/E RAWX and revision 34
  and 35 RAW. IIDM numbers nodes from 0 within each voltage level, so two
  levels of one substation repeated node numbers and RAWX output failed. A
  substation whose node numbers repeat or are not positive is now numbered
  from 1, as PowSybl's exporter numbers it, with a diagnostic. Revision 33
  output reports the substation records it drops without the RAWX error text.
- IIDM current limits now reach PSS/E as MVA ratings instead of being dropped
  as unlimited. A branch that states current limits and no MVA rating is
  written with `sqrt(3) * Vnom * I / 1000` at its terminal's nominal voltage,
  sorted into RATE1 to RATE12 as PowSybl's exporter writes them, and a
  diagnostic reports the conversion. A three winding transformer leg that
  states only current limits now reads as winding MVA ratings the same way,
  where it was reported as unmapped; XIIDM output keeps the amperes.
- PSS/E bus numbers and names now survive a trip through XIIDM or JIIDM. The
  writers name a bus `B<n>` with its name as the IIDM name, as PowSybl's
  PSS/E importer does, and the readers take the number back from `B<n>` (or
  from `powerio-bus-<n>`, the id older PowerIO output used) and the name from
  the IIDM name. Bus 10 no longer comes back as bus 5, nor "Bus 1" as
  `powerio-bus-1`. A bus whose id states no number, when others do, is
  numbered after them with a diagnostic.
- The reference bus no longer moves on a trip through XIIDM or JIIDM when it
  hosts only branches. The writers now name a branch or three winding
  transformer terminal there as the slack terminal, as PowSybl does, where
  they wrote none and the reader chose another bus (bus 6 instead of bus 1 in
  PowSybl's eight bus PSS/E export).
- Transformer tap control now crosses between PSS/E and IIDM in both
  directions instead of being dropped one way and defaulted the other. A
  PSS/E winding control becomes an IIDM tap changer with NTP steps spread
  evenly from RMI to RMA, as PowSybl's importer builds it: COD 1 regulates
  voltage at the controlled bus to the middle of VMA and VMI with their
  difference as deadband, COD 2 regulates reactive power, COD 3 becomes a
  phase tap changer regulating active power, and COD 0 a tap changer that
  does not regulate. IIDM tap changers read back as the same COD, CONT, RMA,
  RMI, VMA, VMI, and NTP, for two and three winding transformers. When the
  present ratio lies between steps it becomes a step of its own, with a
  diagnostic.
- A PSS/E bus zone and owner now survive a trip through XIIDM or JIIDM, where
  zone 2 and owner 3 came back as 1 and 1 without a diagnostic. The writers
  state them as the IIDM bus properties `psse_zone` and `psse_owner`, as
  other PSS/E fields IIDM has no field for are stated, and the readers take
  them back.
- Three winding transformers keep more through XIIDM and JIIDM. The star
  point voltage is written as the transformer properties `v` and `angle`, as
  PowSybl writes them, and read back; a winding out of service is written
  as that leg's disconnected terminal, and a transformer with two connected
  legs reads back in service with the third winding out instead of entirely
  out of service; and winding ratings beyond rate A, B, and C (PSS/E RATE4
  to RATE12) are written and read as further limit groups, as two winding
  branches already were. Each of these was reported as dropped before.
- Storage, such as an IIDM battery, is now written to PSS/E RAW and RAWX as
  a load that consumes what the storage injects, as PowSybl's exporter
  writes a battery, with a diagnostic naming the storage fields a load
  cannot state. It was dropped, which changed the bus injections.
- An area's swing bus (PSS/E `ISW`) and interchange tolerance (`PTOL`) now
  survive XIIDM and JIIDM as the area properties `psse_isw` and
  `psse_ptol`, where both were reported as dropped. A swing bus property
  that names no bus of the case is reported on read.
- PSS/E output now names the values it changes instead of changing them
  silently. A two-terminal DC line whose received (or sent) power the
  record's drop model does not reproduce is reported with the value a reread
  gives, and its active power limits and MATPOWER loss model are reported
  as dropped; a case date, forecast distance, source format, or validation
  level is reported as dropped; and an area with no area type, or another
  one, is reported as read back as a control area.

**Balanced-network operations and sensitivities**

- A bus merge (`merge_buses`, and normalization when it merges closed
  switches) now gives the merged bus the overlap of the merged buses' voltage
  limits: the highest `vmin` and the lowest `vmax`. Before, the merged bus
  kept only its own limits. When the limits do not overlap, the merged bus
  keeps its own and the merge says so. A merged bus that takes over a
  reference bus now also takes that reference's voltage angle. Limits or
  reference angles that differ by more than `1e-9` are reported as
  `CANONICALIZE.MERGE.ATTRIBUTE_CONFLICT`, naming the buses.
  `reduce_zero_impedance` still returns zero when its merge fails, for
  example when a jumper would short an ideal transformer with an off-nominal
  tap; the new `reduce_zero_impedance_with_report` returns the same count
  with the merge's diagnostics, including the error that stopped it (#684).
- `assign_island_references` with the per island policy now demotes a
  stated reference bus that hosts no in-service generator, then makes the
  bus of the island's largest `pmax` generator the reference. Before, an
  island could keep a lone reference with no generator behind it, and the
  raw call and per island normalization could pick different slack buses;
  both now pick the same one. When two generators tie on `pmax`, the one on
  the smaller bus id wins (before, the earlier generator row won during
  normalization). `Island::calc_reference_choice` follows the same rule and
  returns `None` for an island no in-service generator supplies. Two
  windings of one live three winding transformer joined by a closed switch
  are still refused; a test now pins that.
- `BalancedNetwork::de_energize_buses` exposes the de-energizing that
  `assign_island_references` applies to an unsupplied island: the buses are
  typed isolated and everything at or touching them goes out of service,
  with no row added or removed. `BalancedNetwork::keep_island` builds on it to
  keep one island in place, returning the buses it de-energized, so data keyed
  by source rows stays valid; `subset_buses` already returns the cut with its
  `BusSubset` row maps (`branch_rows`, `switch_rows`, `generator_rows`, and the
  rest) (#656).
- `calc_stated_state_mismatch` evaluates every bus's AC balance at the
  voltages a case stores, with each device at its stated output: generators
  at `pg` and `qg`, loads through their voltage model at the stored
  magnitude, shunts at their stated admittance, static VAR compensators and
  storage at their stated terminal power, and HVDC lines as fixed
  injections. A case saved from a converged solution closes to the rounding
  of its stored values wherever PowerIO reads the equipment as the solving
  program did, so the residual measures read fidelity. Each bus mismatch is
  the power the network draws minus the stated injection, flagged with the
  attached equipment a residual is commonly traced to (`StatedBusFlags`:
  HVDC and VSC terminals, static VAR compensators, generators on PQ buses,
  three winding transformer star points, merge survivors, voltage dependent
  loads, switched shunts, reference buses, storage, and terminals of
  branches below an impedance threshold), summed per island, and ranked.
  `closure_injections` returns the fixed injections that close the mismatch
  at the flagged buses, and `calc_stated_branch_flows` returns the power
  entering both ends of every branch and winding at the stored voltages. A
  branch with zero series impedance is refused with
  `Error::UnmergedZeroImpedance`, and a closed switch joining two buses with
  `BUILD.SWITCH.CLOSED`, as the PTDF and LODF builders refuse it, until the
  buses they join are merged: the balance stamps branches only, so an
  unmerged switch would show as two equal and opposite residuals. The CLI
  runs it as `powerio verify --stated-state` (with `--top`, `--hvdc`, and
  the existing `--merge-buses SPEC`, such as `switches` or `exact`), and
  Python as `BalancedNetwork.calc_stated_state_mismatch` and
  `BalancedNetwork.calc_stated_branch_flows`.
- PTDF and LODF accept negative branch reactances on the sparse path. A
  series capacitor's negative susceptance can make the reference grounded DC
  bus susceptance matrix indefinite, and the sparse path refused any branch
  with a nonpositive susceptance, leaving only the dense path, which cannot
  hold a 100k bus case. The sparse path now factors with Cholesky while the
  matrix is positive definite, then with `LDLᵀ`, then with LU and partial
  pivoting. It accepts a factorization only when it solves a probe right hand
  side with a normwise backward error below 1e-10 and a relative forward error
  below 1e-4, and refuses the matrix as singular only when every
  factorization fails. `SensitivitySolverPath` gains `SparseLdlt` and
  `SparseLu` (`sparse_ldlt`, `sparse_lu` in metadata), and a nonfinite branch
  susceptance is still refused. The new `calc_ptdf_rows`,
  `calc_ptdf_columns`, and `calc_lodf_columns` return selected PTDF rows,
  PTDF columns, and LODF columns from one factorization and one solve per
  row or column, without forming the full matrices. When every bus is a
  reference bus, the sparse path and the selected-row builders return the
  zero PTDF the dense path returns.
- The PTDF and LODF builders, including the streaming writer, refuse a
  network that still has closed switches with `BUILD.SWITCH.CLOSED` before
  writing any entry. They stamp branches only, so an unmerged closed tie gave
  a singular solve or sensitivities for the wrong topology. Merge the
  switches (normalization does by default) before calculating them.
- `calc_ptdf_by_island` returns a separate sparse PTDF for each connected
  island, with the dense bus positions and source branch rows each local
  matrix covers. It factors and solves once, as the global PTDF does, and
  the existing builders are unchanged.
- The deterministic tree, lattice, and PEGASE-like test network generators
  move into the new `powerio-synth` crate. `powerio-matrix::synth` keeps its
  public types and serialized output by re-exporting them, and
  `powerio gen` is unchanged.

**CIM distribution**

- The CIM reader maps the transformer tank form that GridAPPS-D and CIMHub
  feeders use for single phase, center tap, and regulator banks: each
  `TransformerTank` becomes one transformer, with ratings, resistances, and
  short circuit reactances from its `TransformerTankInfo` catalog entry
  (`TransformerEndInfo`, `ShortCircuitTest`, whose `leakageImpedance` is read
  as the standard magnitude after resolving winding resistance), taps from
  tap changers on its ends, and `NoLoadTest` data in the `%noloadloss` and
  `%imag` extras the dss, PMD, and BMOPF writers read. A
  `TransformerCoreAdmittance` on the `PowerTransformerEnd` form gives the
  same extras. The writer writes tanks read from CIM back as tanks, grouped
  under their `PowerTransformer` with shared catalog entries; other
  transformers keep the `PowerTransformerEnd` form (#680). Fresh tank output
  writes standard impedance magnitudes and clocks derived from the current
  winding layout; producer-specific X-in-magnitude inputs require prior
  normalization.
- Tank imports refuse unsupported phase clocks and inactive or disconnected
  tank, parent, or end states. The `PowerTransformerEnd` form now reads
  `phaseAngleClock` and refuses the same clocks as the tank form. A
  three-winding tank whose load losses leave a pair unstated, or split to a
  negative winding resistance, reads zero winding resistance with a
  diagnostic instead of a negative one.
- An out-of-service switch maps to an open switch, with an explicit
  diagnostic, instead of importing closed. A switch with disconnected
  terminals also opens. Inactive or disconnected non-switch equipment and
  unsupported delta compensators are refused instead of constructing an
  energized or phase-to-ground equivalent (#687).
- The CIM schema harness under `evals/` checks `cim-dist` output against the
  CIM profile schemas in CI. It fails when an expected fixture stops
  producing output, checks nested RDF/XML property values against the
  vocabulary, and reports refusals the baseline does not expect.
- Format discovery names the distribution CIM release and profile: the
  `cim-dist` entry of `powerio::grid_formats()` is labeled
  "CIM distribution (CIM100 cim17v40, GridAPPS-D profile)" instead of
  "CIM distribution". The distribution guide gains a status note listing
  the CIM release, the profile, the validation that runs, and what is not
  mapped yet.

**GridLAB-D, OpenDSS, and the multiconductor model**

- PowerIO reads and writes GridLAB-D `.glm` projects in a static phase
  profile, to and from `MulticonductorNetwork`. `gridlabd` (also `glm` and
  `gridlabd-pnnl`) is the PNNL 5.3 profile the `.glm` extension selects;
  `gridlabd-arras` selects Arras 4.3. Both targets write a directory. An
  unchanged module writes its entry file and acquired include files back byte
  for byte; a fresh, edited, IR-restored, or cross-format network writes a
  canonical `case.glm` from the typed values. Parsing and writing never run
  the simulator. Includes stay inside the project and count against a 64 MiB
  budget before they are read. The profile covers fixed source phasors,
  stated line matrices and overhead, concentric-neutral, and tape-shield
  conductor geometry, P/I/Z and phase-pair loads, parent attachments, fixed
  contacts and switch states, ordinary transformers and fixed regulators,
  grounded center-tapped and triplex services, and fixed solar, generator,
  and battery outputs. Controls and other behavior outside the profile are
  kept as source text or refused before a network is produced, and unused
  library definitions stay in the source with a diagnostic. The IEEE 4, 13,
  34, 37, 123, and 8500 feeders are checked against both GridLAB-D forks and
  OpenDSS. A delta/delta declaration under the NR solver reads as the native
  grounded-wye equivalent with a diagnostic.
- GLM project replay copies only referenced files, retaining unrelated
  supplied buffers on the source module. NR delta-grounded-wye imports and
  canonical output refuse the known unqualified fixed-source zero-sequence
  profile; balanced source edits and the FBS reader retain their existing
  behavior.
- Read fixed wye GridLAB-D capacitor coils and emit their current shunt
  values. Qualify IEEE34 and IEEE123 NR feeders, retain unused equipment
  library entries without instantiating devices, and prevent OpenDSS
  low-voltage defaults from changing unbounded load laws below half nominal
  voltage.
- Declared component locations, including an explicit zero, a partial point,
  and an unknown datum, pass through GLM and PowerIO IR. IR carries them in
  the distinctly tagged `powerio.LocatedMulticonductorNetwork`, which earlier
  readers reject; a network without locations keeps its published layout.
  Neutral reduction and LinDist3Flow preparation carry or record each point.
- OpenDSS load models 1, 5 and 8 retain voltage bands and ZIP dropout in a
  distinct bounded ZIP model, including the native constructor defaults.
  Canonical DSS and IR preserve these limits; Rust can evaluate their power
  factors at a supplied voltage. JSON projections diagnose the lost bounds.
  Source phasors also follow the pinned engine's rounded angle conversion.
  Ordinary OpenDSS loads, which default to `model=1`, now read as bounded
  laws. The multiconductor IVR OPF preparation and the strict LinDist3Flow
  device mapping refuse a bounded law by default, so an ordinary OpenDSS
  feeder needs an explicit choice to reach them:
  `BoundedLoadLawPolicy::ProjectToNominal` on `McAcOpfAssemblyOptions`, or
  the `approximate` or `permissive` LinDist3Flow `unsupported` policy,
  projects each load to its nominal law and reports it
  (`BUILD.MULTI.LOAD_LAW_PROJECTED`, `load_approximated`). `reject` and
  `lower` keep refusing. The legacy C load views reject a bounded law; the
  additive C views listed under bindings expose it.
- OpenDSS static imports now carry full source impedances and ordered
  effective line matrices in the typed network. Canonical DSS output
  preserves independent phase voltages and floating source returns with exact
  equivalent circuits; PMD output no longer invents a second source
  impedance. Source replay remains byte exact. Load voltage-band transitions,
  deferred geometry and several static device states remain compatibility
  gaps documented in the guide.
- OpenDSS feeders resolve ordered overhead and concentric-neutral geometry,
  direct spacing, copied conductor definitions, transformer templates, fixed
  line port states, load shapes applied as static values, PV, storage,
  reactor, and motor states, common-neutral capacitors, and autotransformer
  equivalents into the existing multiconductor records. Unsupported control
  and user-model behavior stays explicit.
- OpenDSS switch semantics change. A line with `switch=y` now reads as a
  closed 1 mOhm line. A SwtControl's `Action` and `Normal` are controller
  settings: they are excluded from the fixed circuit with a
  `READ.DSS.RETAINED_SOURCE_ONLY` warning, and `net.switches()` is empty for
  such files. An explicit `State=` on a SwtControl, or an `Open` or `Close`
  command, is refused with `READ.DSS.LINE_UNRESOLVED`. Before, SwtControl
  state produced typed open and closed switches.
- CLI text failures show the retained component diagnostics, including
  OpenDSS include refusals and unresolved line definitions. Invalid static
  snapshots fail before electrical conversion or IR output; read errors
  retain their original source and diagnostic records.
- Fix multiconductor admittance for two-terminal DELTA capacitor banks: the
  rated reactive power is assigned to the single stamped phase-to-phase coil
  instead of being incorrectly halved by the terminal count. Full multi-coil
  DELTA banks continue to divide the total rating across their physical
  coils. Regression coverage checks both open-delta and three-phase delta
  stamps.
- A two-terminal delta capacitor bank was already stamped at its full
  rating (one coil, B = q / V^2) by the admittance builder since #707. A new
  test pins that the IVR preparation stamps the same value, so the two agree.
- Multiconductor IVR preparation (`build_mc_ac_opf_preparation`) now finds
  its transformer start voltages with a sparse solve. The old dense solve
  held a full row for every equation: about 24 MB and one second at 2,000
  terminals, and most of a gigabyte near 10,000. The sparse solve stores a
  few numbers per terminal and takes under a millisecond on the same 2,000
  terminal case. The start values are unchanged (they agree with the old
  solve to within 1e-12 on the IEEE 13 and 123 node feeders).
- Writing an unchanged OpenDSS project back out still copies every file that
  was supplied with it under `source/`, including files the deck never read,
  but now says so: a remark, `EMIT.DSS.PROJECT_COMPANION_KEPT`, names those
  files.
- PowerModelsDistribution engineering JSON written by PMD's `print_file`
  after `make_multinetwork` (one network per time step under `nw`) no longer
  parses to an empty network with no buses, lines, or loads (#646).
  `parse` now returns a `TimeSeries<MulticonductorNetwork>` with every
  component of every step, ordered by `mn_lookup` time, labeled by the `nw`
  key, and with each step's `time_elapsed` as its duration; the single
  network reader refuses such a document with a message saying so. The PMD
  writer now writes back the `time_series` section and each component's
  `time_series` references instead of dropping them with a warning, and a
  top level value the reader does not type (such as `time_elapsed`) is kept
  and reported instead of ignored. PMD's stock `case3_balanced`, as PMD
  writes it, is now a test fixture in both forms.

**SINCAL**

- SINCAL reading does less work on large projects, and its source-only
  report is truthful (#682). The multiconductor reader reads the `Terminal`
  table once per parse instead of once per element, and the balanced reader
  reads the `OpSer` and `OpSerVal` profile tables once instead of once per
  profiled load and finds terminals and buses without scanning every one,
  which leaves more of the fixed query budget for larger projects. Acquired
  Access table records stop at the first table, row, column, or cell past
  their limits while they are read, instead of after the whole document has
  been decoded, and a cell holding an array or object fails at its first
  token. The balanced reader reports `OpSer` and `OpSerVal` rows as
  source-only unless a selected daily snapshot actually applied a profile to
  a load; before, they were listed as interpreted even when nothing read
  them. The experimental multiconductor writer's readback check accepts an
  off-diagonal line matrix entry that differs from its input by at most
  1e-10 of the matrix's largest diagonal entry, so a line whose zero- and
  positive-sequence values are nearly equal no longer fails on rounding.
- The balanced SINCAL reader now reads a line whose `Line.fr` is not 1. It
  applies `fr` as the multiconductor reader does: the line's current limit and
  thermal rating are `Ith * ParSys * fr`, and its impedance is unchanged.
  Before, such a line was refused. `SincalContainer::archive_with(name,
  ArchiveOptions::default())` builds `.sinx` packaging through an options
  struct that can gain fields later; the `Archive { project_name }` variant
  is kept and writes the same bytes. The multiconductor reader checks the
  line tables' schema once per parse instead of once per line, and its
  mapping report looks up one table instead of listing all of them for each
  element, so a 1,000-line feeder on the 250-table native schema reads in
  about 0.3 s (release build) within the fixed query budget.

**Bindings: C ABI, Python, and Julia**

- C ABI 7 adds island and DC sensitivity entry points, so bindings call the
  Rust routines instead of reimplementing them. `pio_balanced_network_islands`
  returns a `PioIslands` handle over `BalancedNetwork::calc_islands`: per
  island (`pio_islands_at`, `PioIslandView`) its bus positions and ids, its
  reference buses, its in-service generators and HVDC ties, and whether it is
  supplied, plus the buses typed isolated. `pio_calc_sensitivities` returns a
  `PioSensitivities` handle over `calc_ptdf_lodf_with_options`, the routine
  the Python binding calls, with the formula and solver (`auto`, `dense`,
  `sparse`) as options: the dense row-major PTDF (branches by buses, every
  reference bus grounded and its column zero) and LODF, the bus and branch
  axes, the reference bus positions, and the solver path. Only additions; the
  ABI stays 7.
- Add complete borrowed C views for bounded distribution load laws and PF
  prescribed loads (`pio_multiconductor_network_load_details_at`,
  `pio_mc_ac_pf_instance_load_details_at`,
  `pio_mc_ac_pf_instance_load_terminal_name_at`) without changing ABI 7
  layouts. Python parse errors retain structured component diagnostics,
  including refused includes.
- The AC optimal transmission switching entry points and Python classes are
  listed under that heading above. PowerIO.jl binds the AC OTS entry points
  ([PowerIO.jl#178](https://github.com/eigenergy/PowerIO.jl/pull/178)), the
  island and PTDF/LODF entry points
  ([PowerIO.jl#185](https://github.com/eigenergy/PowerIO.jl/pull/185)), and
  the bounded load views
  ([PowerIO.jl#193](https://github.com/eigenergy/PowerIO.jl/pull/193)), and
  follows this release automatically.
- PyO3 moves from 0.29.2 to 0.29.3.

**PowerIO Convert**

- Add PowerIO Convert at `powerio.dev/convert/`: local WebAssembly batch
  conversion with mixed-format detection, project folders and ZIPs, multiple
  outputs, native diagnostics, private downloads, and optional error
  statistics.

**Conversion matrix and CI**

- The conversion matrix grades each cell by its worst finding: exact,
  lossless, restated (the target required a value and the writer supplied
  it), approximate, dropped, or failed. The PR comment shows that level, the
  count of findings at it, and their most common kind, with source parse
  findings in one Source column. The diagonal now checks that a parsed file
  writes back byte for byte. The expected results live in
  `powerio-cli/tests/conversion_matrix.baseline`, one readable line per
  cell, and `POWERIO_MATRIX_BLESS=1` regenerates it. No cell changes the
  model without a finding: PSLF to PSS/E RAW and RAWX (DC line power limits
  and setpoints) and IEEE CDF to PSS/E RAW and RAWX (the case date and the
  area type) did when the grading landed, and PSS/E output now reports them
  (see the PSS/E section above).
- Pull requests now build and smoke-test one Linux wheel (x86_64) and the
  sdist. The five-platform wheel matrix runs on pushes to main and on
  releases, and the browser converter suite on pushes to main, the commits
  releases are tagged from; a pull request that changes the
  converter app, its WebAssembly crate, or the workflows that run it still
  runs the browser suite. A `rust-toolchain.toml` pins the stable channel
  with clippy and rustfmt, so local and CI lints agree.
- A `validate-distributions` job runs `twine check` on the built wheels and
  sdist only after every prerequisite succeeded, so a skipped or missing
  check fails one gate instead of disappearing (#620, rescoped in #716).
- The browser converter suite gives Firefox longer action timeouts and one
  retry on CI, keeping the trace, so a slow runner no longer fails a
  different test on each run.
- The `jsonschema` test dependency moves from 0.56 to 0.59.

**Documentation**

- The README format table lists every supported format, SINCAL included,
  with BMOPF 0.1.0 output and the `gridfm` feature (#710).
- CONTRIBUTING.md describes how work reaches review: an agreed plan in an
  issue first, one change per pull request, a limit on open pull requests per
  author, and contributor credit. CONTRIBUTORS.md recognizes issue-derived
  contributions.
- The BMOPF upstream review state is recorded.

## 0.11.6

- Replace the unreleased SINCAL support crate with `powerio-tnd`: checked integrated
  transmission/distribution composition, cross-model transformations, and optional
  SINCAL adapters. The facade retains its existing format and binding APIs.

- Store nondefault three-winding service states in a distinct nested IR record.
  Older readers reject that representation instead of silently energizing an
  inactive winding. Ordinary legacy all-on/all-off records keep their legacy layout;
  Python table rows retain their existing shape.

- Deprecate the inert `powerio-capi` `arrow` feature and remove its redundant
  CI job and stale Arrow-export build guidance. Maintained source-build commands
  and the shared release feature tuple now omit `arrow`, coordinated with
  PowerIO.jl tooling. The alias remains accepted for 0.11.x patch compatibility;
  its breaking removal is tracked in #673. ABI 7 and real Arrow/Parquet support
  behind `gridfm` are unchanged.

- Apply bounded MATPOWER post-literal demand and impedance conversions, fixing
  case33bw's kW-to-MW and ohm-to-per-unit interpretation. Unsupported or ambiguous
  blocks keep literal values with source-span warnings; unchanged source echo
  stays byte exact and canonical/cross-format output uses converted values.

- Parse caller-supplied file trees entirely in memory, including PyPSA folders
  and OpenDSS projects with nested references.
- An unchanged OpenDSS project that spans several files now writes back
  exactly: `case.dss` is a one-line `Redirect` to `source/<entry>`, and the
  project's files are copied under `source/` with their original paths.
  0.11.5 wrote one canonical `case.dss` instead. Keep the `source/` tree with
  `case.dss`; Python's `EmitResult.text` is `None` for such a result because it
  holds several artifacts.
- Discover grid format names, electrical families, and reader/writer capabilities
  through the Rust facade.
- Add explicit angle-difference policies to DC OPF, AC OPF and AC power-flow
  preparation and `powerio dcopf --angle-difference-bounds`. `PowerModelsPad`
  remains the default zero-centered ±60° policy; `ShiftCenteredPad` centers
  that pad on each branch's phase shift. `Stated` preserves finite stated
  bounds and represents absent sides as infinities; `None` removes both
  bounds. The legacy correction flag still selects the default pad when true
  and `Stated` when false. With padding disabled, the MATPOWER `0`/`0` pair
  and sides at or beyond ±360° now produce absent limits instead of zero-width
  or artificial ±360° constraints. A single zero side stays a stated bound,
  where MATPOWER's `makeAang` reads it as absent. All bounds remain on
  `theta_from - theta_to`.
  Preparation JSON preserves absent sides as `"-Infinity"`/`"Infinity"`;
  bundle vectors use `-inf`/`inf`. The manifest records the selected policy.
  ABI 7 and IR 2 are unchanged.

- Read optional SINCAL drawing locations and line routes through both electrical
  backends. Native bus/terminal identities, derived busbar midpoints and bounded
  omission diagnostics preserve the existing model split and source echo.
  Declared schematic views use Diagram space; other views remain Unknown.
  Ordered bends follow the native manual, and module extensions preserve view
  origin, dimensions, scale and optional CRS fields without transforming them.
  The repository's Access acquisition helper,
  `evals/sincal/import_access.py`, can opt into graphics with
  `--include-graphics`; it is not a `powerio` CLI flag.
  IR and existing geo-layer extraction retain the mapped geometry.

- Add the explicit `sincal-balanced` parser profile for schema-14.8/15.5/16.0 SQLite
  projects and `.sinx` archives, producing `BalancedNetwork`. The first complete
  validated cases include SimBench LV, IEEE18/33 and the student static model.
  Fixed capacitor banks, ideal source voltage modes and inactive profiles are
  supported; active profiles remain explicit mapping work. Unqualified SINCAL input
  requires profile selection; unsupported phase modes never fall back to a
  balanced projection. Unchanged modules echo native bytes exactly, while
  ordinary emission of edited and IR-restored modules refuses fresh native output.
  Cross-format emission reports omitted source-only data; other schemas and
  unbalanced reading are in progress.

- Add Rust facade `emit_with_options` with an explicit experimental SINCAL writer
  option. It creates fresh schema-14.8 SQLite or candidate `.sinx` output from
  either existing network family, using separate electrical backends. The static
  subset supports source/line/load/transformer circuits, including selected
  finite multiconductor transformers and verified primitive read/edit/rewrite.
  Distribution bus nominal voltages must be supplied explicitly. Unsupported
  physics fails before output is committed; permitted losses are diagnosed.
  Default emission and exact-source echo are unchanged; format metadata remains
  `can_emit=false`. Native desktop acceptance and writer binding options remain
  separate work.

- Native SINCAL support, which compiles SQLite, is the `sincal` cargo feature,
  provided by `powerio-tnd` and enabled by default in `powerio`. Default builds,
  the CLI, the Python wheel, the C ABI and the browser binding include it. A
  consumer that sets `default-features = false` on the facade builds without
  the SINCAL adapters and SQLite, so a `wasm32-unknown-unknown` build needs no C
  compiler. Such a build lists no SINCAL format in `grid_formats`, has no
  SINCAL field on `ParseOptions` or `EmitOptions`, and refuses a SINCAL source
  or target with `REQUEST.SINCAL.FEATURE_DISABLED`; `powerio-dist` used
  directly reports `REQUEST.DIST_FORMAT.SINCAL_FEATURE_DISABLED`.
  `resolve_format` still describes the SINCAL tokens. The model-neutral
  retention inventory helper is `powerio_core::attach_retention_details`,
  also available through the SINCAL storage module. CI builds the facade for
  `wasm32-unknown-unknown` without the feature and fails if SQLite reaches
  that dependency graph.

- Add solver-independent AC multiconductor IVR preparation in `powerio-matrix`,
  including explicit terminal/coil axes, bases, selected bounds, winding-current
  transformer descriptors and supported nonlinear load/IBR controls. Unsupported
  formulation profiles, including terminal-referenced voltage sources, fail
  explicitly; no optimizer or AD dependency is added. Star-device current caps
  follow terminal identities, and inverter control laws retain selected reactive
  capability bounds.

- Multiconductor voltage sources can prescribe voltages relative to an explicit
  terminal, preserving floating-star displacement and reference current in the
  sparse matrix constraints. IR 2 carries these as distinct tagged source
  records that older readers reject; ordinary source records keep their
  original shape. Prescribed PF boundaries and additive C source views expose
  both voltage endpoints; existing C layouts remain unchanged. Canonical
  exchange writers, balanced/LinDist3Flow projections, neutral Kron reduction
  and legacy C source views reject referenced sources they cannot represent.

- Multiconductor AC power-flow and OPF instance construction now requires a
  voltage source on every physical bus island, including after network
  replacement. An open switch cannot leave an island implicitly anchored by
  a source elsewhere. Resolve de-energized islands explicitly before building
  an instance; parsing preserves those devices and their data. This bus-level
  check is necessary but does not establish conductor coverage or solvability.

- Preserve explicit floating neutrals in ideal two-winding WYE multiconductor
  transformer constraints. Phase-to-neutral voltage ratios now carry neutral
  currents into nodal balance, including fixed taps and grounding switches.
  Invalid winding maps and voltage ratios fail instead of silently omitting
  equipment. Leakage, non-WYE connections, implicit neutral impedances, core
  losses and tap controls remain outside this matrix builder's supported profile.

- PSS/E transformer impedance correction tables are read, retained and freshly
  written. `apply_impedance_correction` interpolates their complex factors
  from a cached nominal impedance, so repeated application is idempotent.
  Original table ranges select angle versus ratio; ratio points always use
  bus-base per-unit winding ratios, independently of CW=1/2/3. Two-winding
  tables follow winding 1 while accounting for the branch's t1/t2 tap.
  Fresh output preserves that function and table classification, choosing an
  equivalent nonunit winding 2 when needed. Three-winding ZCOD=0 corrects
  star impedances; ZCOD=1 corrects Z12/Z23/Z31 at the sole adjustable winding.
  Ambiguous ZCOD=1 controls are refused. RAW33/34 output freezes ZCOD=1 at
  its current setting with a diagnostic. Partial-winding statuses and all
  twelve ratings remain intact. Apply correction before bus merging or
  switch normalization so folded admittance uses the corrected impedance.
  RAWX table support remains deferred and reports dropped corrections.
  Tables and nominal caches live in extras; the IR schema is unchanged.
- Island cuts preserve normalized power and angle units. Normalization projects
  detailed connectivity alongside removed buses and equipment, including
  unsupplied islands and dead-winding stubs, while retaining row provenance.

- Island cuts return `BusSubset` with source-to-result row maps for all eleven
  electrical tables, including retained dead-winding stub buses. Cuts filter
  detailed connectivity and equipment references consistently and preserve
  selected buses through fresh XIIDM and CGMES emission. Per-island reference
  selection and de-energization use the per-winding behavior already supported
  by normalization, retaining the other two live windings.

- Preserve BMOPF per-coil capacitor ratings as exact terminal shunts shared by
  matrix and distribution preparation consumers. Retain custom open-delta
  terminal maps and n-winding apparent-power bounds; edited winding maps cannot
  be overwritten by retained source metadata during emission. Scalar single-coil
  IBR bounds are retained, including zero available PV power.

- Remove the paired release workflows and scripts, which were never
  activated. A release stays a tag and a published draft, and PowerIO.jl
  releases itself after each published powerio release.

- Release builds run PowerIO.jl's tests against every packaged C library
  tarball, each on its own platform, before the draft release exists. A
  tarball the Julia release would reject now stops the release before
  anything is published.

- Distribution CIM reads and writes through the `cim-dist` format: CIM100
  RDF/XML (the iec61970cim17v40 and iec61968cim13v13 release) in the profile
  the GridAPPS-D and CIMHub tools exchange, into and from
  `MulticonductorNetwork`. A single document, or the top level documents of a
  directory, parse; one document is written. A `.xml` document, a nameless
  source, or a directory with per phase CIM classes and no CGMES
  `md:FullModel` header routes to it, and CGMES and XIIDM routing is
  unchanged.

- The CIM reader maps connectivity nodes, line segments with phase or
  sequence impedance, loads, linear shunt compensators with their sections,
  switches, transformers of any winding count with mesh impedances and ratio
  tap changer positions, and energy sources with their series impedance.
  What it does not map yet (the transformer tank form, controls, distributed
  energy resources, wire geometry, limits) is reported through
  `READ.CIM_DIST.*` codes, and the writer reports what CIM cannot state
  through `EMIT.CIM_DIST.*` codes. Same format emission returns the retained
  bytes of a single document; canonical output carries UUIDv5 mRIDs and is
  byte stable from write to read to write.

- A CIM line segment whose impedance the reader cannot read, for example one
  described only by wire spacing and wire data, parses with an error finding,
  and conversion to another format refuses it instead of writing a line with
  zero impedance, as conversion already refuses OpenDSS geometry lines.

- A network read from distribution CIM records `cim-dist` as its source
  format, and PowerIO IR carries it. The schema for the next release,
  `pio-ir/2/0.11.6/schema.json`, adds `cim-dist` to the distribution source
  formats alongside the fail-closed structural alternatives described above;
  the IR version stays 2. A 0.11.5 reader rejects an IR document whose source
  format is `cim-dist` or whose referenced sources or partial three-winding
  records require the newer representation. Ordinary legacy records retain
  their published layout.

- PSS/E reading no longer slows quadratically with the generator count. The
  reader attached each generator's retained source fields by searching the
  metadata already attached, so a case with tens of thousands of machines
  spent about a quarter of its read in that search; one hash lookup per
  generator replaces it. On the new synthetic 100,000 bus benchmark case the
  read drops from 1.09 s to 0.84 s. The indexed view no longer copies a network whose three winding transformers
  are all out of service, and a cached `IndexCore` serves such a network
  directly. A new `large_case` benchmark times the PSS/E reader and the
  indexed view on a synthetic 100,000 bus revision 35 case, and on PGLib's
  case78484 when `POWERIO_PGLIB_CASE78484` names it.

### Changed results

- Default switch normalization returns `BUILD.SWITCH.CLOSED` if a selected
  merge is refused, including direct or chained connections between windings
  of one three winding transformer. It reports the original switch row and
  endpoints and the count of remaining eligible switches. Explicit `Keep`
  behavior is unchanged. Switches on isolated or undeclared buses are filtered
  before merging, with row maps and removed-switch identities composed back
  to the original input; they no longer cause a dangling-reference panic.

- Closed switches count as connections. `IndexedNetwork::calc_island_labels`,
  `calc_island_count`, `check_reference_coverage`, `is_radial`, and
  `calc_connectivity_report`, and `BalancedNetwork::retype_isolated_buses`,
  join the two buses of a closed switch, so a bus reached only through one is
  no longer its own island or retyped isolated. Open switches change nothing.

- `to_normalized` and `to_normalized_with_options` merge the buses closed
  switches join before normalizing, with `BusMergeRule::closed_switches`, and
  report the merge under `CANONICALIZE.MERGE`. The matrix builders, the DC
  operators, the DC and AC OPF preparations, and the GridFM export stamp
  branches only, so on a normalized network they used to leave a closed
  switch's buses apart without a word, and a bus reached only through one
  became its own island. A network with no closed switch normalizes exactly
  as before, and a closed switch on an isolated bus is still dropped with that
  bus. `ClosedSwitchPolicy::Keep` keeps the switches as data, as before.

- The contingency resolver binds a branch statement that names no line or two
  winding transformer to a system switching device on the same buses and
  circuit id, so `OPEN BRANCH FROM BUS i TO BUS j CIRCUIT '@1'` resolves to
  component type `switch`. `PsseEquipmentIndex` gains `switch_ids` and
  `switch_rows`, using the RAW writer's switching device id allocation.

- Bus merging preserves the complete equivalent admittance of a finite
  transformer bypassed by a closed switch or jumper, including off-nominal
  taps, phase shifts, and tap-scaled terminal charging. `MergedCharging::Drop`
  drops only terminal charging; the series equivalent remains. Bypassing an
  ideal transformer with a nonunity tap or phase shift returns an error
  instead of silently deleting its voltage constraint.

- `reduce_zero_impedance` and `merge_zero_impedance_buses` now run through
  `merge_buses`, so they are linear rather than quadratic in the bus count and
  rewrite every element reference: `merge_zero_impedance_buses` used to leave
  switches, HVDC lines, storage, three winding transformer windings, and
  control buses on the merged bus. Each keeps the survivor it always kept, the
  from bus and the smallest id respectively, and the survivor takes the
  strongest bus kind of its group, as `reduce_zero_impedance` already did;
  `merge_zero_impedance_buses` promoted only a reference bus, so a PV bus
  merged into a PQ bus left a generator on a PQ bus. Both remove a branch
  whose two buses the merge joined through other branches instead of leaving
  a self loop, report it in `removed_branches`, and fold a removed in-service
  branch's line charging and line shunts onto the survivor as a fixed shunt
  instead of dropping them. `merge_zero_impedance_buses` no longer merges
  across an off-nominal ideal transformer. The
  `CANONICALIZE.MERGE.ZERO_IMPEDANCE` and
  `CANONICALIZE.MERGE.ATTRIBUTE_CONFLICT` codes moved to the `powerio-tx`
  registry; `powerio_prob::diagnostics::codes` keeps both constants.


- PSS/E loads read as PSS/E defines them. `YQ` is the reactive power of the
  constant admittance part at 1 p.u. voltage and is negative for an inductive
  load, so a load draws `QL + IQ·V − YQ·V²` Mvar. The RAW and RAWX readers
  added `YQ` instead, so every load with an admittance part read `2·YQ` Mvar
  off in `Load::q`, and `q_constant_impedance` had the wrong sign. Revision 34
  and 35 loads also state distributed generation: while `DGENF` is 1, `DGENP`
  and `DGENQ` serve part of the constant power demand, and the readers now
  subtract them from `PL` and `QL`. They used to keep them only as extras.
  `Load::p`, `Load::q`, and the ZIP parts therefore change for any PSS/E load
  with a nonzero `YQ` or with distributed generation switched on. The writer
  reverses both, so a RAW or RAWX case written back states its own `PL`, `QL`,
  `YQ`, `DGENP`, `DGENQ`, and `DGENF`. Revision 33 output, which has no
  distributed generation columns, states the load net of it and reports that.
  A PowerIO IR document an earlier release wrote from a PSS/E case carries the
  old values, so read the case again.

- PSS/E RAW revision 34 node columns now sit where PSS/E 34 writes them.
  PSS/E 34 appends each node column to the end of its record: the
  transformer winding `NOD` after `CNXA`, the generator `NREG` after `WPF`,
  the switched shunt `NREG` after the eighth step pair, and the two-terminal
  DC converter `NDR`/`NDI` after `XCAPR`. Revision 35 moved each next to the
  bus it qualifies. The RAW reader and writer used the revision 35 winding
  layout at revision 34, so on a winding line PSS/E 34 wrote, the reader took
  `RMA` as the node and read each of `RMA` through `CNXA` from the column
  after it: each of the 12 transformers in a PSS/E 34.8 export of the 39 bus
  New England case read wrong ratio and voltage limits and a step count of 0
  instead of 8, and raised a spurious `READ.PSSE.REFERENCE_DROPPED`. The
  reader also ignored the revision 34 generator and switched shunt `NREG`,
  and the revision 34 writer dropped them and left out the system switching
  device section that PSS/E 34 reads between branch and transformer data.
  Revision 34 output now writes that section, reports what a switching
  device record cannot carry as revision 35 output does, and keeps a switched
  shunt to the eight step pairs that come before `NREG`, reporting the rest.
  The writer placed the DC converter node column by the length of the
  retained converter line rather than by its revision, and between `IFR` and
  `ITR` when it added one, so fresh output that changed revision moved `IFR`,
  `ITR`, or the node into a neighbouring column, and a revision 33 downgrade
  could drop `IFR` or `ITR` in place of the node. The reader now keeps a
  converter line in revision 35 order whatever revision stated it, fills its
  blank or omitted trailing fields with PSS/E's defaults, and reports a
  field past its last column. Revision 33 output now reports a switched
  shunt's dropped `NREG` as it already did a generator's. Revision 35 output
  is otherwise unchanged.
  A revision 34 file an earlier PowerIO release wrote states the winding node
  after `CONT`, so each winding field from `RMA` through `CNXA` now reads from
  the column before it and nothing is reported: the limits shift, the step
  count reads the old `VMI`, and `TAB` reads the old `NTP`. Its two-terminal
  DC converter lines state the node before `ITR` and read shifted too.
  Convert its source to revision 34 again, and read again a PowerIO IR
  document an earlier release wrote from a revision 34 DC line (#592).

- A PSS/E two winding transformer's magnetizing admittance now reaches bus I
  as PSS/E states it. PSS/E connects `MAG1 + jMAG2` from bus I to ground,
  outside winding 1's ratio, while the neutral branch charging sits inside
  the tap, `Y_ff = (y_s + y_fr) / tap²`. The RAW and RAWX readers stored the
  admittance as given, so bus I saw it divided by the square of the tap:
  5.97 % too much for a tap of 1.02/1.05. The reader now stores the
  admittance times the square of the tap, and the writer divides it back out
  and states the shortest decimal that reads back to the same charging, so
  RAW and RAWX output of a PSS/E case state a `MAG1`/`MAG2` given with up to
  15 significant digits as the source did; a 16 or 17 digit value can come
  back as a neighbouring decimal that reads to the same charging.
  `Branch::b`, the branch charging, the matrices, and every other format's
  output of a PSS/E transformer with an off nominal tap change accordingly;
  XIIDM output now carries the magnetizing admittance PowSybl's own PSS/E
  import gives at the stated tap (PowSybl keeps `g` and `b` at `MAG1`/`MAG2`
  and applies the square of the ratio through a ratio tap changer step, while
  PowerIO folds it into `g` and `b`). PSS/E output of a transformer read from
  another format, such as a MATPOWER branch with a nonzero `BR_B` and an off
  nominal `TAP`, now states its total charging divided by the square of the
  tap, which reads back to the same charging. PSS/E has one magnetizing
  admittance at bus I, so the half of a MATPOWER `BR_B` at the to end still
  moves to bus I, now divided by the square of the tap as well. A PowerIO IR
  document an earlier release wrote from a PSS/E case carries the unscaled
  admittance, so read the case again. A three winding transformer's
  magnetizing admittance is unchanged (#592).

- Normalization keeps the surviving connection of a three winding transformer
  when one terminal bus is removed. The removed winding is taken out of
  service; fewer than two surviving windings still drops the transformer.
  Newly disabled windings report `CANONICALIZE.NORMALIZE.WINDING_TAKEN_OUT`.
  This brings forward the focused correction from #596 without its island
  policy changes.

- PSS/E three winding transformers keep each winding's status and all
  twelve winding ratings. The three winding `STAT` codes 2, 3, and 4 take only
  winding 2, 3, or 1 out of service, but the RAW and RAWX readers read every
  nonzero code as all three windings in service, so a transformer with one
  winding open still coupled all three buses in `IndexedNetwork`, the Y-bus,
  and every analysis built on them. The reader now records the status per
  winding, read through `Transformer3W::winding_in_service`, and the star
  lowering gives a winding that is out an out of service branch while the
  other two stay coupled through the star point. Revision 34 and 35 winding
  lines state RATE1 to RATE12; the reader kept only the first three and the
  writer wrote zeros for the rest. RATE4 to RATE12 are now read through
  `Transformer3W::winding_rating_sets`, named as on branches, carry through
  normalization and the star lowering, and write back. Both are kept in the
  transformer's `extras` (`winding_in_service` and `winding_rating_sets`),
  present only when a winding is out or states a rating set, so the PowerIO
  IR schema and the C ABI winding view are unchanged. The writer states each
  STAT code back. A transformer in service with two windings out has no code,
  so it is written as STAT 0 with a diagnostic. PSS/E revision 33, PSLF,
  XIIDM, and CGMES output report the winding detail they cannot state. A STAT
  code outside 0 to 4 reads as 1, as before, and is now reported.

- `DcOperators::update` refuses operators whose network changed after they
  were built: its base, normalization state, DC formula, topology, bus order,
  or any branch's DC parameters, three winding transformers included. It used
  to refresh the injections around the stale matrices. Rebuild the operators
  after changing the network (#640).

- `serialize` refuses a time series or scenario set with more than 65,536
  entries, the bound `deserialize` enforces, instead of writing a document it
  cannot read back (#641).

### Added

- `BalancedNetwork::to_normalized_with` takes `NormalizeSettings`, the
  `NormalizeOptions` repairs plus `with_closed_switches`: `ClosedSwitchPolicy`
  `Merge` (the default), `Refuse`, which fails with `BUILD.SWITCH.CLOSED`, or
  `Keep`. It returns a `NormalizeReport` beside the normalized network, whose
  `bus_merge` holds the closed switch merge's bus map, removed switches, and
  row maps. Python takes
  `to_normalized(closed_switches="merge"|"refuse"|"keep")`.
  `IndexedNetwork::closed_switches` lists the closed switches that join two
  buses, and `check_closed_switches` refuses them with `BUILD.SWITCH.CLOSED`,
  for a caller that builds matrices from a network it did not normalize.

- `BalancedNetwork::merge_buses` merges the buses that closed switches and
  zero impedance branches join, under an explicit `BusMergeRule`: closed
  switches, and branches that are exact zeros (`ZeroImpedanceRule::Exact`),
  PSS/E zero impedance lines (`PsseThreshold`: non-transformer, `r == 0`,
  `|x|` at most the threshold; `BusMergeRule::psse` reads the `THRSHZ` the
  case states), or under an impedance magnitude (`ImpedanceMagnitude`). One
  union find pass joins the buses. The survivor is the reference bus, else a
  generator bus, else a regulated bus, smallest id first
  (`MergeSurvivor::Strongest`; `BusMergeRule::with_survivor` selects
  `SmallestId` or `FromBus`), and every element reference follows it. The
  returned `BusMerge` lists the merged buses and their groups, every removed
  branch and switch with its source row, identity, and ratings, and the source
  to merged row maps. A removed in-service branch's line charging and line
  shunts become a fixed shunt at the survivor (`MergedCharging::FoldToShunt`,
  the default, which reproduces a solved PSS/E case's reactive balance at each
  merged group), or go with the branch under `MergedCharging::Drop`.
  Diagnostics under `CANONICALIZE.MERGE.*` report merged buses of different
  base voltage, branches the merge shorts, and jumpers kept because they would
  join two windings of one three winding transformer.
  `BusMerge::calc_removed_flows` recovers the active power on the removed
  elements from a merged solution: exactly by Kirchhoff's current law where
  they form a tree, by reactance on a loop, and by minimum norm with a
  diagnostic on a loop of zero reactance elements. Python has
  `BalancedNetwork.merge_buses` and `BusMerge`, and `powerio convert`,
  `summary`, and `verify` take `--merge-buses SPEC`.


- `BalancedNetwork::calc_islands` partitions the energized buses into AC
  islands joined by in-service branches, closed switches, and in-service three
  winding transformers, each with its buses, reference buses, in-service
  generators, and HVDC ties to other islands.
  `assign_island_references(IslandReferencePolicy::PerIsland)` gives every
  island one reference bus: an island that states none takes its largest
  `pmax` generator's bus, an island stating several keeps the one with the
  most generation and demotes the others, and an island no in-service
  generator supplies is de-energized. Each change is reported under
  `CANONICALIZE.ISLAND`; an island that only an HVDC line feeds has its own
  code, `CANONICALIZE.ISLAND.HVDC_FED_DE_ENERGIZED`, naming the lines and the
  power they scheduled into it. `NormalizeSettings::with_island_references`
  applies the same rule during `to_normalized_with` and leaves the unsupplied
  islands out; its default, `Stated`, keeps today's behavior. A three winding
  transformer joins the buses of its connected windings, so a dead tertiary (a
  winding on an isolated bus, or one `extras["winding_in_service"]` states
  out) does not cut an island, and `subset_buses` carves out one island whole,
  keeping such a transformer with the dead winding's bus as an isolated stub.
  Python takes `to_normalized(island_references="per_island")`, and
  `powerio summary` lists the islands under `topology.islands`.

- Normalization reports a PQ bus it retypes PV because it hosts an in-service
  generator as `CANONICALIZE.NORMALIZE.GENERATOR_BUS_RETYPED`. The retyping
  itself is unchanged.

- PSS/E `.dyr` files parse to a standalone `DynamicCase` through
  `powerio::parse_dyr` and `parse_dyr_bytes`. Each record keeps its exact
  source text, model name, and ordered parameters, including models PowerIO
  does not type. A record's unquoted first field is its bus; a quoted one
  names a device, as dc line models do. `DynamicStudy` pairs a case with its
  `BalancedNetwork` and reports bus references the network lacks. The study is Rust only: typed
  model schemas, PowerIO IR, the C ABI, Python, and Julia do not carry it yet
  (#642, #660).

- `.mon` files read `KVRANGE lo hi` on `MONITOR BRANCHES IN SUBSYSTEM` and
  `MONITOR TIES FROM SUBSYSTEM`, `SUBSYSTEM name KV x` voltage scopes, and
  four-value voltage ranges with separate pre-contingency limits. These lines
  used to stay unrecognized text that `MonitoredSet::resolve` skipped. They
  resolve, round trip, and travel through PowerIO IR as the new
  `subsystem_kv`, `branches_in_subsystem_kv_range`,
  `ties_from_subsystem_kv_range`, and `voltage_range_with_pre` kinds, which
  0.11.5 readers reject (#643).

## 0.11.5

- Prepare paired releases from reviewed PowerIO and PowerIO.jl commits, with
  generated version metadata, verified binary hashes, and frozen validation
  tooling. Activation remains a separate maintainer decision.

- Python adds `BalancedNetwork.n_lines` and `n_substations` alongside the other
  native table counts. Immutable network handles cache scalar counts for repeated
  access without rebuilding Python tables.

- The Python extension uses mimalloc for Rust allocations, reducing allocation
  overhead and memory use when loading and writing large networks. Allocator
  license notices are included in the wheel.

- CGMES transformer terminals now follow winding numbers when source terminal
  sequence numbers differ, preserving winding connectivity, taps, and limits
  through fresh emission. A synthetic unequal-voltage regression covers the
  reversed ordering found in CIM bench's RealGrid dataset. A stated
  `sequenceNumber` that differs from the winding's `endNumber` is reported as
  `READ.CGMES.FIELD_UNMAPPED`, and a terminal that several
  `PowerTransformerEnd` records of one transformer name is refused, since its
  winding is ambiguous.

- CGMES fresh emission indexes retained component, terminal, and transformer-end
  identities once per write, avoiding repeated full-table scans on large grids.
  Import tracks consumed properties with indexed flags while retaining the same
  unmapped-field diagnostics.

- Primary files and cumulative referenced-file acquisition now default to
  1 GiB. `POWERIO_MAX_PRIMARY_BYTES` and `POWERIO_MAX_REFERENCED_BYTES` override
  those limits; expanded CGMES archives use the latter too. This allows CIM
  bench's RealGrid profiles to load with defaults. Python adds
  `BalancedNetwork.component_counts()` and `PioModule.sever_source()` for
  native counts and fresh emission. Thanks to [Mohamed Numair](https://github.com/MohamedNumair)
  for the original CGMES implementation and the CIM bench suggestion in #456.

- A single CGMES XML file or archive, from a path or from memory, is held to
  `POWERIO_MAX_REFERENCED_BYTES`, so a CGMES file above 1 GiB named by path
  needs both settings raised. This includes a `.xml` profile whose opening
  16 KiB do not identify it as CGMES.

- CGMES ZIP archives are held to what they declare. An XML entry must inflate
  to exactly the size its header states; before, an entry that understated its
  size could expand until the rest of the CGMES byte budget was spent. An
  archive is refused when the end record the reader uses, or any Zip64 end
  record, declares more than 4,096 entries, checked before the reader reserves
  its entry table; when it holds more than eight end records; when two entries
  share a name or any bytes; or when an entry lies outside the archive's entry
  data. An invalid
  `POWERIO_MAX_PRIMARY_BYTES` or `POWERIO_MAX_REFERENCED_BYTES` is now refused
  before any file or directory is opened.

- Python `parse_display` and the MCP `display` tool remain only for 0.11
  compatibility and will be removed in 0.12. Read a PowerWorld `.pwd` display
  with `parse`, which returns a `GeoLayer` with its diagnostics under the input
  byte limits; `parse_display` reads the whole file without them.

- The MCP server defaults its input byte limits to 256 MiB. When
  `powerio-mcp` or `python -m powerio.mcp` starts, it sets
  `POWERIO_MAX_PRIMARY_BYTES` and `POWERIO_MAX_REFERENCED_BYTES` to 256 MiB
  unless the operator set them; the library defaults stay 1 GiB. Inline
  `content` and `powerio_ir` arguments above the primary limit are refused
  before parsing, although the stdio transport still reads and decodes each
  request whole first. The `display` tool reads only a regular file within
  that limit where it used to read a file of any size or wait on a named pipe,
  and the server refuses a directory input once its walk passes the bounds
  PowerIO's own directory listing keeps: a subdirectory 64 levels down, or
  more than 4,096 files and subdirectories not yet listed.

- Agents using the MCP server see the reason a tool call was refused. The
  server raises each refusal as the SDK's `ToolError`, so the message and its
  diagnostic code reach the client, for example a path outside the allowed
  roots, an unknown format, or an input over the byte limit; with mcp 2.1 and
  later the client otherwise receives only `Error executing tool <name>`. A
  path outside the allowed roots gets the same refusal whether it exists, is
  missing, or cannot be read, and a refusal states the operating system's
  reason without the paths it names, which can be a link's target outside
  the roots. An unknown `scenario_id` lists the scenarios the ScenarioSet
  holds, and an out of range `time_index` states the valid indices.
  `pip install 'powerio[mcp]'` installs the NumPy and SciPy that
  `calc_matrix` needs, and the `about` tool reports the build's feature set
  under `features`.

- PSS/E RAW strings in double quotes now read as one field. PSS/E accepts
  either quote character, and revision 35 files double quote the rating set
  names on the system-wide `RATING` records and the blank `MNAME` that ends
  each FACTS device record. The reader knew only single quotes, so a double
  quoted string split at every blank and comma and ended the record at a `/`,
  and a double quoted name or circuit id on a bus, load, or branch record
  shifted every later column or failed the read. A field now closes only on
  the quote character that opened it, so `'12" PIPE'` and `"OWNER'S TIE"`
  keep the other character as text. The writer replays a retained
  two-terminal DC tail without quotes, so it now replaces a quote character
  or `/` in one of its fields with `_` rather than a blank, which split the
  field and shifted the rest of the record.

- The monitored element reader accepts the contingency file branch spelling.
  `MONITOR BRANCH FROM BUS i TO BUS j [CIRCUIT c]` (also `LINE`, `CKT`, and
  bare bus numbers) reads as a one-branch `Branches` statement, and a
  `MONITOR BRANCHES` or `MONITOR INTERFACE` block reads
  `[MONITOR] [BRANCH | LINE] FROM BUS i TO BUS j [CIRCUIT c]` lines beside
  `i j [ckt]`; both were kept as text before. The writer states a one-branch
  statement as a block, which reads back to the same set. A line naming a
  third bus, a three winding transformer, stays text, because a monitored
  branch reference holds two buses.

- PSS/E switched shunt `MODSW` 1 and 2 now read as PSS/E defines them: 1 is
  discrete and 2 is continuous adjustment of the regulated voltage. The RAW
  and RAWX readers had the two swapped, so a continuously adjusted shunt, such
  as 152 of the 153 switched shunts in ACTIVSg2000 (MODSW 2, half of them with
  a BINIT between block steps), read as `discrete`, a MODSW 1 shunt read as
  `continuous`, and PSS/E output of a discrete shunt from another format, such
  as a regulating CGMES or XIIDM shunt compensator, stated MODSW 2. CGMES and
  XIIDM output of a PSS/E case follow the corrected mode. Codes 3 to 6, which
  adjust in discrete steps to control a plant, a VSC dc converter, another
  switched shunt, or a FACTS device, still read as `discrete` and keep their
  code in the `psse_modsw` extra for PSS/E output. A RAW or RAWX case written
  back to PSS/E kept its codes before and still does. A PowerIO IR document an
  earlier release wrote from a PSS/E case carries the swapped mode, so read
  the case again. The IR 2 schema keeps its published descriptions, which
  state the old mapping.

- PSS/E and RAWX two winding transformers whose winding 2 ratio `t2` is not
  one now read with the admittance PSS/E solves with. `t2` is `WINDV2` under
  `CW` 1, `WINDV2` over the winding 2 bus base kV under `CW` 2, and
  `WINDV2·NOMV2` over that base under `CW` 3. PSS/E places the series
  impedance between an ideal `t1 : 1` at winding 1 and an ideal `1 : t2` at
  winding 2; the neutral branch states one tap `t1 / t2` with the impedance
  behind it, and the reader divided the ratios without moving the impedance
  across `t2`, so every such transformer read with an impedance off by `t2²`.
  The impedance now scales by `t2²` and a winding 1 tap control range divides
  by `t2`, so the branch's two port admittance equals the PSS/E circuit's, and
  the branch `r`, `x`, and tap limits of these transformers change. A
  transformer with `t2 = 1` reads as before. Writing back to PSS/E is
  consistent: the same format write echoes the source record byte for byte,
  and fresh output states the canonical `CW = 1` record with winding 2 at one
  and the scaled impedance, which reads back to the same branch with nothing
  scaled twice. A PowerIO IR document an earlier release wrote from such a
  case carries the old impedance, so read the case again.

- CI checks the public Rust API of the seven publishable crates against the
  newest stable release tag at or below the workspace version with
  cargo-semver-checks (the Semver workflow, `scripts/check-semver.sh`), so a
  break meant for 0.12 cannot land in a 0.11 release unnoticed. A pull request
  that carries such a break is labeled `semver-major`, which keeps the report
  and turns the failure into a warning.

## 0.11.4

- Out-of-service loads and shunts no longer count. `IndexedNetwork` folded
  every load and shunt onto its bus whatever its `in_service` flag, so a PSS/E
  load or fixed shunt with STATUS 0 still entered `pd`, `qd`, `gs`, and `bs`
  and, through them, the Y-bus diagonal, the AC power flow Jacobian, the DC
  and AC OPF preparations, the matrix pipeline's shunt sidecar and injection,
  and the GridFM bus table. `IndexCore::build` now sums in-service elements
  only, the rule the power flow instances already applied to loads and
  generators, and the OPFData residual check does the same. A network whose
  loads and shunts are all in service builds exactly what it built before.

- Read back multiconductor solutions over more than 65,536 bus terminals.
  Operating point and solution vectors carry up to 4,194,304 (2^22) entries
  each, required and optional arrays alike, so a 106,038 terminal
  `McAcPfSolution` that `serialize` wrote no longer fails `deserialize` with
  `READ.MODULE.INVALID`. Time series, scenario sets, and three winding
  transformer power records keep the 65,536 entry bound. Decoding still
  refuses the first entry past a bound, and `serialize` refuses a longer
  operating point or solution vector with the new `EMIT.MODULE.RECORD_CAP`
  error instead of writing a document the reader refuses. The IR version and
  the schema are unchanged.

- `scripts/check-capi-v7.sh` checks the C entry point names in both
  directions against a paired PowerIO.jl checkout. Every entry point ABI 7
  declares must be called by the binding or listed in the binding's
  `gen/unbound_entry_points.txt` with a reason, and an exemption for a name
  the header no longer declares or the binding now calls fails as well. A new
  `pio_*` entry point therefore fails `julia-binding.yml` until the companion
  branch binds or exempts it, and `release-binaries.yml` runs the same check
  against PowerIO.jl `main` before it builds a tag.

- The documentation, the release scripts, and the C API reference call the
  PowerIO IR integer its version rather than a generation: `IR_VERSION` and
  `IR_MIN_VERSION` name the window a build reads, and a release in a catalog
  snapshot path names a type catalog of that version. This changelog has an
  open section again.

- Accept LinDist3Flow conductor cycles and parallel lines while retaining each
  line's nodal-balance and squared-voltage-drop equations. Meshed instances
  report that angle and loop-consistency equations are intentionally absent.

- Implement the LinDist3Flow preparation-policy ladder with typed provenance:
  lower neutral, switch, line-shunt and capacitor data; approximate supported
  loads and static IBRs; and preserve the source network through IR round trips.

- Add distinct fixed-dispatch LinDist3Flow instance and solution types with a
  zero objective, monitored rather than enforced line thermal ratings, SI
  loading reports, and Rust/Python APIs. The IR version stays 2; the schema
  `pio-ir/2/0.11.4/schema.json` describes the two new structural types.

- Dependencies: thiserror 2.0.21 and rand 0.10.3 in the Rust lockfile, and
  pandas 3.0.6 and networkx 3.7 in the PowSybl interoperability check, whose
  pinned runtime versions follow.

C ABI 7 and PowerIO IR version 2 remain unchanged.

## 0.11.3

- Read and write PSS/E contingency description files (`.con`) through
  `powerio_tx::contingency`. `ContingencySet::parse` states cases, automatic
  specifications, and `SKIP` rules as typed values and keeps a statement
  outside the grammar as its trimmed line, reported under `READ.CON.*`;
  `ContingencySet::to_con` writes the set back, statements the file states
  after its `END` included.
- Resolve a contingency set against a network with `ContingencySet::resolve`.
  Every action either binds to network elements, named by `ComponentId` and
  table row, or is kept with a structured reason, and an unresolved case is
  reported as `BUILD.CON.CASE_UNRESOLVED`. `PsseEquipmentIndex` recomputes the
  PSS/E machine and circuit id of every element with the RAW writer's own
  allocation, so a statement binds to the element PSS/E would address.
- Read and write the other two PSS/E contingency analysis files through
  `powerio_tx::contingency`: `SubsystemSet` for the subsystem description file
  (`.sub`) and `MonitoredSet` for the monitored element file (`.mon`), reported
  under `READ.SUB.*` and `READ.MON.*`. A `JOIN` group states its name through
  `SelectorGroup::join`, which keeps a group with no name apart from the
  subsystem's implicit group. `Subsystem::select_buses` names the buses of a
  subsystem in a network, `MonitoredSet::resolve` binds monitored branches,
  interfaces, and voltage scopes to table rows, with each interface member's
  orientation against the row it bound to, and `ContingencySet::expand` turns a
  `.con` file's automatic specifications into explicit cases over those
  subsystems, reporting one that expands into nothing as
  `BUILD.CON.SPECIFICATION_EMPTY`. `MonitoredSet::resolve_with` and
  `ContingencySet::expand_with` read a `PsseEquipmentIndex` built once.
- Expose the three PSS/E contingency analysis files through the `powerio`
  facade. A `.con`, `.sub`, or `.mon` file parses to `PioValue::ContingencySet`,
  `PioValue::SubsystemSet`, or `PioValue::MonitoredSet` by extension or under
  the tokens `psse-con`, `psse-sub`, and `psse-mon`; `emit` returns the parsed
  file for a same format write and canonical text otherwise; `serialize` and
  `deserialize` carry each one. `powerio contingency resolve` reports what a
  set bound to and `powerio contingency expand` writes the expanded set. IR
  generation 2 is kept and the additive catalog `pio-ir/2/0.11.3/schema.json`
  states the three new structural types. A document stating what no reader
  could have read, from a line number of 0 to a band whose ends run the wrong
  way round, is refused rather than decoded.
- Reach the three PSS/E contingency analysis files from Python and C. Python
  gains the `ContingencySet`, `SubsystemSet`, and `MonitoredSet` value classes,
  each with a `text` property, and the `BalancedNetwork` methods
  `resolve_contingencies`, `expand_contingencies`, and
  `select_subsystem_buses`. Rust gains
  `ContingencyAction::to_con_statement`, the one line statement a single
  action writes, which both bindings report for an action that bound to
  nothing. C ABI 7 gains the additive symbols `pio_value_contingency_set`,
  `pio_value_subsystem_set`, `pio_value_monitored_set`, which borrow the
  module value and hold its owner rather than copying the set;
  `pio_contingency_set_parse`, the set and subsystem accessors, the writers
  `pio_contingency_set_to_con`, `pio_subsystem_set_to_sub`, and
  `pio_monitored_set_to_mon`, which return owned text so an expanded set
  reaches a file from C; and `pio_contingency_set_resolve` with the
  `PioContingencyResolution` accessors, including
  `pio_contingency_resolution_case_unresolved_action` for the statement of an
  action that bound to nothing, and `pio_contingency_set_expand`. Each element
  a case bound to reports the table its row indexes and the identity the
  network states for that row, which is optional: C reads the table from
  `PioContingencyComponentView.id.component_type` and reads a `local_id` of
  length 0 for a row the network states no identity for, and Python reads the
  table from `"type"` and `"id": None` for that row.
  `pio_balanced_network_select_subsystem_buses` returns the buses one named
  subsystem selects on a network as an owned `PioVector` of bus numbers, and
  `pio_geo_layer_to_geojson` returns a geographic layer's canonical
  `.geo.json` document as owned text, so C reaches what Python reaches through
  `select_subsystem_buses` and `GeoLayer.geojson`. The ABI version is
  unchanged.
- Report the canonical structural name of a module's value from Python as
  `PioModule.type_name`. The string is the one the C ABI and PowerIO IR use,
  so a caller states the type in a message or a machine-readable result
  without reading a private attribute.
- Build JSON-ready diagnostic records from Python with
  `powerio.diagnostic_record` and `powerio.diagnostic_records`. Each record
  keeps `code`, `severity`, `message`, and `target`, and adds `id`,
  `suggested_action`, `related`, `details`, and `spans` when the diagnostic
  carries them. The MCP server reports its diagnostics through them.
- Update dependencies to their current majors: arrow and parquet to 60,
  criterion to 0.8, jsonschema to 0.56, rand and rand_chacha to 0.10, and sha2
  to 0.11, with the rest of the lockfile refreshed. Public APIs are unchanged.
- Fail CI on a RUSTSEC advisory against the dependency graph. `deny.toml`
  records the single accepted finding.

C ABI 7 and PowerIO IR generation 2 remain unchanged.

## 0.11.2

- Maintenance updates and regression coverage.
- With neither `POWERIO_MCP_ALLOWED_ROOTS` nor the compatibility variables
  `POWERIO_MCP_ROOT` and `POWERIO_MCP_ALLOWED_ROOT` set, the MCP path policy
  confines reads and writes to the directory captured when the server
  initializes. Earlier releases allowed every path. `allowed_roots()` returns
  that directory, `admitting_root()` always returns a root, a variable that
  names no directory raises `PathNotAllowed`, and a relative path resolves
  against the working directory.
- Bundle the supported BMOPF schema snapshots, license, and provenance with
  the Rust, Python, and native-library distributions. Fresh output references
  PowerIO's archived schema bytes independently of upstream review branches.
- Preserve the historical v0.1.0 baseline and mark v0.2.0 as a proposal.
  Supporting a profile does not establish Task Force acceptance.

C ABI 7 and PowerIO IR generation 2 remain unchanged.

## 0.11.1

PowerIO 0.11.1 adds distribution calculations and improves geographic data,
DC matrix indexing, and diagnostics. Existing APIs and IR records remain
compatible with 0.11.0.

### Compatibility

- Keep C ABI 7 and PowerIO IR generation 2. Existing serialized types retain
  their layouts, and the published 0.11.0 schema remains unchanged.
- Add two LinDist3Flow structural types. Reading these new types requires
  0.11.1; older readers continue to accept existing types. The additional
  schema catalog does not introduce a new IR generation.

### Added

- Add LinDist3Flow OPF instances, solutions, and sparse affine/conic
  compilation for supported radial distribution feeders. Explicit neutral
  Kron projection reports its assumptions and rejects neutral current limits
  that the reduced model cannot preserve. C, Python, and Julia expose typed
  metadata and solution values in SI units (#151).
- Read geographic bus coordinates from supported PowerWorld PWB records and
  retain bus positions and branch paths from PWD drawings. Drawing coordinates
  remain distinct from geographic coordinates.
- Preserve BMOPF bus coordinates, line routes, and coordinate systems through
  edits and IR. Explicit BMOPF output writes geometry under `extras.geojson`;
  the proposed embedded geometry fields remain under Task Force review.
- Expose the bus and branch identities behind DC matrices, including skipped
  branch rows. C callers can build one `PioDcOperators` handle and reuse it;
  Python adds `calc_dc_index_map`, and MCP matrix results include axis IDs.
- Apply an operating point to its balanced network through
  `network_with_operating_point` and Python `OperatingPoint.network`.
  MCP summary and matrix tools also accept operating-point entries.
- Include suggested actions, related diagnostics, and structured details in
  MCP diagnostic records.

### Fixed

- Apply `skip_zero_impedance` consistently across DC calculations and report
  skipped branches in the index map. Existing C calculation entry points
  remain available.
- Require nonnegative squared voltages in LinDist3Flow even when operating
  voltage bounds are absent or disabled.
- Cover unresolved OpenDSS line geometry with regression tests. Such lines
  report `READ.DSS.GEOMETRY_UNRESOLVED` without fabricated impedances or
  conductor counts (#479).

## 0.11.0

- Integrate Burhan Abdullah's electrical-readiness checks (#494). Retain
  unresolved OpenDSS geometry without fabricated line impedances; reject
  numerical calculations and canonical conversion until impedance data exists.
- Read draft BMOPF 0.2 `energy_cost_rate` in $/kWh, including per-phase
  voltage-source prices, while accepting the deprecated `cost` spelling.
  Preserve source prices through IR and typed C, Python and Julia access.

- Preserve every OpenDSS `Xscarray` winding-pair reactance through the typed
  model, generation-2 IR, BMOPF and regenerated OpenDSS, including edits.

- Preserve physical transformer exciting-branch locations with draft BMOPF 0.2's explicit per-coil `no_load_shunt`. Correct magnetizing signs,
  WYE/DELTA voltage bases and fixed-tap scaling; retain PMD no-load percentages.
  Six independent OpenDSS admittance comparisons cover the conversion through IR.

- Preserve three-phase generator counts in OpenDSS conversion, including BMOPF
  inputs whose phase maps omit a neutral. Keep legacy MCP root environment
  aliases compatible with PowerMCP.

- Identify draft BMOPF 0.2 explicitly, expose schema-version selection and report semantic version, dimension and reference errors.
- Preserve unequal phase-voltage bounds through IR and conversion, and retain
  n-winding ratings, taps, neutral impedances and current limits. Legacy output
  relocates proposed-only subtypes with diagnostics.
- Reject unsupported transformer equations before multiconductor admittance
  assembly; the unreleased ABI 7 bus views and Julia binding expose per-phase bounds.


PowerIO 0.11 is the stabilization release of the API developed through the
0.10 beta. Four operations move data: `parse`, `emit`, `serialize`, and
`deserialize`. `PioModule<T>` holds the value, its diagnostics, sources,
producer, and history. Rust matches `PioValue` through `module.value()`,
Python uses `isinstance`, Julia uses dispatch, and C uses structural type
names with typed borrowed accessors. The 0.11.x line is reserved for
compatible fixes, performance work, and additive change; an unavoidable
break in the public Rust API moves to 0.12. The Rust API stays pre-1.0 while
public signatures expose types from the pre-1.0 `sprs` and `petgraph`
crates.

### Operations and values

- `parse`, `emit`, `serialize`, and `deserialize` take their input or output
  through `IntoSource` and `IntoDestination`: a file or directory name,
  content already in memory, or a built `Source` or `Destination`. The
  ordinary read is `powerio::parse("case.raw")`. Optional configuration is a
  `ParseOptions` value passed to `parse_with_options`. Content in memory
  carries the name `<memory>`, which identifies no format, so a format read
  from a file extension is declared through the options or named through
  `Source::from_memory`.
- `emit(module, format, destination)` returns an `EmitResult`: one artifact
  per file produced, the output layout, the fidelity (an exact echo of
  retained source bytes or fresh canonical output), and the emission
  diagnostics. The same call handles memory, one file, and directory output.
- A geographic layer is a module value, `powerio.GeoLayer`. The canonical
  `.geo.json`, GeoJSON, aliased CSV or JSON records, headerless buscoords
  CSV, and a PowerWorld `.pwd` display parse to it, `emit` writes it as
  `geo-json`, PowerIO IR carries it, and `pio_value_geo_layer` reads it in C.
- `TimeSeries<T>` and `ScenarioSet<T>` use ordinary collection operations.
  An entry is the contained value or a view rooted in the owning module.
- `PioModule::diagnostics()` is an accessor beside `value()`, `producer()`,
  `sources()`, and `history()`; the field is private, and `add_diagnostic`
  remains the checked way to record one. `TimeSeries::value(index)` is
  removed in favor of `get(index)`.
- `MulticonductorNetwork::line_codes()` and `untyped_objects()` replace
  `linecodes()` and `untyped()`, matching the C, Python, and Julia table
  names. PowerIO IR keys are unchanged.
- Python `TimeSeries` is a `collections.abc.Sequence` and `ScenarioSet` a
  `collections.abc.Mapping`, so `index`, `count`, `items`, `values`, and
  `get` work on them.
- `OperatingPointUpdate`, `NetworkUpdate`, and `CalculationUpdate` target
  stable component identities with absolute values and explicit units.
  `apply_updates` validates the whole batch before changing anything and
  returns an `UpdateReport` naming the changed fields and whether energized
  connectivity changed. A bus demand update names a load or an allocation
  rule; PowerIO never assigns aggregate demand to an arbitrary load.
- `BalancedNetwork` records carry stable component identities. Identities
  PowerIO generates are marked as generated, so a writer does not report
  internal indexing data as a dropped source field.
- Removed: `parse_file`, `parse_text`, `parse_str`, `parse_bytes`,
  `write_to`, `write_string`, `write_file`, `to_format`, `PioValueKind`,
  `.kind`, `try_into_typed`, `IntoTypedModule`, `StateInventory`,
  `StateSelector`, `SelectedState`, `list_states`, `select_state`,
  `export_state`, `BalancedNetwork::to_json`, `from_json`, and
  `to_json_with_diagnostics`, the `model-json` classification family, the
  `pio-json` format token, the Rust `parse_display`, `DisplayData`, and
  `DisplayFormat`, the public DC data bundle types, and the abbreviation
  `Mat` (now `ConductorMatrix`). Python keeps `parse_display` for the raw
  PowerWorld display record. The migration guide lists every replacement.

### PowerIO IR

- The document identity is `"schema": "pio-ir"` with integer generation
  `"version": 2`. The generation changes only when the serialized
  representation changes; the producer record names the release that wrote
  a document, and the reader never consults it for compatibility.
  `powerio::IR_SCHEMA_NAME`, `IR_VERSION`, `IR_MIN_VERSION`, and
  `IR_SCHEMA_ID` state the identity and the generation window. Every 0.11.x
  release reads every generation the line wrote; the readers for earlier
  generations are removed, and a refused document names the identity,
  generation, and producer it states with the remedy.
- PowerIO IR is the only PowerIO owned JSON document. A bare object shaped
  like a `BalancedNetwork` is neither PowerIO IR nor a grid exchange format.
- `serialize` is deterministic: one module serializes to identical text every
  time, and serializing what that text deserializes to reproduces it.
- The MATPOWER and PSS/E readers attach the byte range of the record a
  finding is about to every diagnostic they raise, and
  `powerio_core::Error::with_span` attaches a range to the failure that ends
  an operation.
- The guide gains a PowerIO IR reference that defines every structural value
  type field by field; `powerio/tests/ir_reference.rs` holds the page to the
  generated schema. `docs/schema/README.md` is the ledger of generations, and
  every published schema stays served at its original `$id`.

### Calculations

- The DC calculations are named for their result: `calc_incidence_matrix`,
  `calc_branch_susceptances`, `calc_bus_susceptance_matrix`,
  `calc_branch_flow_matrix`, `calc_branch_phase_shift_injection`,
  `calc_bus_phase_shift_injection`, `calc_branch_flow_dc`, and
  `calc_bus_injection_dc`. Incidence is branches by buses, `+1` at the from
  bus and `-1` at the to bus, matching PowerModels and MATPOWER.
- Instances and solutions use explicit PF, OPF, and SCUC types.
  `SocwrOpfSolution` records a PowerModels SOCWR relaxation and its objective
  lower bound without claiming an AC feasible solution. OPF preparation
  preserves the instance objective, active constraints, source identities,
  and source row mappings; convex piecewise linear costs stay piecewise
  linear. AC and DC solutions store nonnegative terminal thermal limit
  multipliers and objective derivatives without assuming a currency, and
  `Termination` distinguishes convergence, iteration limit, infeasibility,
  unboundedness, failure, and an unreported result.

### Formats

- PowSybl XIIDM and JIIDM 1.0 through 1.17 parse and emit through
  `BalancedNetwork`; fresh output uses 1.17. One element mapping consumes
  both encodings, `jiidm` is a format token, and a bare `.json` whose first
  key is `version` classifies as JIIDM.
- CIM CGMES 2.4.15 and 3.0 parse and emit; fresh output is a deterministic
  CGMES 3.0 EQ, TP, SSH, and SV profile set. A set without `TopologicalNode`
  data reads when its profiles describe node breaker equipment: buses are
  calculated as connected components of the `ConnectivityNode` graph joined
  by closed, in service switches, named after a busbar section and
  identified by a UUIDv5 of the joined node identifiers.
  `READ.CGMES.TOPOLOGY_CALCULATED` reports the calculation and
  `READ.CGMES.CONNECTIVITY_INSUFFICIENT` names missing data. CGMES retains
  every source substation; XIIDM and JIIDM join container groups only where
  their one substation rule requires it and report the change. The reader
  and writer build on Mohamed Numair's contribution, audited in
  `evals/powsybl/cgmes-contribution-audit.md`.
- The CGMES and XIIDM readers scale with the model: the CGMES object store
  is indexed by class and by reference, and the XIIDM reader groups its
  records by voltage level once. Both XML readers resolve the predefined
  entities and character references in element text, so a name containing
  `&` reads back from the writer's own output. An XIIDM read failure names
  the element, its `id`, and the byte offset it starts at. JIIDM emission
  reports under `EMIT.JIIDM`.
- ENTSO-E UCTE-DEF 2003.09.01 and 2007.05.01 parse and emit under the token
  `ucte`; fresh output uses 2007.05.01. A bus whose name is not a UCTE node
  code receives a derived code and an `EMIT.UCTE.VALUE_SUBSTITUTED` warning.
  A `##R` record stating both a phase and an angle regulation folds the
  phase ratio into the angle formula as PowSybl's importer does, and fresh
  output solves the angle step against the phase regulation beside it.
- The IEEE Common Data Format parses under the token `ieee-cdf`; the format
  is read only.
- PSS/E RAW revision 32 is read. Fresh output uses revisions 33 through 35;
  a revision 32 source written back as PSS/E produces revision 33. RAW 33,
  34, and 35 and RAWX 35 share one mapping for transformer controls and
  detailed connectivity. Fresh RAW 34 and 35 and RAWX output preserve AC line
  and transformer names, exact regulated node references, and the control
  data for every winding of a three winding transformer. The sign of `COD`
  records whether automatic adjustment is enabled without losing the
  control mode. RAWX allocates missing PSS/E node numbers before exact
  regulation targets are written.
- DOE GO Challenge 3 problem data parses to `AcScucInstance`; a directory or
  memory source holding the problem and its solution parses to
  `AcScucSolution`, and `emit` writes a complete solution as the official
  output file. A solution file alone is rejected.
- GridFM Parquet reads keep the stated branch flows and quadratic costs, and
  a GridFM to GridFM conversion has no findings. Scenario batches reject
  duplicate identifiers, differing system bases, and misaligned rows.
- BMOPF parsing accepts schema 0.1.0 and draft BMOPF 0.2, resolving the schema version from
  `meta.schema_version` or `meta.$schema`; fresh output uses 0.2.0 from the
  `distribution-system-opt/dsopt-schema` repository.
- PowerWorld PWB reading recognizes the bus and generator record families
  covered by the binary corpus.
- XIIDM, CGMES, and UCTE state physical units and no system base; the
  balanced calculation view uses 100 MVA without reporting a missing value,
  and XIIDM and JIIDM emission converts impedance with the network's actual
  base. Targets without a complete exchange model report one grouped loss
  for detailed topology, case metadata, stable identities, geographic
  metadata, and solver metadata. Every conversion matrix warning names a
  field the target cannot state, and the PowSybl gate loads every fresh
  result with PowSybl.

### Command line

- `-` reads the case from standard input with a declared `--from` format for
  `convert`, `summary`, `serialize`, `verify`, `dcopf`, and `sensitivities`.
- The exit status follows the PowerIO error category: 2 `request`, 3 `io`, 4
  `parse`, 5 `data`, 6 `output`, and 1 for a failure without one. Failures
  the command raises itself carry registered `*.CLI.*` codes, and a failure
  raised by a typed library error inside a matrix command exits with that
  error's category. A writer that reports errors ends the run with
  `EMIT.CLI.ERRORS_REPORTED` and status 6.
- `--diagnostics-format json` replaces every stderr line with one JSON array
  of PowerIO IR diagnostic records covering the whole run, with each reason
  in a failure's cause chain as a `note` record related to the failure.
  `powerio::serialize_diagnostics` is the same encoding as a library
  function. `verify`, `dcopf`, and `sensitivities` report reader warnings
  like the other commands.
- `EMIT.MULTICONDUCTOR.SIDECAR_DROPPED` is the warning `convert` reports
  when standard output cannot carry a sidecar file. A deserialized
  distribution module converts to its source format through the writer
  rather than by echoing the retained PowerIO IR document.

### Bindings

- The C header states the mutation contract: `pio_apply_updates` and
  `pio_apply_bus_load_active_power` invalidate plain view structs read from the
  module handle and require exclusive access to it. Handle payloads are
  checked `Send + Sync` at compile time, bus specification readers return a
  range error instead of panicking, and the unit and field name getters in C
  and Python return `unknown` for a variant the build does not name instead of
  aborting.
- `pio_emit` validates its format inside the panic boundary, the two objective
  getters run inside it as well, and a Rust panic in the Python extension
  raises `PowerIOError` with code `BIND.PY.PANIC` instead of escaping as
  `PanicException`.
- C ABI 7 replaces ABI 6 with no aliases for earlier generations and no
  Arrow export. Sources, destinations, modules, typed values, collections,
  diagnostics, artifacts, matrices, and vectors use opaque reference counted
  handles; every buffer carries an explicit length; borrowed typed handles
  keep their module owner alive. `pio_schema_report` states the release, the
  ABI, the PowerIO IR identity, the BMOPF schema version, and the compiled
  features; only `gridfm` is a build option.
- PowerIO.jl uses ABI 7 with owner rooted views; Julia does not encode and
  reparse values to inspect them.
- Python exposes `.value` and `.diagnostics`, the four operations, ordinary
  collection indexing, typed updates, and the named `calc_*` functions.
  `versions()["powerio_ir"]` carries `schema` and `version`, and
  `features()` reports the compiled features.

### Dependencies and repository

- quick-xml 0.41: attribute values follow XML 1.0 attribute value
  normalization, so a literal tab or line break inside an attribute value
  becomes one space and a character reference keeps its character.
- The workspace `rust-version` is 1.88, the toolchain the locked dependency
  graph needs, and CI checks it. Unused dependencies are removed from the
  published manifests.
- The tag workflow requires a CHANGELOG section headed exactly by the
  release version, checked before the platform builds start.

## 0.10.0

PowerIO 0.10 is the public beta of the 1.0 API. API corrections may land before 1.0.0 as downstream integrations exercise the new design.

`powerio::parse(source)` returns `PioModule<PioValue>`. The value is a balanced network, multiconductor network, time series, scenario set, problem instance, or solution. DOE GO Challenge 3 JSON produces `AcScucInstance`, BMOPF JSON produces `McAcOpfInstance`, and DeepMind OPFData JSON produces `AcOpfSolution`. PyPSA snapshot axes, Egret time keys, and GridFM scenarios remain typed.

`.pio.json` stores one module with `"schema": "powerio.module"` and
`"version": 1`. The beta document contains the typed value, source
descriptions, source map, diagnostics, history, and extensions. Its reader and
API are not part of the current PowerIO IR.

`powerio-core` defines sources, diagnostics, and modules. `powerio-tx` and `powerio-dist` define the two network families. `powerio-prob` defines problem instances and solutions. `powerio-matrix` builds sparse matrices and graph data. The `powerio` crate provides format dispatch and the combined public API.

C ABI 6 replaces ABI 5. The measured change removes 70 symbols, changes 7 signatures, adds 91 symbols, and leaves 6 unchanged. The new surface uses retained handles, structured errors, `pio_module_*` functions, and `pio_dc_data_*` functions. The removed `pio_package_*`, `pio_scopf_*`, and solver row tables are described in the Developer Guides.

DC branch susceptance now follows the PowerModels sign convention. With the
public bus by branch incidence matrix `A`, the matrices satisfy
`B = A Diagonal(b) A'`, `Bf = Diagonal(b) A'`,
`p_shift = A (b .* shift)`, and
`p_branch = -Bf va + b .* shift`. PTDF and LODF calculations use a sparse
direct factorization and retain a dense path for smaller systems.

Python uses `powerio.parse(source)`. Format and value kind detection are automatic; `value_type` is an optional assertion. Julia uses `parse_file(source)` after `using PowerIO`. The CLI reads `.pio.json` anywhere it accepts a source and writes stored modules with `powerio module`.

The 0.10 release notes contain the complete API, format, ABI, performance, and migration details.

## 0.9.0

The API and C ABI that 1.0.0 ships. Everything here exists so a later change can be additive, so this release takes the breaks: C ABI 5, one version number across every document powerio authors, a registered code on every finding powerio reports, a DC susceptance that reads the whole series impedance, and one release of working compatibility names before 1.0 removes them. Read the headings below before upgrading; each one changes what a working consumer sees.

**`powerio corpus` runs the conversion invariants over a directory of case files.** `powerio corpus ingest | compare | report` holds an arbitrary directory of case files to the same four properties the conversion matrix holds its vendored fixtures to, and the engine behind both moved into `powerio-cli`'s `invariants` module so the CI gate and the harness cannot drift apart. Files group into buckets by an electrical fingerprint — bus count, base MVA, degree sequence, quantized impedance and demand — rather than by name, so a case and its siblings in other formats land together whatever they are called. Service status and generator capability stay out of that key on purpose: a reader that drops them is what the sibling comparison exists to catch, and a key that included them would split exactly the pair whose disagreement is the finding. The corpus directory is only read, the work directory is disposable, and `report` audits its own output against every string the corpus taught it before writing a byte, so a finding states codes, class ordinals and orders of magnitude and never a filename, an element name, or a line of a source file. DC terminal power is now a property of its own: an HVDC line enters no admittance matrix, so without it the whole two-terminal DC surface sat outside every electrical check.

**`powerio corpus walk` chains cases through random format cycles and learns which pairs still teach.** The pairwise compare runs every leg from the pristine case and cannot state what only a chain can: `walk` grades that the route does not change the destination, that conversion settles on a fixed point, and that an emptied element table stays empty. Both domains walk, every finding carries the format path and the seed that replays it, and a ledger in the work directory steers each next path toward the format pairs that have taught the least, stopping when `--settle` consecutive walks teach nothing. `ingest --max-bytes` keeps an interconnection scale outlier from owning the run, and `report` now takes whichever of `compare` and `walk` ran.

**The SCOPF instance rows carry their ordinals and initial status.** Device rows gain `j_dev` (position within the row's own class, document order) and `j_sdd` (position in the canonical device stacking: the producer block then the consumer block), reserve membership rows carry the member device's pair, and device, AC line, and transformer rows carry `u_0`, the document's `initial_status.on_status`. A consumer indexes its variable vectors from these fields; deriving an index from a uid spelling — which GOCompetition's own validation case breaks — is never needed. The instance also carries `dt`, the interval durations, so a model needs no raw-document read for its time axis. Rust, C, and Python emit 0-based ordinals by default; Rust's `IndexBase`, C's `pio_scopf_to_json_with_index_base`, and Python's `index_base` keyword select 1-based output for Julia and other consumers. The document always records the selected `index_base`. Its schema id drops the language suffix: `powerio.scopf`, previously `powerio.scopf.julia`.

**C ABI 5.** Twenty-five symbols, zero renamed — nine re-signatured, nine changed behavior, four removed, three added. Two changes reach further than that count and are stated rather than enumerated: the `CODE: ` prefix lands on every `errbuf` message, so every fallible symbol carries it, and seven JSON documents changed shape while their symbols kept their signatures. `PIO_ABI_VERSION` is 5 and bindings gate on it by equality, so a binding built against 4 must move with it. `PIO_DIST_ABI_VERSION` stays 1, frozen rather than removed: twelve distribution call sites in PowerIO.jl resolve it, and deleting it would make a library that fully supports distribution refuse every distribution call. [Migration guide](https://powerio.dev/guide/abi-v5.html).

**Conversion findings come back as records through an out pointer.** `pio_to_format`, `pio_convert_file`, `pio_convert_str`, `pio_write_dir` and their three `pio_dist_*` twins took a caller `warnbuf` and truncated into it silently — the length that would have said anything was lost was discarded, and the header advertised 256 bytes as sufficient. They take `char **out_diagnostics_json` instead: NULL when the conversion lost nothing, otherwise an owned JSON array of diagnostic records freed with `pio_string_free`, written before the call does any work so a stale value from an earlier call cannot be read as this one's. An error return leaves it NULL as well — the string the call returns is built before the findings are published, so a caller reading NULL as the error signal has nothing left to free. A warning is a record with severity `warning`, so one channel carries both rather than two carrying one fact twice, and a record adds what a line cannot: the code, the severity, and where known the element path, the source reference and a details object. `pio_warnings` and `pio_dist_warnings` keep their caller buffer and stay the plain text view for a caller with no JSON parser; they use the size-then-fill idiom and cannot truncate.

**Every `errbuf` message leads with its code.** `pio_build_info` has advertised `error_categories` as the tokens that prefix an error message since ABI 4, and nothing prefixed anything. Every message the boundary writes now reads `CODE: message` — `REQUEST.FORMAT.UNKNOWN: unknown format \`bogus\``, `BIND.CAPI.NULL_HANDLE: network handle is NULL` — from the raising error's own registry entry, or from `powerio-capi`'s `BIND.CAPI.*` registry for the failures the boundary detects itself from an argument's representation alone. Split at the first `": "` to branch on the code; the prose after it is under no stability promise. `pio_build_info` gains `diagnostic_namespaces`, the ten first segments powerio emits, so a consumer merging reports from several producers can tell powerio's findings from its own; `error_categories` stays as the coarse five bucket projection.

**`source_format` reports the same token `from` accepts.** The balanced network's reported source format was the bare Rust variant name — `Matpower`, `PowerModelsJson` — a spelling that existed nowhere else: every `from`/`to` parameter, the CLI, the package origin block and the distribution side all speak the lowercase token (`matpower`, `powermodels-json`). The property (Python `source_format`, `pio_source_format`, the summary documents and the model JSON field) now reports `SourceFormat::name()`'s token, so the value a document carries is valid input to every entry point that takes a format name. The read side still accepts the pre-0.9 variant spellings in model JSON, and format name lookup was already case and hyphen insensitive, so a stored `"Matpower"` keeps resolving; the written form is the token.

**The transmission write entry points take an options struct.** `pio_to_format`, `pio_convert_file`, `pio_convert_str` and `pio_write_dir` take `const PioWriteOptions *opts`, so the generator cost policies the CLI and Python have shipped for releases are finally reachable from C: `missing_gen_cost_mode` (preserve, require, fill), the five doubles the fill row carries, and `gen_cost_csv`. That last field is CSV **text**, never a path — a write entry point does not open a file the caller names, which is the behavior 0.7.3 removed from the string entry points, and reading the CSV yourself is what the other two surfaces already do. The struct is extensible in the Linux syscall convention of `openat2`: `size_t struct_size` first, the library reads `min(struct_size, sizeof)` bytes, a nonzero field past its own size fails the call rather than being dropped in silence, and NULL means every default, which is exactly what these entry points did before. Later write options are appended fields rather than new symbols. The three `pio_dist_*` write entry points do not take it: the multiconductor writers carry their own per format options and none of them is reachable from this policy set. `powerio::write_dir_with_options` is new on the Rust side so the directory writer runs the same policy as the text writers, and the CLI's `--to pypsa-csv` path routes through it.

**`pio_normalize` takes the options struct and `pio_normalize_with_options` is gone.** Two normalize symbols become one: `pio_normalize(net, opts, errbuf, errlen)` with `const PioNormalizeOptions *opts`, NULL meaning every default and reproducing exactly what ABI 4's `pio_normalize` did. The flat `clamp_angle_bounds` and `angle_bound_pad` arguments are fields under the same rules `PioWriteOptions` states, so the next normalize option is an appended field rather than a third symbol. `angle_bound_pad` has to be in `(0, pi/2)` when the clamp is on, so `0` was never a value a caller could pass and it means the default 1.0472 radians — a zero filled struct is the default options with no sentinel to encode on either side of the boundary. A binding that resolves `pio_normalize_with_options` through a runtime symbol lookup must re-key that lookup: the symbol is not there, and a lookup whose false branch falls back to the consumer's own repair will run that repair with nothing to report.

**`pio_geo_parse` returns the reader's notes.** The tolerant geo reader skips what it cannot use, and through ABI 4 the C entry point threw those skips away and the header said so, so a C caller could not tell a sidecar that read whole from one that read half. It takes `char **out_diagnostics_json` in the position the conversion entry points use, under the same discipline: written before the call does any work, NULL when every record was used, NULL for the parameter itself discards, and an error return leaves it NULL. `pio_geo_apply` is unchanged; it already carries the same notes on the handle it returns.

**Every per-bus and per-branch extractor reports the star-lowered space.** An in-service 3-winding transformer gains a bus before the dense extractors run. Through ABI 4, `pio_n_buses` and `pio_bus_ids` counted the unexpanded case table while `pio_bus_demand`, `pio_bus_shunt` and `pio_n_islands` counted the expansion, so a buffer sized from `pio_n_buses` read short and its trailing entries had no id. `pio_n_buses`, `pio_bus_ids`, `pio_n_branches`, `pio_branches` and `pio_branch_charging` all report the lowered space now. `length(bus_ids) == n_buses` is the migration test, and the closure a caller actually depends on holds: every branch endpoint is a bus the API reports, and every bus has an incident branch. The int64 id space the header advertises is enforced rather than assumed: `BusId::MAX` is `i64::MAX`, `validate` refuses an id above it and reserves the star expansion's headroom under the same ceiling, and readers refuse an id column value they cannot represent — the saturating cast that silently collided two distinct out of range ids on one reported value is gone, and the error names the column.

**Seven ABI-visible JSON documents changed shape while their symbols kept their signatures.** `pio_schema_versions_json` dropped four keys. `pio_dist_capabilities_json`, `pio_arrow_catalog_json`, `pio_scopf_to_json`, `pio_package_to_json` and `pio_dist_summary_json` renamed `schema_version` to `powerio_version`, and `pio_arrow_catalog_json` also dropped the per-table `schema_version`. `pio_summary_json` gained `topology.n_buses` and `topology.n_branches`; its `counts` block stays the case file's own inventory, so a 3-winding transformer is one row there rather than the bus and three branches it lowers to. The Arrow metadata key `powerio.schema_version` is `powerio.version`. A binding built against ABI 4 passes the handshake and then reads `null` for keys it mirrors, which is why the integer moved.

**A nonfinite float spells itself as a string in every document powerio authors.** JSON has no `Inf`/`NaN` literal, and through 0.8.x serde wrote a nonfinite field as `null`, which the reader refused on the way back — `powerio package` refused stock case9241pegase over seven generators whose absent reactive limit legitimately reads as `Inf`, and every consumer moving a parsed network as JSON hit the same wall. A float position now writes `"Infinity"`, `"-Infinity"`, or `"NaN"` and reads back either a number or one of those spellings, one convention across model JSON, the multiconductor payload, and the `.pio.json` document, so every document powerio writes reads back. The multiconductor bound fields keep accepting the `null` a pre-0.9 writer emitted, restored by field role as before; everywhere else a `null` is refused with a message naming this change. The published schema states the string arm on every float position, and `to_json_with_diagnostics` returns an empty record list — nothing degrades anymore, and the channel stays for whatever write-side finding comes next.

**The MCP server works over a real transport.** The mcp 2.0 SDK rewrites a string argument into a parsed object whenever its annotation is not exactly `str`, so every JSON-carrying argument (`json`, `content`, `package_json`) arrived as a dict and failed validation — a model could parse a case and could do nothing multi step with the result, and no test saw it because every test called the tool functions in process. The three arguments are bare `str = ""` now (empty means unset), a regression suite drives the server over stdio through the client SDK, and the closed argument sets advertise themselves: `json_format` and matrix `kind` carry `enum` in the tool schema, and the accepted case format names are in the tool descriptions. Errors lead with their diagnostic code instead of a prose prefix, and the Python exceptions carry the same code as a `.code` attribute. The directory writers (`pypsa-csv`, `gridfm`) fill a fresh staging directory and install it through the same containment resolution as a single file write, per target, with `overwrite=false` refusing before anything moves — they previously created children the containment policy never saw. `powerio.mcp.sandbox` exports `PathNotAllowed` so a consumer catches a containment refusal by type, and `python -m powerio.mcp` and the `powerio-mcp` console script are stated consumer entry points that do not move without a version bump.

**The OpenDSS reader takes an opt-in include root.** Confinement to the case file's own directory stays the default, but a case split across a feeder directory and a shared component directory — ordinary OpenDSS practice — was unreadable even when one configured root admitted both. `DssReadOptions { include_root }` widens the boundary to a directory the caller names, with every existing guard (byte budget, include count, nesting, the symlink closure) applied against the widened root, and the MCP server passes the allowed root that admitted the case, so an operator's configured containment is the one policy in force. String input parsing still resolves no includes at all.

**The first errors a new user hits say what happened.** `READ.IO.FAILED` names the file it could not read. A directory that is not a PyPSA CSV folder is refused as a directory instead of being diagnosed by its "extension". `CANONICALIZE.NORMALIZE.NO_REFERENCE_BUS` states the actual rule — a reference must host an in-service generator — instead of contradicting a bus table that plainly shows a REF bus. `REQUEST.FORMAT.UNKNOWN` lists every accepted format name, held to the routing matcher by test. And two silent semantic decisions now announce themselves at the same gateway, the normalize pass that prepares a solver-ready copy: `CANONICALIZE.NORMALIZE.REFERENCE_DESIGNATED` when it designates a slack the case did not state, and `CANONICALIZE.NORMALIZE.GEN_COST_ABSENT` when the copy has in-service generators and no cost data, so a zero objective stops masquerading as an optimization. Both live at normalize rather than at parse deliberately: whether a case carries costs is the case's business, a conversion leg must not count it, and the conversion matrix keeps measuring what a format can express rather than what a fixture happens to contain.

**An instance build refuses a concave cost row.** A negative quadratic coefficient passed through untouched for a lone generator and was silently flattened in the shared bus merge, so the same row priced a bus two ways depending on its neighbours. The readers keep the row — it is the case's data — and `powerio-prob` refuses it at the one point both builders read cost curves, with `BUILD.INSTANCE.CONCAVE_COST` naming the generator and the coefficient. A zero coefficient keeps its deliberate flat reading.

**OpenDSS regulator banks reach BMOPF as the regulator subtypes.** A BMOPF document carrying `single_phase_autotransformer` or `open_delta_regulator` already round tripped verbatim through the untyped passthrough; the loss was on the OpenDSS side, where a RegControl targeted regulator emitted as a plain `single_phase` transformer and an autotransformer dropped with a diagnostic. The dss reader now classifies a single phase series regulator into the autotransformer subtype and two line to line legs spelling ABBC, BCAC or CABA into one open delta regulator, the writer emits both with the field grammar BMOPFTools defines (`EMIT.BMOPF.TRANSFORMER_OPEN_DELTA_MERGED` names the absorbed leg), and every ambiguous pattern keeps today's typing — a wrong classification is worse than a drop. A consumer integration run over the branch found the adjacent hole, also closed: a fixed tap open delta bank (two one phase Delta/Delta legs, no RegControl, an ordinary deck) had no classify arm and both legs dropped silently; the one phase arm now takes every conn pairing. The subtypes are a schema extension the BMOPF task force has not yet absorbed; the writer documentation says so next to `voltage_source.cost`, which has the same standing.

**BMOPF output targets schema 0.2.0, and a document says which version it was written against.** The task force's schema now lives in its own repository, `distribution-system-opt/dsopt-schema`, with one immutable directory per version; `BmopfProfile` names a version, answers its `$id` and version string, and resolves a version from a stated `$id`. The reader resolves it from `meta.$schema` and reports `READ.BMOPF.SCHEMA_ABSENT` when a document states none and `READ.BMOPF.SCHEMA_UNKNOWN` when the value names no version. Both are warnings and both documents still parse, because the reader accepts either version whatever it finds: every class 0.2.0 declares at the top level also reads from the `extras` slot 0.1.0 files it under. What an unresolved version costs is a consumer's assumption about which layout it is looking at, so the reader names it rather than leaving it to be discovered. The historical draft schema locations of the `bmopf-report` repository resolve to 0.1.0, the only version that repository held, so the two published example networks resolve.

The writer targets 0.2.0 by default and 0.1.0 through `BmopfEmitOptions::with_profile`, so nothing loses the ability to write the version the task force accepts. A 0.2.0 write states the IBR, control profile, DC and time series tables at the top level instead of under `extras`, keeps the nine transformer fields (the tap ratio and its bounds, the four winding neutral fields, the two no-load fields) in their subtype objects, spells the ratio `tap_ratio` the way the regulator subtypes do, and stamps `meta.schema_version`. A 0.1.0 write relocates the same set under `extras` and reports each move, unchanged. 0.2.0 is a proposal, opened as `distribution-system-opt/dsopt-schema#1` and not ratified; it restores the classes the task force's draft carried until July and settles the array dimension, conductor ordering, transformer current limit and ideal equipment questions the accepted text leaves open. Both schema versions are vendored under `tests/data/dist/bmopf/`, and written output is validated against the version it was written against.

**The BMOPF field mapping is written down.** `docs/src/bmopf-field-mapping.md` maps every BMOPF field to its PowerIO field and unit, class by class, states the matrix and array ordering rules, lists the classes that travel retained rather than typed, and states which BMOPF fields each active constraint family and the objective term read, plus which solved value lands in which `McAcOpfSolution` column. The DC, geometry, conductor data and time series classes travel and re-emit unchanged but enter no calculation, and the page says so rather than leaving it to be found. The comparison against BMOPFTools is limited to the data that toolchain writes, its one-triangle matrix spelling and its two regulator subtypes; comparing admittance stamps, constraint activation and objective terms needs the toolchain, which is not published.

**The BMOPF fixture provenance is measured rather than asserted.** `tests/data/dist/README.md` named a repository that had moved, a commit no vendored file came from, three corrections that were not applied, and three hashes no vendored file has. Measured, the three files are identical to `distribution-system-opt/bmopf-resources` at `f2e368470a5012dd264d1f5a2f867867fb926615` with nothing on top. The license file now states the two examples separately: the ENWL derivative is CC BY 4.0 from its CSIRO Data Collection release, and the IEEE 13 node derivative is governed by the OpenDSS distribution license beside it, so it is not CC BY 4.0.

**Arrow `solver_storage` carries the two efficiencies.** `charge_efficiency` and `discharge_efficiency` append after `q_loss` in table 13 — `SolverStorageRow` always carried both, the storage state constraint reads both, and appending columns is exactly what the catalog's append only rule is for.

**The `powerio-json` token is gone, and a bare model JSON document classifies as `model-json`.** Balanced model JSON is powerio's own document rather than a case format, and `to_json`/`from_json` (`pio_to_json`/`pio_from_json` in C) have carried it for releases, so the token routed one thing through two entry points and made powerio look like the author of a case format it never wrote. `TargetFormat::PowerioJson` and `TransmissionFormat::PowerioJson` are removed, `target_format_from_name` no longer answers to `powerio-json`, `powerio` or `json`, the hidden CLI `--to powerio-json` arm and its deprecation warning are gone, and `pio_parse_str`/`pio_to_format` refuse the three tokens with `REQUEST.FORMAT.UNKNOWN`. **The bare `json` alias goes with them**, so a caller that wrote `"json"` meaning "let it sniff" must name a format or parse by path. A `.json` file holding model JSON is no longer routed to a reader by `parse_file`: the sniffer refuses it and the message names `from_json`. The CLI `powerio.summary` document and the MCP server's responses state `"json_format": "model-json"`; the MCP validator still accepts `powerio-json` and its short spellings as inputs, since its schema is versioned with the Python package rather than the C ABI.

**The JSON classifier answers a closed set of families, and every fixture is held to it.** `JsonClass` gains `ModelJson` beside `Package`, so a consumer routing a bare `.json` can name a model JSON document without a case format token existing, and `JsonClass::family()` is the one place the family token is spelled. That spelling now crosses every surface unchanged: `pio_classify_str`'s label, the Python `classify_json_text` status, and the Julia family symbol are all one of `transmission`, `distribution`, `package`, `model-json`, `ambiguous`, `unknown`. The set is closed and additive — spellings are permanent, a family is never removed or redefined, and a new one is a minor release with a changelog line — because a file picker dispatches on it. `pio_build_info` reports it under `json_classes` and Python exposes `json_classes()`, so a binding reads the set rather than hardcoding it. A corpus test classifies every `.json` fixture in the tree against a stated expected class, so a new fixture must say what it is, and a fuzz target drives `classify_json_text` and `pio_classify_str` over arbitrary bytes asserting no panic and no undocumented answer. `Detection`, `JsonClass`, `JSON_CLASSES` and `classify_json_text` are re-exported at the crate root beside the parse entry points — the classifier is the surface consumers are told to adopt, so it is at least as reachable as the token it replaced — and the recognition rule is stated in prose in the schema README, so a consumer classifying a dropped file in TypeScript, Python, or Julia implements the rule instead of inventing one. `DiagnosticSeverity` and `DiagnosticCode` hoist to the crate root beside `StructuredDiagnostic`, whose fields they type.

**Generator cost reaches Arrow, and `solver_bus` carries area and zone.** Two tables append to the catalog: 21 `solver_gen_cost`, dense over solver generators in `solver_gen` order, carrying `model`, `startup`, `shutdown`, `ncost`, `coeff_count` and `coeff_offset`; and 22 `solver_gen_cost_coeff`, the flattened coefficient vector as `(gen_index, position, value)` that a header row slices with its offset and count. Values are per unit on the network's MVA base, which both tables state in schema metadata alongside the group axis. `model == 2` reads position `i` of a `coeff_count` long slice as the coefficient of `p^(coeff_count - 1 - i)`; `model == 1` reads even positions as breakpoint active power and odd positions as the curve value there; `model == 0` is a generator with no cost row, and its `coeff_offset` is the sentinel `-1`. `ncost` is the count the source declared and `coeff_count` the number of values stored, so a curve whose declared count outruns its coefficients stays visible instead of being repaired. `solver_bus` gains `area` and `zone` at the end of its column list in the same change. Both are append only: no existing table id, column order or `PIO_ABI_VERSION` moves, and a consumer addressing columns by name sees nothing shift.

**Deleted and added.** The three `pio_acopf_*` symbols are gone: no C consumer, and `acopf` appears nowhere in PowerIO.jl. Re-cut them additively when a consumer exists and can say what shape it needs. `pio_normalize_with_options` is the fourth removal, folded into `pio_normalize` above. `pio_build_info` returns one document — version, ABI integer, compiled features, foreign schema versions, `diagnostic_namespaces`, `error_categories` and `json_classes` — shaped after `curl_version_info`, and the last three are the sets a binding reads from it rather than hardcodes. `pio_parse_bytes` takes `(const uint8_t *, size_t)` and every `pio_parse_str` format name plus `pwb`.

**`parse_bytes` on all four surfaces, and byte entry points for every document owner.** Rust, C, Python and Julia. It is the only in-memory route to the PowerWorld `.pwb` binary reader, and it opens nothing, which is what makes it the right entry point for input you do not control. `BalancedNetwork::from_json_bytes`, `powerio_dist::parse_bytes`, and `NetworkPackage::from_json_bytes` complete the set: a browser or archive consumer that already holds bytes hands them over directly instead of decoding through `File.text()`, which replaces every invalid byte with U+FFFD and reports nothing — a CP1252 OpenDSS deck reached the reader silently mangled that way. `classify_json_bytes` applies the same rule before routing: a leading UTF-8 byte order mark is accepted and invalid UTF-8 is `unknown`; model JSON parsing returns the coded malformed source error instead of replacing a byte.

**The DC susceptance reads the whole series impedance, and states its sign once.** `DcConvention` offered `b = 1/x` and MATPOWER's `b = 1/(x·τ)`; neither reads the branch resistance, so a case with a real r/x ratio had no convention describing it and every consumer computed one by hand. `SeriesImpedance` is `x/(r² + x²)` with phase shift injections and no tap scaling, and it is the new default — a caller that passed no convention gets different numbers, and the gap grows with r/x, so it is small on transmission cases and large on distribution ones. `branch_susceptance` returns a **positive** Laplacian edge weight. PowerModels and tellegen write the negative one; that is their convention. A test holds all three variants to one sign, so a caller that negates once cannot get a sign flipped matrix from the choice of variant. `PaperPure` is now `ReactanceOnly`, which names the formula rather than a paper, and it is not deprecated: `b = 1/x` is the textbook DC linearization, so reproducing a published result needs it exactly as written. The CLI takes `--convention series` and Python takes `"series"`.

**The DC OPF instance and bundle state the complete affine model.** `fixed_nodal_withdrawal()` returns `p_d + g_s + p_shift` for `L theta = Cg pg - fixed`, and `branch_flow_offset()` returns `-b * shift` for `f = BAt theta + offset`. The instance retains `synthesize_unrated_limits` with a false serde default for older documents. Bundles add `shift.mtx`, `flow_offset.mtx`, and `fixed_withdrawal.mtx`, record the synthesize option, and give every emitted data file exactly one `operators[]` row, including `c0`, `c0_gen`, and `gs`.

**One version number in every document powerio authors.** powerio stamped fifteen; nine were invented for its own artifacts, six of those were write only, and two claimed 1.x stability inside a 0.x library. Every document powerio authors now states `powerio_version`, the release that wrote it, and `powerio::version` holds the acceptance rule: a document loads when it shares this build's lineage, the major once it reaches 1 and the major and minor pair while the major is 0. `.pio.json`, the SCOPF document, the DC OPF bundle manifest, the geo layer sidecar, the Arrow catalog and table metadata, and every summary document change their version field — **regenerate stored artifacts**. A `.pio.json` from 0.8.x or earlier states no version at all; it deserializes to the empty string rather than defaulting, so the gate stays closed and the reader names the release that wrote it. A foreign format keeps its own version: powerio implements case formats and authors none, so pandapower's `3.0.0` and the BMOPF `$schema` are reproduced, never set. The served JSON Schema path follows the same lineage the reader accepts, so `pio-package/0.9` is the current document and the retired identifiers stay published.

**The 1.0 API uses one spelling for each supported operation across surfaces.** The distribution model types use the `Dist` prefix (`DistWinding`, `DistWindingConn`, `DistLocation`, `DistCoordsKind`, `DistGeoMeta`, `DistCanvas`), which also removes the numbered names schemars had generated beside them. The source format parameter is `from` (`from_` in Python) across every string and bytes entry point instead of half `from` and half `format`, and `powerio.parse_str` requires the format like its siblings. `BalancedNetwork::to_canonical_format` is the balanced counterpart to the distribution operation, producing a regenerated write when byte exact echo is not wanted. `gridfm_record_batches` names the batch function and the one network wrapper carries the suffix. The study edit's rating field is `delta_mva` because it patches the apparent power fields `rate_a`, `rate_b`, and `rate_c`. The schema `$id` carries its filename so references constructed from the documentation resolve.

**0.9 is the bridge: the 0.8 names live for exactly one release behind warnings that work.** The 0.8.x deprecation aliases never actually deprecated anything — `powerio/src/lib.rs` re-exported only the new names, so `use powerio::Network;` got a compile error rather than the promised warning. 0.9.0 fixes the bridge instead of abandoning it: `Network` is `BalancedNetwork`, `DistNetwork` is `MulticonductorNetwork`, `build_scopf_instance_from_str` is `parse_scopf_str`, `Branch::legacy_total_charging_b` is `total_charging_b`, and `DcConvention::PaperPure` is an associated constant equal to `ReactanceOnly` that works in expression and pattern position — each reachable where 0.8 code looks for it, each warning naming its successor and the 1.0.0 removal. Python bridges the same way: `powerio.Network` and `powerio.dist.DistNetwork` resolve with a `DeprecationWarning`. `scripts/deprecated-inventory.sh` lists the whole set, and its `--assert-empty` run is the 1.0.0 gate that deletes it. The retired `powerio-json` token is the one name with no alias, since model JSON stopped being a conversion target; passing it now gets guidance naming `to_json`, the MCP `json_format` channel, and the `model-json` classification family. [Coming from 0.8.x](https://powerio.dev/guide/abi-v5.html).

**Numerical guards across matrix assembly and sensitivities** ([#292](https://github.com/eigenergy/powerio/issues/292)). Each of these passed a value whose reciprocal is astronomical, or used a tolerance that could not separate the case it was written for from a nearby one, and the matrix came out wrong with nothing saying so. An impedance denominator is bounded on magnitude rather than tested against exact zero, so `x = 1e-300` no longer annihilates every real branch sharing a Laplacian diagonal. A tap the builder cannot divide by is `DegenerateTap`, a new `Error` variant, and the four admittances are checked after they are computed since each input can be in range while a product is not. `branch_susceptance` returns `NaN` for a denominator that is not finite, which `SeriesImpedance` already did: `1/±inf` is `0.0`, so `ReactanceOnly` and `Matpower` read an infinite reactance as a zero weight edge and dropped the branch from a Laplacian that Y_bus rejects outright on the same handle, and because `Matpower` divides by `x · τ` two finite factors whose product overflows read the same way. LODF islanding is decided by an iterative Tarjan bridge finder over the branch endpoints rather than by a tolerance that passed a *near* bridge and amplified its column to about 1e9. Both Cholesky pivot floors are `n * f64::EPSILON * max|a_ij|` instead of one absolute constant that was at once too strict for a legitimately small scaled matrix and far too loose for one whose entries run to 1e12. The `mtx` writer emits a `symmetric` header only on bit equality with a stored mirror, so a matrix that was merely close no longer goes out under a header that makes a reader rebuild it changed. Ordinary cases are unchanged; the degenerate inputs get an error or a recorded skip.

**Errors belong to the crate that raises them.** `powerio::Error` had 35 variants and 15 were never constructed in `powerio`. `powerio_matrix::Error` and `powerio_prob::Error` now carry what each crate raises — `powerio-matrix` had no error type at all and re-exported the hub's — and a variant several crates raise stays in the hub as shared vocabulary. Each new type wraps the layer below through `#[error(transparent)]`, so a hub failure crossing the boundary keeps its `Display` text byte for byte; the C ABI reports errors as text and nothing else, so a wrapper that restated the message would change what every binding prints. `powerio-pkg` gets a real error type: `from_json` returned one opaque `serde_json::Error` for malformed JSON, an unreadable lineage, and a `model_kind` contradicting its payload, which are now `Malformed`, `UnsupportedVersion` and `ModelKindMismatch`. **Fixed:** `package_pyerr` mapped every `.pio.json` failure to a bare `ValueError`, so `except powerio.PowerIOError` did not catch a package failure although it caught every other parse failure.

**One diagnostic record, and the stage comes from the code.** `powerio-dist` and `powerio-pkg` each defined a `StructuredDiagnostic`, a `DiagnosticCode`, a `DiagnosticSeverity` and a `DiagnosticStage`, bridged by a lift that mapped any stage a newer distribution crate added onto `read`. There is one of each now, in the new `powerio-diag` crate below both, so a distribution finding reaches a package as itself and can carry the `source_ref` it previously had nowhere to put. `StructuredDiagnostic::new` takes no stage argument: the stage is the first segment of the code, read back through `StructuredDiagnostic::stage()`, so a record cannot state a stage its code contradicts — a refused OpenDSS include was emitted under `READ.DSS.INCLUDE_REFUSED` at stage `parse` and now reads as `read`. In `.pio.json` the `stage` field is optional, written from the code and ignored on read, so a producer whose namespace is outside powerio's ten omits it. The stage enum gains `build` (assembling an index, a matrix, or a solver table from a case that already parsed) and `request` (a call naming a format or an option powerio does not provide); both land before 1.0 freezes the set, since an addition after it is a value an older validator rejects.

**Every warning carries a code, and every code is registered.** A warning was a free-form string: useful for a person, opaque to a script. Every emission site across the workspace now names a registered entry instead of writing a literal, so the text channels are rendered from the records and read `CODE: message` — `EMIT.PSSE.FIELD_DROPPED: generator cost curves dropped: PSS/E .raw has no cost data`. Split at the first `": "`; the left side matches `NAMESPACE.SCOPE.SPECIFIC` and cannot contain a colon, the right side is prose under no stability promise. **Every consumer that matched a warning by its whole text must move**; a substring or a `is_empty` check is unaffected. Codes are families rather than one per site: what differs between two sites of a family is which field or record it was, which belongs in `details` where a script can read it. Each crate declares its own registry — `powerio::diagnostics::codes` and its siblings — and the entry carries the default severity, the `ErrorCategory` projection for the codes that can be fatal, and a one line summary. `Error::code()` lands on all five error types beside `category()`, exhaustive with no wildcard, so a new variant is a compile error until it is coded, and a test holds `code().category` to `category()` for every variant. `Error::ReferenceBusCount` is the one variant raised from two stages, so it carries the raising site's choice: build it with `Error::no_reference_bus` (canonicalization) or `Error::reference_bus_count` (index build) rather than the struct literal.

**The three catch-all codes are retired.** `READ.TRANSMISSION.PARSE_WARNING`, `READ.GRIDFM.FIDELITY_WARNING` and `READ.DIST.PARSE_WARNING` existed only because the strings they wrapped had no identity of their own. A reader's findings arrive coded now, so `NetworkPackage::from_balanced_with_read_warnings(net, code, warnings)` is `from_balanced_with_read_diagnostics(net, diagnostics)` and `record_read_warnings` is `record_read_diagnostics`; the two exported constants are gone from `powerio-pkg`. `from_multiconductor` takes the parse findings as they are, which also deletes the message equality filter that kept a typed finding and its warning twin from appearing twice — there is one list now and no twins. `READ.OPERATING_POINTS_DROPPED` (two segments, so outside the grammar) and its per format sibling become `READ.PACKAGE.OPERATING_POINTS_DROPPED`. Every retired code stays in its registry so its identity is never reassigned and a document carrying one still reads.

**The stored module's codes speak the module vocabulary.** The seven codes describing operations on the stored module carried the retired `PACKAGE` segment: `PARSE.PACKAGE.MALFORMED`, `PARSE.PACKAGE.UNSUPPORTED_VERSION`, `VALIDATE.PACKAGE.MODEL_KIND_MISMATCH`, `REQUEST.PACKAGE.NO_SUCH_INDEX`, `REQUEST.PACKAGE.WRONG_MODEL_KIND`, `BUILD.PACKAGE.PAYLOAD_FAILED` and `EMIT.PACKAGE.SERIALIZE_FAILED`. Each is now the same code under `MODULE`, and the `PACKAGE` spelling stays registered as retired so a document carrying one still reads and its identity is never reassigned. A consumer branching on one of the seven moves to the `MODULE` spelling. The four codes the legacy 0.9 reader emits about a package document keep `PACKAGE`: that is the document family's name.

**The registry has gates, and the workspace gate lives in `powerio-capi`.** Per crate: every code matches the grammar, its first segment is one of the ten namespaces, and no code appears twice. Workspace wide, behind `cfg(all(feature = "dist", "pkg", "prob", "matrix"))` — the feature set the release CI job already builds — every registry is concatenated and held to global uniqueness plus disjoint scope ownership, so two crates cannot both claim `EMIT.PSSE`. `scripts/diag-inventory.sh` extracts every code literal and every error variant from the tree, which is how the registries were built: a hand audit of the same tree missed two entries while specifically hunting for them.

**OPF and SCOPF instances carry what a model reads.** `ReferenceBuses` replaces `Vec<usize>`: a consumer that grounded one slack bus wrote `.first()`, which grounds one island of a network of several and leaves the rest singular, so the new type has no `first()` — walk it with `iter()`, or call `single()`, which errors unless the set holds exactly one bus. The serde form is unchanged. `nodal_generator_data` aggregates several generators at one bus instead of refusing, combining cost curves by the parallel rule `q = 1/Σ(1/qᵢ)`; `Error::MultipleGeneratorsAtBus` is gone and the method no longer returns a `Result`. `build_dc_opf_instance` reads bus shunt conductance, which it never did although the AC builder always had, and carries it as its own vector beside `p_d` rather than folded into it. `ScopfInstance` gains the contingency count, `ScopfShuntRow.j_sh`, the reactive capability block, `violation_cost`, and `device_class_layout`. **Every SCOPF ordinal comes from document order**: `j_dev` is the position within the row's device class and `j_sdd` is the canonical producer block followed by the consumer block. Serialization defaults to base 0 and can select base 1 without changing external identities or value fields. The explicit layout enum reports whether source device classes are contiguous without changing those ordinals.

**Fixed: a bus hosting a flat generator alongside a quadratic one overstated its cost.** `combine_costs` in `powerio-prob` dropped the merit-order offset in that case, adding a fixed constant to the reported bus cost at every dispatch. The `q` and `c` coefficients were right, so dispatch was unaffected and only the reported objective was wrong.

**Fixed: Python's `to_dense()` mixed two bus spaces.** It returned case-mirror tables beside a lowered-view `reference_bus`, `n_components` and `is_radial`, and a `bprime()` whose shape did not match the tables next to it. `_BalancedNetwork.lowered()` is new and `to_dense` builds every field from it. `reference_bus` keeps reporting `None` when there is no unique reference; what changed is the space the tables beside it describe.

**Geo.** A branch key no longer reads a bare `id`: GIS exports and RFC 7946 tooling write a feature row counter there, and a bare integer was read as a 1-based positional row alias, so a counter put the route on an unrelated branch whenever counter order and case branch order disagreed. `geo_layer_from_aux_substations` lifts the aux `Substation` table into a layer for a case with no display file, and the aux bus reader promotes a bare `Latitude`/`Longitude` pair. `GeoApplyReport` counts `unlocated_buses` and `unlocated_branches` over the whole model, so a caller can tell "no geo data supplied" from "geo data supplied and nothing matched" — `apply_substation_points` built its own report and returned both counts zero, so `require_located` passed whatever that join left behind.

**A PSS/E two-terminal DC record's received power is priced by the record itself.** The reader set `pf = pt = SETVL`; the record states the DC current (`SETVL/VSCHD`, kA at kV), which prices the line loss `I²·RDC` in MW exactly, so the inverter now receives the demand minus the line's own drop. A negative `SETVL` under `MDC = 1` is the same demand measured at the inverter, and under `MDC = 2` `SETVL` is a current demand in amps — previously read as MW. The writer emits `SETVL` in the stored mode's own unit, so a re-read lands on the same operating point. `Hvdc` values read from real PSS/E input that states a resistance and a voltage schedule change; cross-format writes synthesize `RDC = 0` and are unaffected.

**The conversion matrix stops taking losses the formats don't have to take, and green cells must earn it.** Writers dropped, or warned about, data the matching reader was already prepared to take back: the canonical MATPOWER writer now emits `mpc.dcline`, `mpc.dclinecost` (the reader now reads it; a `toggle_dcline` zero-padding row reads back as no cost), `mpc.bus_name`, and the standard 21-column gen row whenever a generator carries capability columns; egret states `startup_cost`/`shutdown_cost`; pandapower gains the `dcline` table its reader has read all along, and generator reactive output rides `res_gen.q_mvar` — pandapower states solved Q as a result, not an input, so every PV machine and the slack used to read back at `qg = 0` silently. Readers stop retaining what powerio's own writers synthesize (positional circuit ids, zero load-component splits, default DC converter tails, PSLF's raw record echoes), so cross-format hops stop warning about restatements; a pandapower `max_i_ka` is one fact with `rate_a`, not two; and a costless network writing no `mpc.gencost` is the source's own shape, not a loss. The matrix harness itself now holds every cell to the admittance matrix entry for entry and the per-bus injections — the power flow problem must survive whatever a format drops — and a cell claiming zero warnings must leave the full typed model bit-identical, so suppressing a warning without carrying the data fails the gate rather than greening a cell. Every same-format transmission and distribution cell is green; every remaining warning names a source ambiguity or a field the target format cannot represent.

**Every writer declares what it drops, and the two PowerWorld readers agree on one id rule** ([#330](https://github.com/eigenergy/powerio/issues/330)). The MATPOWER writer declared dropped passthrough extras; the PSS/E, PSLF and PowerWorld writers dropped them silently, and PSS/E to PowerWorld dropped the area table with no warning either. Each writer spells out the keys it replays and carries one warning with the count of elements whose extras fall outside that rule, over every family that can hold extras — buses, branches, loads, shunts, switches, storage, HVDC and 3-winding transformers. The area table gets its own line, since it is a typed field rather than a passthrough. The readers disagreed too: the pwb reader kept the padded `" 1"` circuit and the trimmed ids the aux tokenizer hands back, while the aux reader dropped the positional default, so the pwb to aux leg diffed on whitespace. Device ids and circuits are stored trimmed now, and a value equal to the positional default the writer's allocator re-derives is not retained — **a consumer reading `extras["id"]` off a pwb case finds nothing where a default used to sit.** The conversion matrix baselines do not move; over a 178 file corpus the undeclared extras and area losses go from 34 to 0.

**PSS/E tokenizes both delimiter styles the same way.** The comma path trimmed every field after unquoting while the space path pushed quoted interiors verbatim, so `' 1'` read as `1` from a comma delimited record and as ` 1` from a space delimited one — the same record body, two different field lists. PSS/E string columns are fixed width and blank padded, so the trimmed form is the value and both paths trim. A quoted `/` is text, and a blank quoted field holds its column under either style rather than vanishing and shifting every column after it. Any record that padded a quoted field parses to different values.

**Fixed: an out of service load or shunt wrote as live MATPOWER demand.** A MATPOWER bus row states one demand and one shunt with no status of their own, and the canonical writer folded every element into the row regardless, so a solver reading the output saw load the source had switched off. Only in-service elements reach the row now, and the warning names the MW and MVAr left out. This changes the numbers a MATPOWER write produces for any source with a load status column (PSS/E, PSLF, PowerWorld, pandapower, PyPSA) that has an idle element; a source with none is unaffected. **Fixed: a Surge HVDC link's received power came back negative.** `read_hvdc_link` set `pt = -setpoint`, but `Hvdc::pt` is MATPOWER's PT column, the power arriving at the far end, positive. It is derived from the link's own loss model now, like every other reader here.

**The MCP path containment policy is importable.** `powerio.mcp.sandbox` holds what the server applies to every `path` and `out_path`: `checked_path` decodes a local path or `file://` URI, refuses remote schemes, resolves symlinks — including a dangling final component under `for_write` — and raises unless the result lands under the configured roots. It imports only the standard library, so a server built on another MCP SDK gets the same rules by calling it rather than by reimplementing them, and `powerio.mcp` resolves `main` lazily so reaching the sandbox does not pull in the SDK. `POWERIO_MCP_ALLOWED_ROOTS` is the primary variable; `POWERIO_MCP_ROOT` and `POWERIO_MCP_ALLOWED_ROOT`, an alternate legacy spelling, are read in that order when it is unset.

**Repository.** `scripts/capi-header-regen.sh` regenerates `powerio.h` with cbindgen and diffs it, wired into the `c-abi` job and `scripts/ci-mirror.sh`. The existing parity script compares symbol *names* only, so a reordered argument, a changed type, or a new struct field passed it — the class of defect that once shipped `pio_convert_file` with two arguments reversed and still linking. Published crate tests and benchmarks use only self-contained synthetic fixtures.

**Known.** Two numerical guards are stricter than the inputs they judge: the incidence tap guard rejects a tap under conventions that never read it, and the sensitivity pivot floor uses a global scale that rejects a well-posed Laplacian with wide dynamic range ([#324](https://github.com/eigenergy/powerio/issues/324)). Both are loud, accurate errors rather than silent wrongness, so they are filed rather than changed under the freeze.

## 0.8.3

Correctness fixes for the OpenDSS writer and the BMOPF reader. No API, C ABI, or schema version changes: `PIO_ABI_VERSION` stays 4, `PIO_DIST_ABI_VERSION` stays 1, and `.pio.json` stays at schema 0.2.1. Two behaviors change in ways a consumer can observe, both below.

**A center tapped service exports OpenDSS that solves to the right answer.** Reported in [eigenergy/PowerIO.jl#79](https://github.com/eigenergy/PowerIO.jl/issues/79) against three 19 kV SWER feeders. A dss node list is positional, the phase conductors first and the return last, and a center tapped service maps as `[p1, n, p2]`. The writer emitted one `Load` record over that map, so the engine discarded the conductor it could not address: on the reported network the load drew 0.652 kW of its stated 2.608 and the second leg floated to 1.35 pu, converged, with nothing in the warnings. Such a load now emits one single phase `Load` per leg. The split keys on the conductor count rather than on unequal per phase power, which a center tapped consumer does not have, and the return conductor is located from the bus grounding rather than assumed last. A terminal map longer than the record's conductor count now warns, the mirror of the short map warning that already existed.

Three more silent paths from the same report: a three winding star whose third arm is zero cannot be solved by OpenDSS, which collapses the secondary legs to about half voltage instead, so the writer substitutes the split from the OpenDSS center tap example and says so; the BMOPF and PMD readers warn when a document states no frequency and carries line susceptance, since the 60 Hz default costs a 50 Hz feeder about a fifth of its line charging; and a `center_tap` `v_nom_to` at about twice the secondary bus's own phase to neutral band warns, that being the full span rather than the per leg voltage the convention asks for.

**A malformed BMOPF numeric field is refused rather than read as `NaN`.** `bmopf::read` mapped every numeric field through `as_f64().unwrap_or(f64::NAN)`, so a string, a null, an object, or an array holding one of those became `NaN` and the parse continued silently. Schema 0.1.0 spells no `null` anywhere and types the bounds and ratings as `nonnegative_number`, so every value that reached it was already invalid — and a `NaN` bound serializes into `.pio.json` as `null`, which the payload reader restores as ±Inf, an explicit "no limit" the source never stated. Each such field is now an `Error` finding carrying its JSON pointer, so `powerio convert` and `powerio package` exit nonzero on a document that used to parse quietly. The value itself still reads as `NaN`: telling absent from invalid per field is a real feature and it waits for the typed readers of #293.

**Python.** The MCP server is inside the ruff and mypy gates (#297); the exclusions #285 added are gone.

**Repository.** The normalize pass no longer clones the element fields it immediately overwrites, on a pass that runs before every solve.

## 0.8.2

Row provenance from the normalize pass, a PYPOWER bridge, `null` for a nonfinite float in the multiconductor payload, and distribution writer coverage for rated capacitor banks and unbalanced loads. No breaking API changes; two behaviors change in ways a consumer can observe, both below.

**`.pio.json` moves to schema 0.2.1.** `serde_json` writes a nonfinite `f64` as `null`, so a package holding an unbounded rating or an unstated line length wrote a file the payload reader refused — the library could not read its own output. The reader now restores `null` per field: an upper bound reads as +Inf, a lower bound as -Inf, and a length as NaN, the PMD convention. The writer is unchanged, so 0.2.0 and 0.2.1 documents load in each other's readers, which is what the patch bump says. The published schema documents the `null` spelling and keeps every required key required; the multiconductor to balanced pass refuses a line whose length is not a finite number rather than scaling an impedance by NaN.

**Solver table `*_source_rows` values change on an already-normalized input.** `NormalizedSolverTables` used to rebuild provenance in `solver_tables` by re-simulating the normalize filter against the source network. The normalize pass now reports the rows itself through `Network::to_normalized_with_source_rows`, so there is one map instead of two that could drift, and it covers the star-lowered view the matrix builders read. For a raw case the values are unchanged. For a network already flagged `SourceFormat::Normalized` the old map was wrong — an out-of-service element and an isolated bus resolved to the wrong row or to none — and the new values are the identity. A consumer that stored provenance from 0.8.1 output for such a case resolves a dense row to a different source element after upgrading; regenerate it.

**Distribution.**

- Rated capacitor banks convert to OpenDSS. A `DistCapacitor` states `q_rated` at `v_nom`, which is what a dss `Capacitor` takes; banks were dropped with a warning before.
- A load whose phases carry different power emits as one single phase `Load` per terminal. A dss `Load` divides its `kw` evenly across its phases, so one balanced object kept the total and lost the profile. A delta load keeps the balanced form and says what was lost, since its phases sit across terminal pairs.
- A missing winding `kv` is derived from the bus voltage estimate instead of writing a `NaN` token, line level `i_max` maps to `emergamps`, and the BMOPF writer authors `terminal_conventions` from the network's own terminal naming when the block is absent.
- A refused OpenDSS include is an `Error` finding, so `powerio convert` and `powerio package` exit nonzero on a case whose `Redirect` escapes the case directory. The output is still written, for inspection. An include the OS refuses to open for an unrelated reason stays a warning.

**Python.**

- `Network.to_ppc()` and `powerio.from_ppc(ppc)` bridge a PYPOWER case dict, so a downstream server no longer hand builds the tables and hand serializes them back to MATPOWER text.
- The generator view carries `caps`, the MATPOWER gen columns past `PMIN` in column order, `None` where the source stated nothing.
- The MCP server runs on the mcp 2.0 SDK.

**Repository.** ruff, mypy, and stubtest gate the pure Python layer; a fuzz smoke run and the book tests gate every PR.

## 0.8.1

Text-writer hardening, JSON reader fidelity, a document-version report
over the C ABI, and a release gate that tests the Julia binding before any
binary ships. No breaking changes: every 0.8.0 API, format token, and serialized
document is unchanged.

**Security.** The psse, pslf, powerworld, and OpenDSS writers replace a
line terminator inside any quoted or free-text field. A name that held a
`\n` or `\r` ended the record and made the rest of the text parse as new
records, so a crafted case name, DC line label, circuit id, or bus name
could forge whole records in the written file. Five such paths are now
closed, each with a test that reads the written text back and counts the
records. Upgrade if you write text formats from names you do not control.

- The two C JSON report entry points, `pio_last_error_json` and
  `pio_schema_versions_json`, now run inside the panic guard the other
  entry points use. A panic in either one crossed the C boundary, which is
  undefined behavior.
- `build_ybus` refuses a case whose base MVA is zero or nonfinite. Such a
  case wrote a matrix of `NaN` and the CLI exited 0.
- The auto sensitivity solver reads the real matrix shape (branches by
  buses) instead of the reduced dimension alone, and holds the dense path
  to a 2 GiB memory budget. The dense threshold moves from 512 to 8192,
  because a dense solve is faster than conjugate gradient well past 512
  buses. Set `SensitivityOptions::auto_dense_threshold` to keep the old
  value. PTDF and LODF results are unchanged: both paths were verified
  bit-identical on case30. [0.10.0 returns the default to 512, measured
  against a sparse direct factorization instead of conjugate gradient;
  see the 0.10.0 entry above.]
- The psse field splitter, the powerworld auxiliary token splitter, and
  the pandapower split-frame reader reuse their buffers and move rows
  instead of copying them. Reader output is unchanged.
- New `pio_schema_versions_json` C entry point reports the schema version
  of every document format the library speaks (`.pio.json`, Arrow, the
  distribution capability document, and the BMOPF vintage). A key is
  `null` when the owning feature is not compiled in. `PIO_ABI_VERSION`
  does not cover document formats, so a binding that mirrors one of these
  versions can now read it from the library and refuse a mismatch at load
  or pin time instead of finding it downstream (#270, query half).
- `release-binaries.yml` gates every tag on PowerIO.jl: the workflow
  builds the tag, runs the binding's suite against it, and produces no
  tarballs and no draft release on failure. A planned binding break
  merges the paired PowerIO.jl change first, then re-runs the workflow.
- The retired schema documents under `docs/schema/` are pinned by a test.
  A `.pio.json` written before v0.8.0 declares those URLs, so they stay
  published even though the reader no longer accepts that lineage.
- The egret and pandapower readers keep unrecognized element fields as
  `extras` instead of dropping them silently, matching the PowerModels
  reader. A powerio-written file still reads back extras-free (#263).
- The PowerModels reader reports the taps it discards: a branch with an
  off-nominal `tap` but no `transformer: true` flag reads as a line, and
  one aggregated warning now names the branches and the total. The
  inference rule itself is unchanged.
- `.pio.json` validation diagnoses duplicate payload uids directly
  (`VALIDATE.BALANCED.PAYLOAD_IDENTITY`, a new always-present
  `balanced.payload_identity` pass) instead of leaving the ambiguity to
  surface later as a failed operating-point reference.
- The text-only C conversion entry points warn when a distribution
  writer produced a companion file they cannot return, naming the file:
  an OpenDSS deck referencing a `Buscoords` CSV the caller never received
  no longer fails to compile with nothing to explain why.
- `summary`, `package`, `convert` without `--from`, and `geo
  extract|apply` read and classify a `.json` once instead of twice. The
  distribution reader's own document rule still applies on that path, so
  a JSON that is not a distribution case is refused as before.
- Python `Network.ptdf()` / `lodf()` route through the auto sensitivity
  solver (dense below the reduced-dimension threshold, iterative
  conjugate gradient above it), matching the CLI `sensitivities`
  command. Both take `solver="auto"|"dense"|"iterative"`. On a case above
  the threshold results move from exact-dense to iterative-CG at a 1e-10
  relative residual (#273).

## 0.8.0

BMOPF schema 0.1.0 alignment, one version number for `.pio.json`, and distribution JSON reader validation. Two migration notes: `.pio.json` files written by 0.7.x and earlier are rejected with an error that says to regenerate them from their source case (convert with a 0.7.x install to migrate an orphaned file), and the BMOPF writer targets the published schema 0.1.0 `$id`, so consumers that key on the old `$schema` URI should update their accepted list.

- `.pio.json` carries one version number. `schema_version` (now `0.2.0`)
  covers the whole document, model JSON included: while the major is 0 an
  incompatible change bumps the minor, and the reader accepts exactly its own
  major.minor lineage, rejecting anything else with an error that says to
  regenerate the package from its source case. The `schema`,
  `payload_schema`, and `payload_schema_version` fields and the
  `PIO_PACKAGE_SCHEMA_URL` / `PIO_PAYLOAD_*` constants are gone; the payload
  schema documents under `docs/schema/pio-payload-*` are no longer published
  (the `pio-package/0.2` document embeds every model type). Files written by
  0.7.x and earlier are rejected with the regenerate error. `schema_version`
  is required: it used to default to the current version when absent, which
  let a document skip the lineage check by leaving the field out.
- powerio-dist JSON reader validation (#262):
  - PMD bound arrays keep their finite entries when another entry is a
    null-derived infinity (an unbounded phase): generator
    `pg_lb`/`pg_ub`/`qg_lb`/`qg_ub` and linecode `cm_ub`/`sm_ub` no longer
    vanish whole. The PMD writer spells nonfinite entries back as null; the
    BMOPF writer drops such a field with a warning instead of coercing to 0,
    and the dss writer skips `emergamps` with a warning when the first
    `i_max` entry is nonfinite.
  - A PMD matrix column that is not an array warns and stays zero; the
    parseable columns survive instead of the whole matrix dropping to
    nothing silently. A matrix field that is not an array of columns has no
    shape to keep, so it drops, but it now names itself in a warning.
  - Dangling cross-references warn: a BMOPF or PMD element referencing an
    undefined bus, or a line referencing an undefined linecode, names the
    reference instead of parsing silently into a phantom bus.
  - `parse_file`/`parse_str` no longer route arbitrary JSON to the BMOPF
    reader: a `.json` without the PMD `data_model` marker, and without a
    BMOPF `bus` table beside another BMOPF table, errors (a PowerModels
    document used to parse into a bogus near-empty network). A pre-0.1.0
    feeder fragment with no `voltage_source` still classifies, because the
    reader accepts it. An explicit format override still forces the reader.
- BMOPF schema 0.1.0 (bmopf-report#16). The writer targets the published
  schema `$id` and the reader keeps accepting the pre-0.1.0 spellings:
  - `meta` carries `case_study_generator` (was `generator`) and the system
    `frequency`; the reader also still accepts the legacy top-level
    `frequency`/`base_frequency`.
  - Load `model` strings are uppercase (`CONSTANT_POWER`, `ZIP`, ...).
  - Bus symmetrical component bounds are the per-sequence scalars
    `vpos_min`/`vpos_max`/`vneg_max`/`vzero_max`/`vn_max`; legacy
    `vsym_min`/`vsym_max` arrays map on read assuming zero/positive/negative
    order. `DistBus` renames the fields, part of the `.pio.json` 0.2.0 bump
    above.
  - Three phase transformers emit one lumped `r_series`/`x_series` pair on
    the wye base, with each winding's percent resistance referred to its own
    rating before the sum; the split `_from`/`_to` fields lost their slots.
  - Transformer taps, neutral impedance, and no load admittance relocate to
    `extras.transformer.<subtype>.<name>` (the schema's escape hatch); the
    IBR, control profile, DC, and time series tables relocate under `extras`
    the same way. The reader folds all of them back.
  - A typed `capacitor` element (`DistCapacitor`: `bus`, `terminal_map`,
    `configuration`, `q_rated`, `v_nom`). The DSS converter still lowers
    OpenDSS capacitors to shunt matrices; the dss and PMD writers drop typed
    capacitors with a warning.
  - Lines accept the inline impedance alternative to `linecode` + `length`
    (read into a synthesized linecode) and carry `i_max`/`s_max`. The line
    ratings map to the ENGINEERING line's own `cm_ub`/`sm_ub` (both
    directions; an inline line's ratings stay on the synthesized linecode),
    and the dss writer warns when it drops them (the `normamps`/`emergamps`
    mapping decision is #266).
  - One-triangle matrix spellings mirror on read, the shorthand
    BMOPFTools' reader also accepts; a spelled cell always wins, and both
    writers emit full matrices.
  - Generator `s_max`/`i_max` and linecode `source` are typed fields, read
    and written; the dss and PMD writers warn when they drop them.
  - The `meta` provenance fields (title, description, license, authors,
    data_sources, created, modified, provenance, version) survive a BMOPF
    round trip; the writer keeps owning `$schema`, `frequency`, and
    `case_study_generator`.
  - A grounded terminal counts as referenced, so the unused-terminal prune
    no longer silently drops standalone grounding.
  - The vendored schema and example networks track bmopf-report@f2e3684;
    `cargo run -p powerio-dist --example regen_bmopf_examples` regenerates
    the checked-in example outputs.
- Python: `Network.write_file(path, to)` / `DistNetwork.write_file(path, to)`
  and a `convert_file(..., out=...)` output path write the serialized case to
  disk exactly as produced. Writing `to_format` text through
  `open(path, "w")` corrupts a CRLF source echo on Windows (text mode turns
  each `\r\n` into `\r\r\n`, which PSS/E family tools reject as malformed
  records); the new paths bypass Python's newline translation.
  `DistNetwork.write_file` also writes any sidecar the writer produced beside
  the case, so a dss write that emits a `Buscoords` directive no longer names
  a file that does not exist.

## 0.7.3

Security fixes for parsing untrusted case files. The parsers are written to
reject malformed input with an error, never to crash, exhaust memory, or read
or write files outside the ones named on the command line; this release closes
several gaps in that model.

- A PowerWorld `.aux` legacy `DATA` header whose field list closes before it
  opens (`]` before `[`) no longer panics on an inverted slice. It returns a
  read error, matching the guard the parenthesized form already carried.
- OpenDSS `Redirect`/`Compile`/`Buscoords` no longer read arbitrary local
  files. Parsing from a string (`parse_dss_str`, and the C ABI and Python
  string entry points) disables filesystem includes entirely, so untrusted
  `.dss` text cannot pull in a file such as `/etc/passwd` and echo its
  contents back through bus names. Parsing from a file (`parse_dss_file`) still
  follows includes, now confined to the case directory: an include that
  resolves outside that directory is refused with a warning, whether it climbs
  out with `..` or is an absolute path outside the directory.
- OpenDSS `phases`, `windings`, and `wdg` counts are capped. A single small
  property could otherwise size a dense n by n conductor matrix or a
  per-winding vector into the gigabytes; an oversized value clamps to the
  supported maximum with a warning.
- A PMD ENGINEERING impedance or admittance matrix dimension is capped the same
  way, so an array of thousands of empty rows no longer demands an n by n
  allocation.
- The matrix pipeline and the CLI `sensitivities` command sanitize the case
  name before it forms an output filename. A name like `../../x` or an absolute
  path can no longer steer a write outside the chosen output directory.
- The PowerWorld `.pwd` reader groups drawing records by tag in logarithmic
  time and bounds its substation identity search with a probe budget, so a
  crafted file cannot force quadratic work.
- The OpenDSS include confinement holds for a case file parsed by bare
  filename: an empty case directory no longer passes every path as a prefix
  match, so `Redirect /etc/passwd` in `parse_dss_file("master.dss")` is
  refused. A case directory that itself starts with `..` now confines rather
  than refusing everything under it.
- OpenDSS includes are also checked after symlink resolution: a lexically
  contained include that is really a symlink out of the case directory is
  refused. `parse_raw_file` now confines includes exactly like
  `parse_dss_file` instead of following them anywhere on disk.
- `sanitize_stem` follows Windows filename rules (trailing dots trimmed,
  reserved device names like `con` prefixed, length capped) and appends a
  short hash of the original name whenever sanitization changed it, so two
  distinct case names that sanitize alike (`a/b` and `a_b`) cannot silently
  overwrite each other's files in a multi case export. The gridfm dataset
  writer routes its output directory through the same sanitizer.
- A `DistNetwork` arriving without reader caps (the model JSON C entry point
  deserializes one unchecked) can no longer force quadratic allocation out of
  linear-size input: the BMOPF writer caps the dense zero fill for an absent
  linecode/shunt matrix and the transformer `x_sc` pair expansion at 64
  conductors/windings, with a warning.
- A `Network` JSON bus id near `usize::MAX` is rejected when 3-winding
  transformers are present, closing an integer overflow in the synthetic star
  bus allocation that could alias an existing bus. An oversized piecewise
  cost `ncost` clamps instead of overflowing during normalization and Surge
  export.
- The Python `mcp` extra pins the SDK below 2.0, which removed the
  `mcp.server.fastmcp` module the server imports.
- OpenDSS `like=` splicing is capped per object. A self-referencing or
  mutually-referencing chain (`Edit Load.a like=a` repeated) otherwise doubled
  an object's property count each edit, so a few hundred bytes could exhaust
  memory; the splice is now refused with a warning past the cap.
- The PMD writer no longer panics on a transformer with no windings, reachable
  from a PMD or BMOPF document with the winding array absent. The emergency
  rating default derives from the first winding only when one exists.
- A PSS/E transformer `COD` field of an extreme magnitude (which saturates to
  `i64::MIN`) no longer overflows when the control mode is decoded; it reads as
  a fixed ratio.
- The PowerWorld `.aux` reader routes a bus's own `BusNum`/`Number` through the
  same validation as every bus reference, so a fractional or out-of-range value
  is a read error instead of a silently truncated or saturated id.
- A GOC3 bus uid of `bus_<usize::MAX>` no longer overflows when its suffix is
  mapped to a bus id; it falls back to the 1-based document position.
- The MCP server's allowed-roots write check follows a symbolic link in the
  output filename before deciding containment. A dangling link named as the
  output file, sitting inside an allowed root but pointing outside it, could
  otherwise pass the check while the write escaped the sandbox.
- Lifting a GOC3 time series into a package operating-point series binds the
  declared `time_periods` to the `interval_duration` array length (the same
  equality the SCOPF loader enforces). An oversized `time_periods` that does
  not match the data no longer drives an unbounded per-period allocation; the
  series is refused with a diagnostic and the package stays static.
- The PMD writer caps the conductor count it expands into square matrices. A
  switch or voltage source terminal map is a linear model array, and a 35 KB
  case file naming thousands of terminals drove a 360 MB document and 1.5 GB
  of resident memory; the matrices now emit at 64 conductors with a warning
  while the terminal list itself stays faithful. Reachable from any
  distribution case file, not only the unchecked C entry point.
- The dist graph builder caps the transformer winding count feeding its pair
  expansion, so a `DistNetwork` deserialized without reader caps cannot turn a
  linear winding array into a quadratic edge list.
- A degenerate model matrix (rows shorter than the row count) reads as zero in
  the PMD writer instead of panicking on an out of range index, matching the
  DSS writer.
- `sanitize_stem` hashes a name that already carries the disambiguating suffix
  shape, so the suffixed and unsuffixed name spaces stay disjoint: a case
  cannot be named to impersonate another case's disambiguated stem, which took
  no search to construct because the suffix derives from a published hash. The
  suffix widens to 64 bits, and the DC OPF bundle writer routes its output
  directory through the same sanitizer instead of a weaker local copy.
- The CLI refuses a conversion sidecar whose path is absolute or climbs out of
  the output directory, closing the join before a writer can reach it.
- Fuzz harnesses cover the distribution family (`dss`, `pmd_json`). Both parse
  and then write the network back, since a reader cap that does not hold shows
  up in the consumer that sizes an allocation from it.

## 0.7.2

- CLI case discovery is recursive and covers every supported format (#260):
  `powerio batch` and the TUI walk the input directory for `.m`, `.raw`,
  `.aux`, `.epc`, `.pwb`, `.json`, and `.dss` files, matched case
  insensitively, pruning hidden directories and the output directory. A file
  that fails to load during a scan is skipped with a warning instead of
  aborting the run, and the no-cases error names the supported extensions.
  Distribution cases (`.dss`, BMOPF/PMD JSON) parse to the multiconductor
  model and go through the explicit `lower_multiconductor_to_balanced` pass,
  whose approximations and dropped fields surface as warnings.
- A leading UTF-8 byte order mark no longer defeats the JSON classifier or
  any text reader. `classify_json_text`, the transmission read funnel, the
  distribution parsers (including `.dss` and redirected files), the PMD/BMOPF
  JSON split, `Network::from_json`, and `Package::from_json` all strip it,
  and the parse warnings itemize the removal (a same-format echo returns the
  text without the mark).
- `parse_str_with_name`: `parse_str` plus the name hint role the file stem
  plays in `parse_file`. The CLI now reads and classifies a `.json` case
  once and hands the text straight to the typed parser; a batch scan
  previously read each `.json` twice and DOM-parsed it three times.
- A nameless distribution case loaded by the CLI takes its file stem as the
  network name, so batch exports no longer collide on the lowering's
  `lowered-multiconductor` fallback.
- JSON reader hardening from a review pass over the family:
  - PowerModels: a status field written as a JSON boolean (`"br_status":
    false`) reads out of service instead of in service; `baseMVA` must be
    finite and positive; gencost rows padded to the MATPOWER matrix width are
    trimmed to the declared `ncost` before the per-unit unscale; an
    out-of-range cost model number passes through unscaled instead of
    wrapping into the piecewise/polynomial rescale.
  - pandapower: a trafo `sn_mva` of zero or below falls back to the system
    base instead of dividing the impedance by zero; string cells can no
    longer smuggle `"inf"`/`"nan"` into numeric columns.
  - egret: a polynomial cost exponent key is bounded, so a few bytes of JSON
    can no longer demand an arbitrarily large allocation or index out of
    bounds.
  - GOC3: a duplicate `simple_dispatchable_device` uid is rejected instead of
    silently taking another device's time series bounds and cost.
  - Surge: a float bus reference too large for an index is rejected like the
    equivalent integer instead of saturating to `usize::MAX`.
  - BMOPF: matrix key indices and winding counts are bounded (a crafted
    document could previously demand gigabytes or quadratic work), a missing
    line `length` warns instead of propagating NaN silently, and the `meta`
    block is kept in extras instead of dropped.
  - PMD: a `data_model` other than ENGINEERING (the index based MATHEMATICAL
    model) is rejected instead of being misread as ENGINEERING.
  - `.pio.json`: a semver build tag containing a hyphen (`1.0.0+build-x`) no
    longer fails the schema version check.

## 0.7.1

- The SCOPF serialization conversion is structural (#252): every serialized
  struct classifies its fields (index, renamed, value) through an exhaustive
  destructure, so a new field fails to compile until classified and a value
  field reusing an index name is never renumbered. Serialized output is unchanged.
- GOC3 parses once per read (#250): the reader hands its parsed document
  forward as `Parsed::document`, and the package boundary derives the
  operating point series from it instead of reparsing the retained text.
- `DcOpfInstance` carries the constant cost term `c0` (generator and nodal
  data), and the DC OPF bundle writes `c0.mtx`/`c0_gen.mtx` (bundle schema
  0.3.0).
- Balanced formats harvest and emit coordinates (#183): PowerWorld aux
  `Latitude:1`/`Longitude:1`, pandapower bus `geo` Point strings, PyPSA
  `buses.csv` x/y, each in both directions. Writers with no geometry concept
  warn that locations were dropped.
- The standalone geographic document (#184): `GeoLayer`/`ElementKey` with
  tolerant reads (headerless buscoords CSV, aliased CSV/JSON records, GeoJSON)
  and canonical GeoJSON writes (`.geo.json`, the `powerio_geo` foreign
  member); `DisplayFormat::GeoJson`/`DisplayData::Geo`;
  `Network::geo_layer()`/`apply_geo_layer()` with multiconductor equivalents
  in `powerio-pkg`; `Branch.route`/`DistLine.route` polyline routing (payload
  schemas 1.2.0); `.pwd` promotion (`geo_layer_from_pwd`,
  `apply_substation_points`, `pwd_mercator_to_lonlat`); and
  `powerio geo extract | apply | convert` in the CLI.
- C ABI and Python bindings for the new surfaces (#249, #185), all additive
  (`PIO_ABI_VERSION` stays 4): `pio_acopf_from_network` / `pio_acopf_to_json`
  / `pio_acopf_instance_free`, `pio_geo_parse` / `pio_geo_extract` /
  `pio_geo_apply`, and `pio_dist_geo_extract` / `pio_dist_geo_apply`. Python
  gains `parse_geo`, `Network.geo_layer()/apply_geo_layer()/acopf_instance()`,
  and the distribution equivalents.
- DeepMind OPFData reader (#258): `SourceFormat::DeepMindOpfDataJson` reads
  one raw OPFData JSON document as a solved snapshot, echoes the same format
  byte for byte, and converts through the standard surface (CLI, C ABI,
  Python).

## 0.7.0

- Add `powerio-prob` for complete numerical problem instances (#238). Its
  default build is matrix free; the `matrix` feature adds sparse projections,
  DC OPF bundle output.
- Move DC OPF instance types and bundle output out of `powerio-matrix`.
- Keep solver formulations and KKT operators outside `powerio-prob`.
- Demote `powerio-json` from the public case format surface (#229). It leaves
  the CLI format help and the generated format tables; `pio_parse_str(...,
  "powerio-json", ...)` and `pio_to_format(..., "powerio-json", ...)` keep
  working as ABI v4 compatibility aliases, and `pio_to_json` / `pio_from_json`
  are the documented balanced model JSON API.
- `NetworkPackage::from_balanced` is format neutral. Source adapters, such as
  GOC3 operating point extraction, run only for parsed reader input through
  `from_parsed_balanced`.
- Building a SCOPF instance from text requires an explicit source format.
- Add AC OPF problem instances (#248): `powerio-prob` gains `AcOpfInstance`
  and `build_ac_opf_instance`, carrying pi model branch data with separate tap
  and shift, per terminal charging, bus shunts, active and reactive demand,
  voltage bands, generator PQ bounds, and quadratic cost including the
  constant term (`GenCost::quadratic_with_constant`). Relaxations such as SOC
  forms consume the same instance. Matrix free; C ABI and Python exposure is
  #249.
- `powerio-prob` first publish review fixes: reserve membership sets now
  assign zone indices from the same document order as the reserve rows
  (sorted order previously crossed `n_p`/`n_q` between the two tables and
  diverged from `src/goc3.jl` past nine zones); a GOC3 branch with
  `r = x = 0` is rejected by name instead of writing NaN into the serialized
  rows; a missing `device_type` defaults to `producer`, the balanced
  reader's rule; the AC instance folds self-loop branch admittance into
  the bus shunt vectors, matching `build_ybus`; both instance builders
  reject a non-positive base MVA before scaling; the DC OPF bundle
  directory name stays confined to the output directory, and the bundle
  manifest reports the powerio core version (`powerio::VERSION`, new).
  SCOPF row structs and `DcOpfOutputs` are `#[non_exhaustive]`.
- DSS reader: `linecode=` now sets a line's conductor count the way the
  engine's FetchLineCode does, the later of `phases=`/`linecode=` winning.
  A 4-wire line without an explicit `phases=` keeps its neutral instead of
  truncating the terminal map to 3 against a 4x4 linecode
  (frederikgeth/BMOPFTools.jl#332).

## 0.6.3

- Arrow matrix axes (#234): the C ABI Arrow export gains a table catalog and
  dense matrix axis maps. `pio_to_arrow` exposes `matrix_bus` and
  `matrix_branch` axis tables alongside the `ybus`, `incidence`, `bprime`, and
  `bdoubleprime` COO tables, which carry `powerio.row_axis` / `powerio.col_axis`
  schema metadata so a consumer maps dense matrix rows and incidence columns
  back to source bus and branch rows. Matrix rows are labeled with the
  `matrix_bus` axis, which stays correct when 3-winding transformer star-point
  lowering expands the bus set past the handle bus order.
- FDPF matrices (#234): `bprime` / `bdoubleprime` follow MATPOWER `makeB`
  semantics, with self-loop handling and asymmetric Matrix Market writes pinned
  by Rust, C ABI, and Python coverage.
- Summary JSON (#234): the C ABI exposes balanced (`pio_summary_json`) and
  distribution summary JSON, so a binding can render network summaries without
  materializing the full model payload.
- Matrix Arrow export (#234): the numeric matrix export path fills Julia-owned
  buffers directly for the copy-free fast path.

## 0.6.2

- Normalization (#210): angle bound clamping now keeps every repaired branch
  interval ordered. One sided intervals wholly outside the supported window are
  widened to the configured pad instead of producing `angmin > angmax`; Rust,
  C ABI, and Python normalize option coverage pin the behavior.
- Binding coverage (#185): the already shipped study block and distribution
  graph projection now have C ABI and Python accessors. The remaining geo
  binding symbols stay in the v0.6.3 follow through.
- BMOPF diagnostics (#219): distribution conversions now carry structured
  diagnostics alongside warning strings, and transformer export losses expose
  stable `EMIT.BMOPF.*` codes for downstream tests and capability checks.
- BMOPF transformer fidelity (#214, #215, #216, #217): OpenDSS fixed
  transformer taps, center tap convention fields, delta_wye leakage referral,
  and n_winding `delta_roll` now export directly in BMOPF form with regression
  coverage against schema valid output and unaffected fixture byte identity.
- BMOPF source fidelity (#218): per phase OpenDSS voltage sources on the same
  bus merge into one BMOPF `voltage_source` when their phase angles are
  coherent; ambiguous, bounded, priced, or conflicting source banks stay split
  with warnings.
- Distribution capabilities (#213): the C ABI `dist` feature exposes
  `pio_dist_capabilities_json`, reporting the six BMOPF fidelity flags that
  PowerIO.jl and downstream tools can probe at runtime.
- Geographic fields (#180): balanced and distribution models now share typed
  `GeoMeta` / `Location` JSON shapes. `Network.geo`, `Bus.location`,
  `DistNetwork.geo`, and `DistBus.location` are optional and omitted when
  absent. OpenDSS Buscoords and BMOPF longitude/latitude sideloads promote into
  typed bus locations; OpenDSS writes a Buscoords sidecar when locations are
  present, while BMOPF longitude/latitude output remains opt in and only emits
  declared geographic coordinates.
- `.pio.json` model JSON: the balanced and multiconductor payload schema
  versions move from `1.0.0` to `1.1.0` for the additive geographic fields.
  The package metadata schema, C ABI version, and Python package surface stay
  in the 0.6 compatibility band.
- JSON strategy: `.pio.json` docs now state that it is PowerIO's compiled
  artifact, not a case format; payload schemas are for validating model JSON
  inside `.pio.json` documents; `powerio-json` remains supported, is deprecated
  for CLI file handoffs, and is no longer shown in the PR conversion matrix.

## 0.6.1

- CI: added wasm32 coverage for the core Rust crates (#186), external BMOPF
  JSON Schema validation for emitted distribution documents (#192), and
  generated `.pio.json` / model JSON schema drift checks (#178).
- Distribution fidelity (#197): OpenDSS and BMOPF writers preserve transformer
  winding voltage bases, no load admittance, tap settings, neutral impedances,
  and multi winding transformer structure. Roundtripped OpenDSS decks now run
  through a solve oracle that checks voltage agreement, load voltage model
  behavior, and neutral return handling.
- Distribution DER mapping (#197): typed IBR and control profile data now round
  trips through OpenDSS `PVSystem` / `Generator` / `InvControl` and BMOPF
  `ibr` / `control_profile` records, with warnings for unsupported control
  details.
- `.pio.json` documents (#181, #193): added the study block for replayable
  balanced model edits, materialization helpers, deterministic uid stamping,
  and balanced reader warnings as structured `.pio.json` diagnostics.
- Normalization (#188): added an opt-in angle bound clamp pass with Rust, C ABI,
  and Python entry points; existing normalization behavior is unchanged.
- Distribution graph projection (#182): added a bus and terminal graph view for
  `DistNetwork`, including transformers, open switches, and terminal metadata.
- Matrix bindings (#190): added Arrow C ABI matrix exports as COO triplet tables
  for Ybus, incidence, MATPOWER Bp, and MATPOWER Bpp, with C and Python golden
  coverage.
- Sensitivities (#8): added sparse and iterative PTDF/LODF export paths with
  drop tolerance metadata, while retaining the dense path as the small case
  oracle.
- Documentation (#191): standardized released docs, READMEs, and crate metadata
  around `.pio.json` document, model JSON, and metadata terminology.
  `powerio-py` continues to inherit the workspace version; no separate Python
  version bump is needed.

## 0.6.0

- Breaking (#175): `ElementRef.row` is `Option<usize>`, the honest form of the
  0.5.1 serialized semantics. `None` addresses by identity alone (refs built
  with `by_source_uid`); the private presence shim (`wire_row()`) is gone, and
  `row` itself says whether the serialized document carried one. The
  `.pio.json` format is unchanged. The other break collected in #175,
  keyed-object addressing for
  multiconductor operating point updates, needs design and moves to the 1.0
  window (#196).
- C ABI: the package payload extraction inverses land as additive symbols (no
  ABI version change; probe the symbols like the other feature surfaces):
  `pio_package_to_balanced_network` and `pio_package_to_multiconductor_network`
  materialize an owned network handle from a parsed `.pio.json` package handle,
  the inverses of the `pio_package_from_*` constructors. A handle built from a
  payload retains no source text, so a same-format write is a fresh
  serialization rather than a byte-exact echo; the multiconductor payload's
  parse warnings ride along.
- C ABI: `pio_to_json` / `pio_from_json` are the function form of the balanced
  model JSON (byte identical to the `powerio-json` writer); the format token
  remains as a compatibility alias for file based workflows. This is the
  additive half of #194; retiring the token waits for 1.0.
- C ABI: `pio_dist_to_json` / `pio_dist_from_json` serialize a distribution
  handle to its model JSON and back in one call each: the same object a
  `.pio.json` document carries under `model.multiconductor_network`, without
  the surrounding document. Bindings materialize element tables with this
  instead of building a throwaway package; it is not a case format (the
  converter, CLI, and inference do not know it), so BMOPF JSON remains the
  distribution JSON exchanged with other tools.
- C ABI: `pio_classify_str` classifies in-memory JSON by the same top level
  markers the transmission parser's `.json` sniffing uses, and recognizes
  `.pio.json` documents: `transmission:<format>`, `distribution:<format>`,
  `package`, `ambiguous`, or `unknown`, size-then-fill. Bindings can route a
  bare `.json` before choosing a parser instead of matching error text.
- The JSON classifier reports a `.pio.json` document as its own outcome
  (`routing::JsonClass`), so every consumer handles it: the CLI, the Python
  readers, and the Python `classify_json_text` now name the package surface
  for a document instead of a generic cannot-infer error (or, for the Python
  string reader, a MATPOWER syntax error). Document detection requires
  `model_kind` to be `balanced` or `multiconductor`, so a case document
  carrying those key names with other values still classifies as a case, and
  classification parses the document once.
- Directed errors at the transmission boundary: a `.dss` path, a distribution
  `from` token (`dss`/`pmd`/`bmopf`), and a `.pio.json` document handed to the
  balanced parser now name the surface that reads them instead of a generic
  unknown-format message.

## 0.5.1

- `.pio.json` payload schema declared (#173): new optional document fields
  `payload_schema` and `payload_schema_version` name and version the IR payload
  schema id per model kind (`pio-payload-balanced/1`,
  `pio-payload-multiconductor/1`, both `1.0.0`), independent of the document
  `schema_version` (now `0.1.1`). A reader rejects a foreign payload major;
  packages without the fields (0.5.0 and earlier) read unchanged. The JSON
  shape of `model` is untouched.
- Payload row identity: balanced IR elements gained `uid: Option<String>`
  (serde additive). The GOC3 parser keeps source uids on buses, devices,
  branches, and dc lines; package construction synthesizes `{table}:{row}` uids
  for the rest, so every powerio built payload row has a stable identity.
- Operating point updates resolve by identity: `ElementRef.source_uid` is
  authoritative when the payload table carries uids — a present `row` must
  agree with the resolved row, unknown or duplicated identities are rejected
  (at materialization and by `pio_package_validate` via the
  `VALIDATE.PACKAGE.OPERATING_IDENTITY` pass), and `row` may be omitted on the
  document (`ElementRef::by_source_uid`). Tables without uids keep the pre-0.5.1
  row-only semantics, so existing packages materialize as before. Provenance
  cleanup paths now come from the resolved row, not the serialized row.
- Python: network table dicts expose `uid`; unknown identities raise
  `ValueError` from `Package.materialize_operating_point`. C ABI: no signature
  changes; materialization reports identity failures through `errbuf`.
- `powerio-pkg`: `ElementRef.row` is meaningful only when
  `ElementRef::wire_row()` is `Some`; refs built by `by_source_uid` serialize
  without `row`.

## 0.5.0

- `powerio-pkg`: `NetworkPackage` is the one package type name (`CompilerPackage`
  is gone); the Julia binding already leads with `NetworkPackage`. The `.pio.json`
  format is unchanged.
- Python API: the seven module level `package_*` functions are replaced by the
  `powerio.Package` handle class, which parses the document once and exposes
  `model_kind`, `operating_points()`, `materialize_operating_point()`,
  `as_balanced()`/`as_multiconductor()`, `validate()`, `validation()`,
  `diagnostics()`, and the multiconductor to balanced preflight and lowering.
- `.pio.json` operating points: the per point `label` and `duration_hours` fields
  are gone; `time_axis.labels` and `time_axis.duration_hours` (indexed by
  `points[].index`) are the one source of truth. Readers ignore the old fields.
- Transmission formats: added GOC3 JSON input and Surge JSON read and write paths.
  GOC3 packages lift source time series into `.pio.json` `operating_points`,
  and package APIs can materialize one point into a static package.
- GOC3 reader fixes: branches with `additional_shunt` keep the line charging
  (`b/2` per terminal added to the extra shunts, per the GO Challenge 3
  formulation); `ta_lb`/`ta_ub` map to an `ActiveFlow` transformer control
  range instead of fabricating `angmin`/`angmax` bus angle limits; producers
  and consumers honor `initial_status.on_status` like every other record type;
  object form section keys sort under a total order (mixed numeric and non
  numeric keys no longer risk a sort panic).
- `powerio-pkg`: GOC3 operating point extraction now consumes the parser's own
  document walking (`device_rows`, `section`, `cost_at` shared through a
  bridge), so update row indices match the payload by construction, including
  devices without a `uid`. A failed extraction attaches a
  `READ.GOC3.OPERATING_POINTS_DROPPED` diagnostic instead of silently
  producing a static only package. Materialized packages clear `package_id`
  (the parent id lives in `origin.parent_package_id`).
- PSS/E `.raw`: revision aware record layouts for v34/v35 transformer winding
  lines (twelve ratings, `NODE`), v35 generator records (`NREG`, `BASLOD`),
  and v35 switched shunts (`NREG`, per block status triples), on both read and
  write; the 2W/3W transformer split accepts float form `K` fields. The
  `case14_v34.raw`/`case14_v35.raw` fixtures are regenerated in the genuine
  layouts.
- PSLF `.epc` writer: parallel loads and shunts on one bus get distinct ids
  (`extras["id"]` preferred, positional fallback); the reader captures load,
  shunt, and SVD ids into `extras["id"]` so they survive cross format writes.
- PowerWorld `.pwb`: the table location search runs under a work budget, so a
  crafted file fails with a read error instead of pinning a core for hours.
- Surge JSON writer warns when named branch rating sets are dropped, like every
  other lossy writer.
- Writing a read only format (`goc3-json`) returns the new
  `Error::WriteUnsupported` instead of a misleading `UnknownFormat`.
- C ABI: the panic guard now covers index construction in the parse entry
  points; `pio_package_validate` documents its exclusive access requirement
  (the one non `const` entry point) and the header preamble scopes the
  concurrent read guarantee accordingly; `PioDistNetwork` gains the same
  compile time `Send + Sync` assertion as the other handles.
- `SourceFormat::name()` is the one source format name mapping; the package,
  CLI, and Python copies are gone.

## 0.4.0

- `powerio-pkg`: `.pio.json` reads now enforce the document version rule:
  same major `schema_version` values load, while incompatible major versions
  fail before payload use. The mdBook schema page documents the rule.
- `powerio-pkg`: balanced package output now emits source maps for stable bus,
  load, shunt, branch, and generator fields; validation diagnostics attach the
  matching source reference where a map exists. Format folded fields use
  mapping kinds such as `split`, and defaulted fields are not marked as exact
  source fields.
- Converter tests now compare stable per element values across writable legacy
  formats, not only counts and totals. PSLF export now warns when transformer
  charging admittance is dropped.
- `powerio-dist` BMOPF: OpenDSS fixed P/Q generators now emit as BMOPF
  `generator.*` entries with pinned P/Q bounds instead of negative `load.*`
  entries. The old negative load warning is gone; generators without source
  costs keep the existing cost 0 warning.
- Python API: removed the one release `powerio.Case` and
  `powerio.dist.DistCase` compatibility aliases. Use `powerio.Network` /
  `powerio.BalancedNetwork` and `powerio.dist.MulticonductorNetwork` /
  `powerio.dist.DistNetwork`.
- No C ABI rename in this migration slice: `PIO_ABI_VERSION` stays 4 and
  `PIO_DIST_ABI_VERSION` stays 1.

## 0.3.3

- MCP server: **unified the advertised tool surface** to semantic verbs:
  `convert`, `save`, `summary`, `parse`, `normalize`, `matrix`, and `display`.
  The tools route transmission cases, distribution cases, PyPSA CSV folders, and
  gridfm datasets by format. Distribution `parse` returns canonical `bmopf-json`
  as its serial transport; transmission `parse` returns `powerio-json`.
  `summary` now has one canonical JSON schema across MCP and the CLI's new
  `powerio summary` command. Gridfm is a format behind `parse`/`save`, not its
  own MCP tool. PowerWorld `.pwd` display files parse through `display`, leaving
  room for a future open display format without renaming the tool. Older case,
  matrix, and PyPSA helper names stay as direct Python compatibility callables
  for one release, but they are no longer advertised as MCP tools.
- Python API: restored the undocumented `powerio.Case = Network` alias for one
  release, but left it out of `__all__` and docs; remove it in 0.4.0. The
  **experimental** distribution surface now uses `powerio.dist.DistNetwork` as
  the primary name to match the native `DistNetwork` hub type, while the
  exported `powerio.dist.DistCase = DistNetwork` alias stays for one release.
  `powerio.dist` is gated on the draft BMOPF schema (`PIO_DIST_ABI_VERSION` = 1)
  and not yet under the stability guarantee.
- No C ABI change: `PIO_ABI_VERSION` stays 4 and `PIO_DIST_ABI_VERSION` stays 1,
  and the matrix builders are unchanged. The native extension's internal pyclass
  names changed (`PyCase → PyNetwork`, `_DistCase → _DistNetwork`) so `repr()`
  now renders the public `Network(...)` / `DistNetwork(...)` form directly; a
  rebuilt wheel is required.

## 0.3.2

- `powerio-dist` OpenDSS: grounding reactors written from a bus terminal to the
  same bus's node 0 now type as shunts in BMOPF instead of staying untyped.
  Impedance form reactors use the equivalent admittance matrix, so neutral
  grounding resistors survive DSS to BMOPF conversion.
- `powerio-dist` OpenDSS: three phase and single phase line to line delta
  capacitor and reactor banks now type as shunt admittance matrices, including
  off diagonal branch terms, instead of being dropped as untyped objects. Two
  phase open delta banks stay untyped with a warning.
- DSS writing now regenerates conductance bearing shunts as grounding reactors
  and preserves delta shunts as `conn=delta` where the typed model identifies
  them. The PMD shunt writer labels delta banks `DELTA` instead of `WYE`.
- Shunt conversion hardening: a `kv` that squares to zero, a non-finite stashed
  token, and a reactor `r`/`x` that fails to evaluate no longer leak infinities,
  literal `NaN`/`inf`, or a silent zero into the output; each keeps the object
  untyped or drops it with a warning. The BMOPF writer no longer warns that a
  delta shunt's `conn` marker was dropped.
- No core or distribution C ABI break; `PIO_ABI_VERSION` stays 4 and
  `PIO_DIST_ABI_VERSION` stays 1.

## 0.3.1

- Parser warnings: PSS/E and PowerWorld `.aux` parse warnings now surface
  through `Parsed::warnings` and the C ABI's `pio_warnings` path instead of
  living only in docs or writer warnings.
- PSS/E: hardened record tokenization and continuation handling. Slash
  characters inside quoted fields are no longer treated as comments; incomplete
  transformer and two-terminal DC continuation records now error clearly instead
  of consuming section terminators; transformer records with non-unit `CW`/`CZ`
  now warn that impedance and turns values were read without conversion.
- PSS/E: load ZIP components and v34/v35 load tail fields are retained in extras
  and replayed on write. If typed load `p/q` no longer match retained
  `PL/QL/IP/IQ/YP/YQ`, the writer emits typed constant power and reports the
  stale extras instead of replaying wrong source components.
- PSS/E: quoted IDs, names, and HVDC names are sanitized before duplicate ID
  allocation, so collisions created by replacing quotes or `/` are handled
  deterministically and reported in conversion warnings.
- Normalization: generator cost per-unit scaling now dispatches through explicit
  cost models, and slack bus selection ignores `NaN` generator `pmax` values
  when choosing among candidate reference buses.
- PSLF and PowerWorld AUX tokenization: quoted `/` and `//` text is kept as data
  rather than treated as continuation or comments. PowerWorld `.aux` now reports
  unmodeled `DATA` blocks as parse warnings while retaining source text for
  same-format writeback.
- `powerio-dist` OpenDSS: quoted comment markers are preserved in lexer values,
  indented block comments are skipped, capacitor and reactor kvar shunts share
  validation, reactors with kvar/kv map to typed shunts with negative
  susceptance, and invalid shunt forms stay untyped with explicit warnings.
- `powerio-dist` BMOPF: fixed OpenDSS generators with fixed P/Q setpoints now
  encode as negative BMOPF loads with warnings. The vendored draft schema was
  refreshed for multi-digit matrix keys, corrected `$id`, and nonnegative
  switch `i_max`, so 10-conductor linecode output validates without the old
  schema warning.
- C distribution ABI v1 (`PIO_DIST_ABI_VERSION` 1): direct `pio_dist_*` callers
  get a separate version check; the supported one-shot conversion order is
  `(input, from, to, ...)`.
- C ABI tests now reject the old target-before-source conversion order for both
  `pio_convert_*` and `pio_dist_convert_*`, including the compiled C smoke test
  against `powerio.h`.
- C ABI hardening: unit tests pin every public `PIO_*` macro, opaque typedef,
  and `pio_*` prototype in `powerio.h`; Cargo now checks Rust source/header
  symbol parity; CI builds the no-default core ABI plus the release
  `arrow,gridfm,dist` feature smoke test and C++ header/link sanity checks.
- No core C ABI break; `PIO_ABI_VERSION` stays 4. No existing Rust or Python
  API was removed or reordered.

## 0.3.0

- Distribution systems: new `powerio-dist` crate for multi conductor unbalanced
  networks. Reads OpenDSS and the PowerModelsDistribution engineering JSON, and
  reads/writes the IEEE BMOPF Taskforce JSON (schema v0.0.1). First crates.io
  release of `powerio-dist`.
- PSS/E: read and write support for v34 and v35 alongside v33.
- GE PSLF: an `.epc` writer, with better interoperability between PSLF and PSS/E.
- Transformers with three or more windings.
- C ABI v4 (`PIO_ABI_VERSION` 4): a smaller canonical surface designed so future
  changes stay additive. Breaking ABI change in this release.
- Memory safety hardening across the readers.

## 0.2.4

- PSLF `.epc`: read support for GE PSLF power flow cases, including `.epc`
  extension inference and `pslf` / `epc` input aliases. The reader is read only
  and keeps source text plus warnings for sections outside `Network`.
- PowerWorld `.pwb`: expanded binary reader coverage across older and newer
  header constants, with stricter record probes, companion format parity checks,
  and clearer rejection of unsupported vintages.
- PowerWorld `.pwd`: display parsing keeps the separate display API path and
  retains the malformed input invariant: corrupt or truncated display files
  return a structured error or a parsed display, not a panic.
- No C ABI break; `PIO_ABI_VERSION` stays 3.

## 0.2.3

- Normalization: `Network::to_normalized` preserves source bus ids instead of
  renumbering surviving buses to dense 1-based ids. Dense row mapping remains
  available through `IndexedNetwork` and the C ABI table order.

## 0.2.2

- Display API: `parse_display_file` / `parse_display_bytes` read display
  artifacts separately from network cases. PowerWorld `.pwd` returns
  `DisplayData::PowerWorld(PwdDisplay)` in Rust and
  `DisplayData("powerworld", PwdDisplay(...))` in Python. `parse_file`
  remains Network only and points `.pwd` callers at the display API.
- PowerWorld AUX: name keyed complete case exports can resolve
  `BusName_NomVolt` labels for loads, shunts, generators, and branches.
- PSS/E: the reader accepts comment headers, system wide records before
  `BEGIN BUS DATA`, and v34 named branch records without misclassifying
  long v33 branch rows.
- MCP: add dedicated tools for PyPSA CSV folders and gridfm Parquet datasets.
- DC sensitivities: PTDF/LODF fall back to dense Gaussian elimination for
  invertible indefinite grounded Laplacians.

## 0.2.1

Hardening fixes only; no API or ABI change (`PIO_ABI_VERSION` stays 3).

- MATPOWER: a crafted `gencost` NCOST (e.g. `1e20`) overflowed the row
  width arithmetic and panicked on every build profile, a denial of
  service on untrusted input through the Rust API and the CLI. The width
  now saturates and the row is rejected as a `ShortRow` parse error.
  Found by malformed input fuzzing.
- C ABI: error and warning messages were clipped at a raw byte count,
  which could split a multibyte UTF-8 character and hand the caller an
  invalid string. Truncation now lands on a character boundary.
- PowerWorld `.pwd`: the reader's byte accessors return `Option` instead
  of indexing, so an out of range offset from a corrupt file rejects the
  record instead of panicking. A corruption sweep test pins the
  invariant; the differential oracle tests pass unchanged.
- `powerio.h`: a doc comment contained a literal `*/` that terminated
  the generated block comment, so compiling with `-DPIO_GRIDFM` against
  the shipped 0.2.0 header failed with `unknown type name 'raw'`.

## 0.2.0

- PowerWorld `.pwb` binary reader (#95, #102, #105): read only, covering
  June 2016 through 2022 era exports under header constants 425, 483, 508,
  537, 550, and 551, parity tested against same vintage `.aux`/`.RAW`/`.m`
  siblings up to the 6717 bus Texas7k. Unsupported writer vintages are
  rejected with the format constant named.
- pandapower JSON converter (#106): read and write `pandapowerNet` JSON.
  Written trafo parameters reproduce the source Y_bus exactly through
  pandapower 3.x's transformer model, ZIP load columns go out in both the
  <= 3.1 and >= 3.2 namings, and CI validates the converter against
  pandapower itself over the vendored fixtures.
- PyPSA CSV folder converter (#106): read and write the static network
  CSV folder, CI validated against PyPSA over the vendored fixtures.
  Folders parse through `parse_file(..., "pypsa-csv")`, auto-detected for
  a directory holding `network.csv`; the CLI takes `--from pypsa-csv` and
  `--to pypsa-csv -o <dir>`.
- Read fidelity channel (#106): `parse_file`/`parse_str` return
  `Parsed { network, warnings }`, so what a reader cannot carry is
  itemized instead of dropped silently. Python exposes
  `Network.read_warnings` and the MCP tools report it; the C ABI gains
  `pio_parse_warnings` and `pio_write_pypsa_csv_folder` (additive, ABI
  version stays 3).
- PowerWorld `.pwd` display reader (#102): substation diagram coordinates,
  matched 1-1 against the aux substations on every probed save with a same
  vintage aux (the v19 resave matches 1248/1250 against the published
  case, a vintage skew).
- Full `.aux` fidelity (#95): all three field naming generations through
  Simulator 21+, validated against the vendored ACTIVSg200 set.
- The PowerWorld guide records the decode evidence, mapping notes, and the
  coverage matrix the corpus tests assert.

## 0.1.1

- File extension detection is case-insensitive (#97, #101): `parse_file`
  accepts `.RAW`/`.M`/`.JSON`/`.AUX` and any mixed case alongside the
  lowercase forms, and the CLI batch discovery and TUI file browser find
  such files too. Reported by @jd-foster.
- MCP server error hardening (#93): an unreadable input file surfaces as
  the documented ValueError shape instead of a raw `PermissionError`, with
  defensive guards on the JSON load and matrix dispatch paths.

## 0.1.0

- gridfm read path (#70): `read_gridfm_dataset` / `read_gridfm_scenarios` /
  `gridfm_base_case` in `powerio-matrix`, `pio_read_gridfm` /
  `pio_gridfm_scenario_ids` in the C ABI behind `--features gridfm`, and
  `powerio.read_gridfm` / `read_gridfm_scenarios` in Python. Release tarballs
  now build the C ABI with the gridfm feature, so the symbols ship to the
  Julia bindings.
- `convert_str` (#88): in-memory conversion through the hub in Rust and
  Python; the MCP server's inline conversion no longer stages temp files.
  Closes #66.
- The MCP server grows from two tools to eight (#90): parse and normalization
  helpers emit the JSON transport, the matrix helper returns nine sparse kinds
  in COO form, the dense table export returns copied tables, and the save
  helper writes converted cases to disk; conversion and summary helpers are
  unchanged.
- Docs (#92): Pages landing page with the released/development split, guide
  links, and the logo; the crate homepage points at the docs site; release
  drafts carry the CHANGELOG section instead of a bare title.

## 0.0.1

First release.

- Parsers and writers for MATPOWER `.m`, PSS/E RAW, PowerWorld AUX,
  PowerModels JSON, and egret JSON; byte-exact same-format round trips,
  maximal-fidelity conversion between formats.
- `Network`, the one canonical model, with `to_normalized` deriving a
  per-unit / radian / filtered / reindexed form.
- C ABI (`powerio-capi`, ABI version 3): parse, query, convert, JSON
  transport, and Arrow C Data Interface export behind `--features arrow`;
  cbindgen-generated header, version handshake, panic-safe boundary.
- Python bindings (`pip install powerio`) with `matrix`, `graph`, and
  `gridfm` extras, plus an MCP convert/validate server.
- `powerio-matrix`: admittance and Laplacian builders over the parsed
  tables; gridfm Parquet export behind `--features gridfm`.
- `powerio-cli`: convert and validate from the shell.

The C ABI history (versions 1 through 3) is tracked in
`powerio-capi/README.md`.
