# Contributors

## Issue-derived contributions

Thank you to the people whose reports and proposals helped shape PowerIO.
This list records specific issue-derived contributions with a verified merged
implementation. It complements Git history rather than listing every code
contributor. Acknowledgment does not imply authorship or approval of every
change in the linked pull request.

- [archiechapman](https://github.com/archiechapman) reproduced OpenDSS
  geometry-backed lines receiving factory impedance and an invented conductor
  count. [#479](https://github.com/eigenergy/powerio/issues/479) led to the
  electrical-readiness gate and parser regressions in
  [#494](https://github.com/eigenergy/powerio/pull/494) and
  [#495](https://github.com/eigenergy/powerio/pull/495).
- [BurhanAbdullah](https://github.com/BurhanAbdullah) identified the need to
  distinguish [angle references and balancing sources](https://github.com/eigenergy/powerio/issues/713).
  [#1065](https://github.com/eigenergy/powerio/pull/1065) documents that
  distinction and reports the PowerSystems projection.
- [cameronkhanpour](https://github.com/cameronkhanpour) identified Windows
  checkout conversion breaking byte-exact fixture tests
  ([#72](https://github.com/eigenergy/powerio/issues/72), fixed in
  [#73](https://github.com/eigenergy/powerio/pull/73)), and proposed and
  implemented the raw DeepMind OPFData reader
  ([#257](https://github.com/eigenergy/powerio/issues/257),
  [#258](https://github.com/eigenergy/powerio/pull/258)). The dynamic-data
  proposal in [#111](https://github.com/eigenergy/powerio/issues/111) also
  informed the separate study API in
  [#660](https://github.com/eigenergy/powerio/pull/660); that issue retains
  work beyond the merged API.
- [ferrandor](https://github.com/ferrandor) reported that a PMD ENGINEERING
  export of a stock PMD case imported with no components
  ([#646](https://github.com/eigenergy/powerio/issues/646), fixed in
  [#738](https://github.com/eigenergy/powerio/pull/738)) and proposed reading
  and writing the PowerModelsDistribution MATHEMATICAL model
  ([#645](https://github.com/eigenergy/powerio/issues/645)), implemented as
  `pmd-math-json`.
- [frederikgeth](https://github.com/frederikgeth) reported a valid
  106,038-terminal solution that PowerIO could serialize but not read back
  ([#544](https://github.com/eigenergy/powerio/issues/544), addressed in
  [#550](https://github.com/eigenergy/powerio/pull/550)), and proposed and
  contributed the initial supported SINCAL reader/writer profiles
  ([#556](https://github.com/eigenergy/powerio/issues/556), completed by
  [#568](https://github.com/eigenergy/powerio/pull/568)). Fresh SINCAL writing
  remains experimental. The [series reactor report](https://github.com/eigenergy/powerio/issues/992)
  reproduced an unstated OpenDSS current limit that constrained BMOPF
  optimizations. [#1001](https://github.com/eigenergy/powerio/pull/1001)
  preserves an absent emergency rating through that conversion. The
  [delta–delta reproducer and winding mapping](https://github.com/eigenergy/powerio/issues/993)
  led to [preserving three-phase delta–delta transformers in BMOPF](https://github.com/eigenergy/powerio/commit/9c9d9093c4f208597b505f9ae12ed99d64292da1).
  The [open-switch case](https://github.com/eigenergy/powerio/issues/991)
  led to [#1017](https://github.com/eigenergy/powerio/pull/1017).
  The [compact IR proposal](https://github.com/eigenergy/powerio/issues/1130)
  led to [#1131](https://github.com/eigenergy/powerio/pull/1131).
  The [BMOPFTools comparisons](https://github.com/eigenergy/powerio/issues/1018)
  led to fixes for [unequal winding phase counts](https://github.com/eigenergy/powerio/pull/1022),
  [center-tap limits](https://github.com/eigenergy/powerio/pull/1021) and
  [regulator leakage](https://github.com/eigenergy/powerio/pull/1020).
  The [voltage unbalance report](https://github.com/eigenergy/powerio/issues/1019)
  led to [opt-in OPF preparation](https://github.com/eigenergy/powerio/pull/1023).
  The [disabled device reproducer](https://github.com/eigenergy/powerio/issues/1066)
  led to [#1084](https://github.com/eigenergy/powerio/pull/1084).
  The same report reproduced [colliding BMOPF equipment names](https://github.com/eigenergy/powerio/issues/1069),
  corrected in [#1090](https://github.com/eigenergy/powerio/pull/1090).
  The [WebAssembly measurements](https://github.com/eigenergy/powerio/issues/1128)
  identified an unnecessary copy during IR validation. Frederik added the
  regression tests for [Michael Klamkin](https://github.com/klamike)'s fix
  in [#1129](https://github.com/eigenergy/powerio/pull/1129).
- [jd-foster](https://github.com/jd-foster) reported that the same PSS/E file
  parsed with a lowercase suffix but failed with an uppercase suffix
  ([#97](https://github.com/eigenergy/powerio/issues/97)), leading to
  case-insensitive extension detection in
  [#101](https://github.com/eigenergy/powerio/pull/101).
- [MohamedNumair](https://github.com/MohamedNumair) proposed CIM/CGMES
  coverage for both network families in
  [#237](https://github.com/eigenergy/powerio/issues/237), addressed by
  [#454](https://github.com/eigenergy/powerio/pull/454), contributed the
  distribution CIM reader and writer ported in
  [#631](https://github.com/eigenergy/powerio/pull/631), and wrote the
  MG-RAVENS JSON readers and writers for both profiles
  ([#27](https://github.com/eigenergy/powerio/issues/27)), whose commits
  this repository carries. The
  [Sienna retention review](https://github.com/eigenergy/powerio/pull/821#discussion_r4508245321)
  prompted [#824](https://github.com/eigenergy/powerio/issues/824) and
  [#1136](https://github.com/eigenergy/powerio/pull/1136).
- [qian-harvard](https://github.com/qian-harvard) reported and cross-checked
  PSS/E reader defects against actual exports in
  [#592](https://github.com/eigenergy/powerio/issues/592), then implemented
  revision-34 node-column and two-winding magnetizing-admittance corrections
  in [#593](https://github.com/eigenergy/powerio/pull/593). The wider issue
  remains open for its other findings.
- [samtalki](https://github.com/samtalki) reproduced the absolute library
  path in both macOS C archives in
  [#1117](https://github.com/eigenergy/powerio/issues/1117). The packaging
  fix and relocated client tests are in
  [#1120](https://github.com/eigenergy/powerio/pull/1120). The same
  contributor documented the SINCAL current conversion case in
  [#841](https://github.com/eigenergy/powerio/issues/841), fixed in
  [#1125](https://github.com/eigenergy/powerio/pull/1125), and the DYR
  documentation gap in [#958](https://github.com/eigenergy/powerio/issues/958),
  addressed in [#1123](https://github.com/eigenergy/powerio/pull/1123).
  The reports on [duplicate PowerSystems names](https://github.com/eigenergy/powerio/issues/1132)
  and [open transformer windings](https://github.com/eigenergy/powerio/issues/1056)
  led to [#1135](https://github.com/eigenergy/powerio/pull/1135).
  The same contributor tracked repeated work in [#1134](https://github.com/eigenergy/powerio/issues/1134)
  and Sienna retention in [#824](https://github.com/eigenergy/powerio/issues/824),
  addressed in
  [#1133](https://github.com/eigenergy/powerio/pull/1133) and
  [#1136](https://github.com/eigenergy/powerio/pull/1136).

These are selected merged contributions for each listed person, not a complete
catalog of their work. See [Contributor credit](CONTRIBUTING.md#contributor-credit)
for how to add an acknowledgment or preserve justified commit coauthorship.
