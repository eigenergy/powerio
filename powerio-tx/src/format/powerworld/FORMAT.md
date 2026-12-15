# PowerWorld format notes

Maintainer notes for the readers in this module: the aux grammar, the decode
evidence behind the `.pwb` binary layouts (no official specification exists),
and the `.pwd` display coordinates. This file is the format reference the
reader code cites. The user-facing behavior summary lives in the guide's
format fidelity chapter. Fixture provenance is in
`tests/data/powerworld/README.md`.

## The aux grammar (from the official guide)

Source: "Auxiliary File Format for Simulator 24", PowerWorld Corporation,
November 6, 2025 (powerworld.com). The grammar below is what the guide
specifies; Simulator 19+ writes either form.

Legacy header:

```text
DATA DataName(object_type, [list_of_fields], file_type_specifier, create_if_not_found)
{
value_list_1
...
}
```

- `DataName` is optional.
- `file_type_specifier`: blank, `AUXDEF`, or `DEF` mean space delimited
  values; `AUXCSV`, `CSV`, or `CSVAUX` mean comma delimited.
- `create_if_not_found`: `YES`, `NO`, or `PROMPT`; optional, default `YES`.

Concise header (Simulator 19+ default): `object_type DataName(list_of_fields)`
with no `DATA` keyword and no square brackets. Concise data is always space
delimited.

Rules shared by both forms:

- The field list may span several lines. Fields are comma separated. A `//`
  comment anywhere in a line discards the rest of the line; blank lines are
  ignored.
- A value list row may span several lines; each new object starts on its own
  line, so a row is complete when it has one value per declared field.
- Strings quote with `"` and must quote when they contain spaces or commas.
  Empty quoted strings are valid values.
- Field names carry location suffixes, `variablename:location` (`BusNum:1` is
  the second bus of a branch); `:0` may be omitted. Simulator 19 renamed most
  located fields to concise names (`LineMW:1` became `MWTo`), and both
  generations appear in exported files.
- `<SUBDATA subobject_type> ... </SUBDATA>` blocks follow the value row of
  the object they belong to, inside the `{ }` body. Their interior format is
  fixed per subobject type; some hold free text (`PWCaseHeader`), some hold
  per line records (`CTGElement`, `LimitViol`, ...).
- Values may be special references (`"@field:loc:digits:decimals"`,
  `"&Objecttype 'keys' field"`); they are strings at the grammar level.

## Gap list: the reader before this work vs ACTIVSg200.aux

Baseline measured 2026-06-10 against the vendored fixture (Simulator 20
export, legacy headers, 22 DATA blocks over 21 object types). The reader
accepted the file and produced a 200 bus Network with no warnings, and the
result was wrong everywhere it could be:

1. **Multiline field lists truncated.** The parser required the whole
   `DATA (Object, [fields])` header on one line. 14 of the 22 blocks in the
   real export wrap their field lists (Bus declares 36 fields over 6 lines,
   Gen 62 over 10, Branch 55 and 76, Load 25, Shunt 23). Only the fields on
   the header's first line were mapped; every later field silently defaulted.
   Measured damage: all 246 branches parsed with R = X = 0 (the impedance
   fields sit past line one), every bus came back PQ (BusCat unread; the
   paired MATPOWER case has 48 PV, 1 slack), vmax/vmin/area/zone all defaulted.
2. **ZIP load components unread.** The export carries no `LoadMW`; it writes
   `LoadSMW/LoadSMVR/LoadIMW/LoadIMVR/LoadZMW/LoadZMVR`. The reader looked up
   `LoadMW`, found nothing, and emitted 160 loads of 0 MW.
3. **Two Branch blocks conflated.** Lines (180 rows, 55 fields) and
   transformers (66 rows, 76 fields with tap/regulation data) are separate
   blocks; both were fed through one field mapping keyed to the writer's own
   13 field layout.
4. **16 of 21 object types dropped on the floor**: PWCaseInformation, Owner,
   Substation, Limit_Monitoring_Options_Value, LimitSet, RatingSetNameBus,
   RatingSetNameBranch, RatingSetNameInterface, Area, Zone,
   BalancingAuthority, Sim_Solution_Options_Value, PostPowerFlowActions,
   GICXFormer, Contingency, ContingencyElement. No retention, no warning.
   Contingency data (245 contingencies with 490 SUBDATA blocks) is the
   payload a transmission study cares about.
5. **SUBDATA unparsed.** `<SUBDATA>` tags inside a mapped block would have
   been read as value rows. The baseline file only carries SUBDATA in
   unmapped blocks (PWCaseInformation, Contingency), which is why the parse
   did not error.
6. **Comments unhandled.** `//` comments inside field lists or bodies were
   not stripped (the real file has them inside SUBDATA).
7. **Concise headers, CSV delimiting, DataName, create_if_not_found,
   SCRIPT sections, multiline value rows: unsupported.** None appear in the
   ACTIVSg exports, all are legal aux per the format guide.
8. **No structural fidelity.** Writing PowerWorld AUX back as AUX relied
   entirely on the retained source; rebuilding AUX from the typed model reduced
   21 object types to the writer's 5.

Counts that survived the baseline: 200 buses, 49 generators, 160 loads,
4 shunts, 246 branches (180 + 66). The paired `case_ACTIVSg200.m` carries
245 branches; reconciling the difference is part of the parity work.

## Mapping notes (established against paired exports)

- Complete case exports spread one object type over several DATA sections
  with complementary field groups (the 2016 Texas2000 export writes Bus
  twice, Gen three times, and a separate `Transformer` object for regulation
  fields). The reader merges sections by key fields: BusNum for buses,
  BusNum + device ID for loads/gens/shunts, bus pair + circuit for branches.
  `Transformer` sections only augment existing branches.
- Transformer records in Simulator 20 era exports carry impedance and tap
  under `:1` locations (`LineR:1`, `LineTap:1`); 2016 era exports use the
  bare names for everything, tap included. `LineTap` equals the MATPOWER
  tap convention (verified on all 66 ACTIVSg200 and 562 Texas2000
  transformers, every one of which stores 1.0, so the off nominal bare
  name path is pinned by a synthetic test rather than parity).
- 2022 era exports (Simulator 21+, the Hawaii40 set) write a third naming
  generation: concise headers with `Number`/`Name`/`NomkV`/`Vpu`/`Vangle`
  on buses, `ID`/`Status`/`SMW`/`SMvar` on devices,
  `BusNumFrom`/`BusNumTo`/`Circuit`/`R`/`X`/`B`/`LimitMVAA` on branches,
  and `Rxfbase`/`Tapxfbase` on the transformer section. The mapping reads
  all three generations through alias lists, and the section merge keys
  carry the same aliases so the dual Branch sections join correctly. The
  Hawaii40 pwb parity test cross validates the vocabulary: both readers
  must agree value by value for it to pass.
- Loads are ZIP components (`LoadSMW/LoadIMW/LoadZMW`, ...). The typed model
  carries the sum at nominal voltage; nonzero I/Z components are kept in
  extras under their PowerWorld field names.
- PowerWorld stores no PV/PQ type: `BusSlack` marks the reference and PV is
  derived from in-service generators with AVR enabled. The AUX reader
  preserves a disabled `GenAVRAble` separately from the configured target.
  Missing AVR values default to enabled. `BusVoltLim` is a YES/NO monitoring
  toggle, never a number; per rating set limits live in
  `BusVoltLimHigh:n`/`BusVoltLimLow:n` (empty in the ACTIVSg exports).
- Branch identity (circuit ID, device type) and substation coordinates ride
  in element extras under PowerWorld field names (`LineCircuit`,
  `BranchDeviceType`, `Latitude:1`, ...), so the aux writer reproduces them
  and writers for other file types report them as extras.
- Generator has no extras map (a deliberate performance decision), so GenID
  and additional controls such as GenRMPCT are reachable only
  through the generic layer. The regulated bus (`GenRegNum`, `RegBusNum` in
  the concise vocabulary) maps to `regulated_bus` when it differs from the
  terminal bus; absent, empty, or zero, the machine regulates its own bus.
  A regulated bus the case does not declare reads as the machine's own bus
  with a `READ.POWERWORLD.REFERENCE_DROPPED` warning. The writer states
  `GenRegNum` on every Gen row when any machine regulates a remote bus. The
  Texas7k exports state 184 remote regulators of 731 machines (511 of 1058
  in the 2030 build), ACTIVSg70k 1278; ACTIVSg200, Texas2000, and Hawaii40
  state none. Every Texas7k `.pwb` (headers 483, 508, 537, 550, 551) decodes
  the same terminal and regulated bus pairs as its aux `GenRegNum` and its
  PSS/E `IREG`.
- Aux exports print f32 noise in some fields (`BusNomVolt`
  13.800000190734863); parity compares are approximate accordingly.

## Parity findings (vendored ACTIVSg200 set)

The vendored files are different case revisions: `.aux`/`.pwb` are a June
2018 pair, `case_ACTIVSg200.m` is October 2017, `.RAW` is May 2017. Identity
and impedance data agree (impedances to 5e-6, all 66 taps exact); the 2018
revision adds one line (82-64) absent from 2017, and the solved states and
load values differ between revisions. The June 2016 ACTIVSg2000 paired export set
(fetched) was exported in one day from one case and gives full value parity:
vm/va to 1e-6/1e-4, ZIP load totals vs MATPOWER Pd/Qd to the .m print
quantum, dispatch and branch values likewise. `powerio/tests/`
`powerworld_parity.rs` asserts all of this.

## The writer's vocabulary (established against Simulator 24)

Simulator is the only reader whose interpretation of a written `.aux` matters.
Through SimAuto, PowerWorld Simulator 24 (build 2026-05-20) loaded the
0.11.12 writer's `case14` and its message log reported what it lost:

- `BusVMax`, `BusVMin`, `ShuntMW`, `ShuntMVR`, `ShuntStatus`, and
  `LineXFRatio` are not defined (`GetFieldList` confirms; `LineBMVA` and
  `LineCMVA` are not listed either, though the loader accepted them). The
  limits, the shunt values, and every transformer tap were dropped.
- A load needs `LoadSMW` and `LoadSMVR` (`LoadMW`/`LoadMVR` are the derived
  totals), a switched shunt needs `SSStatus`, `SSCMode`, and `SSNMVR`, a
  generator needs `GenAGCAble` and `GenAVRAble`, and a bus needs `AreaNum`,
  `ZoneNum`, and a nonblank `BusName`. Missing any, Simulator creates
  nothing: no load, shunt, or generator was created.
- `BusCat` is computed and ignored on input; the slack is `BusSlack`.
  `BusVoltLimHigh:1`/`BusVoltLimLow:1` are enterable only with
  `BusVoltLim` YES. `LineTap` is enterable only on a transformer, so
  `BranchDeviceType` precedes it in the row.
- The system base is `Sim_Solution_Options` `SBase`. Both the
  `Sim_Solution_Options (SBase)` block and a `Sim_Solution_Options_Value`
  row set it; the writer states the former before any Branch row.
- A branch is its two buses in either order plus its circuit: loading
  `3113 5289 "1"` after `5289 3113 "1"` updates the first branch and logs
  nothing (`case2869pegase` lost two lines this way). The writer counts
  positional circuits per unordered bus pair, and so do both readers.
- Load, shunt, and generator IDs are two characters (`GetFieldList` marks
  them `*2B*`); a longer ID is truncated, so `"100"` at a bus that already
  has `"10"` merges with it. The writer numbers devices per bus, and both
  readers read an ID equal to its per bus position as the default.
- `ZBRThreshold` (default 0.0002 pu, floor 0.00005; a lower value clamps)
  groups the buses a branch at or below it joins for voltage control: one
  generator set point wins and the other bus reads `PQ (Remote Reg
  Secondary)`. The branch keeps its impedance in the power flow. pegase's
  1043 to 3513 line (r 1e-5, x 2e-4) moved bus 3513's set point from
  1.029628 to 1.029789. The writer states the floor when a branch is at or
  below the default, before any Bus row, since the grouping forms on load.
- A nominal voltage of 0 loads as 138 kV and area or zone 0 as 1; the
  writer reports both. Shunt `SSNMW` is consumption, MATPOWER's `Gs` sign
  (a 10 MW shunt raised the slack output by 10 MW).
- Simulator keeps per unit values in single precision: a `GenMW` of 829.8
  reads back 829.80003357.
- A new case's areas are created off AGC, so `GenAGCAble` does not move
  the dispatch; the writer states YES, Simulator's default. AVR is what
  makes a bus PV in Simulator, so `GenAVRAble` follows the bus type.

`evals/validation/validate_powerworld_simauto.py` holds the writer to this:
per case, an empty loss log, equal object counts, every written field read
back through `GetParametersMultipleElement`, and a power flow equal to a
MATPOWER style solution of PowerIO's network.

## The .pwb binary format (decode evidence)

Established by differential analysis of lawfully obtained files, no
PowerWorld software involved: ACTIVSg200.pwb (Simulator 20 era, June 2018,
same snapshot as the vendored aux), Texas2000_June2016.pwb (June 2016, same
day as its paired aux export), and ACTIV_SG_2000_v19.pwb (April 2017, validated
against the published ACTIVSg2000 case with the snapshot deltas pinned in
the parity test), widened later by the TAMU repository sets, the Texas7k
saves, and a local corpus of twenty saves whose MATPOWER `.m` and PSS/E
`.RAW` exports cover most of the same cases. Every claim below was verified
by value match against a paired export on every record unless noted. Offsets
are from the field listed; integers and floats are little endian.

### Header (identical prefix in all three files)

| offset | type | value | meaning |
|---|---|---|---|
| 0x00 | u64 | 15000 | magic / format constant |
| 0x08 | u64 | varies | writer format constant. Decoded constants: 338, 368, 425, 483, 508, 537, 550, 551, 554, 577. Other older samples carry 305, 196, 191, 134, or a different header shape. The constant does not pin the record layout; record flags and table anchors do. |
| 0x10 | u64 | 20 | format constant |
| 0x18 | 16 bytes | 0 | unknown |
| 0x28 | f64 | varies | Delphi TDateTime of the save (days since 1899-12-30); matches each file's export date |
| 0x30.. | | | case description block: a small count, then u32 length prefixed text paragraphs |

PowerWorld Simulator 24 (build 2026-05-20) names the constant of each layout
it saves. Its own `SaveCase` type `PWB` (and `PWB24`) writes 577, and the
older types write `PWB16` 305, `PWB17` 338, `PWB18` 368, `PWB19` 425, `PWB20`
483, `PWB21` 508, `PWB22` 537, and `PWB23` 554.

### Strings

Two encodings: u32 length prefixed byte strings (names, labels) and Delphi
ShortStrings (one length byte; device IDs, circuit IDs). Some ShortString
fields have a fixed capacity: the branch circuit ID and the generator ID are
`string[2]` (one length byte plus a fixed two byte text area, so a one
character value leaves an unused byte), while load IDs are stored variable
length. The v19 file's parallel circuit records (the first in the corpus
with two character circuit IDs) established the fixed capacity; the byte
once assumed to be the branch status was the unused capacity byte.

### Tables

Object tables appear in a fixed order matching the aux export: buses, loads,
generators, shunts, branches (lines and transformers interleaved, ordered by
bus), then the remaining object types. Each table is preceded by its record
count (u32; 200 appears at 0x328 in ACTIVSg200.pwb before the first bus
record, 49 before the generators, 246 before the branches) plus a short
table specific glue block.

### Bus record (validated on all 200 + 2007 + 2000 buses of three files)

| field | type | notes |
|---|---|---|
| BusNum | u32 | record starts here |
| BusName | u32 string | |
| flags | u32 | a field presence bitmask, not a per file constant; see the census below |
| BusNomVolt | f32 | f32 storage explains the noise the aux prints (13.800000190734863) |
| AreaNum, ZoneNum, BANumber | u32 ×3 | |
| label | u32 string | "newbus 138" in the ACTIVSg cases |
| BusPUVolt | f64 | exact match with the aux |
| BusAngle | f64 | radians; aux prints degrees |
| tail | 85 bytes (2018) / shorter (2016) | constant across plain records within a file; contains DCLossMultiplier as f32 1.0 and flag bytes. Records with flag bit 4 set insert a count prefixed list into the tail (u32 count, then 9 byte entries observed as u8 = 3, u32 number, u32 = 1; meaning undecoded). The bus shunt and the per bus voltage limits are decoded from it; see the tail section below |

Substation coordinates are not in the bus record; they live with the
substation objects.

#### Bus record flag words (census of validated heads, leading 64 KiB)

The flag word is a field presence bitmask. Bit 5 set marks the Simulator 20
era record family (clear on the 2016 era family), bit 4 set marks the count
prefixed list in the record tail, bit 0 clear means one extra u16 before the
nominal kV (the generator buses: 49 such records in ACTIVSg200, which has 49
generators). Bit 1 is set on every record of every file in the corpus, and it
is the reader's only required base bit; bit 2 was also required until a later
corpus showed whole tables with it clear (below). The head layout through the
solved voltage is identical across every observed flag word; the tails
differ.

| file | flag words seen |
|---|---|
| ACTIVSg200.pwb (June 2018) | 0x26 ×49, 0x27 ×151 (the full bus table) |
| Texas2000_June2016.pwb | 0x06 ×1, 0x07 ×425, 0x17 ×77 |
| ACTIV_SG_2000_v19.pwb (April 2017) | 0x26 ×139, 0x27 ×300, 0x36 ×1, 0x37 ×21 |

Full file censuses: June2016 carries 0x06 ×273, 0x07 ×1544, 0x16 ×9,
0x17 ×181 over its 2007 buses (bit 0 clear on the 282 generator buses);
v19 carries 0x36/0x37 on 22 of its 2000. The reader decodes both families:
the head parses identically, the tails (57 bytes in the 2016 family, 85 in
the 2018 one, plus the bit 4 lists) are skipped by the record resync.

Newer writers widen the family with bits 6 and 8: Texas7k_20210804.PWB
(header constant 483) carries 0x66 ×481, 0x166 ×187, 0x167 ×6049 over its
6717 buses, and the current era ACTIVSg2000.PWB export (header constant
425!) carries 0x66/0x67/0x166/0x167/0x177. The head layout still matches
through the solved voltage, with bits 0 and 8 varying per record. Bit 6
looked file constant until the Texas7k v21 resave, which clears it on
exactly one of its 6717 records, the slack bus; the bit 6 records carry a
location string block (city, county, state text) in their tails that the
slack record lacks, so bit 6 is a per record presence bit like 0, 4, and
8, and the reader's family rule treats it as one. The 2030 build adds the
other tail surprise: its bit 4 count prefixed lists run to 149 nine byte
entries (1341 bytes) on one record, past the bounded resync window, so a
bit 4 bus record extends the scan to the buffer end exactly as a bit 4
branch record does. The 39 bus sample case (header 425) shows no
recognized bus record layout at all in a 44 KiB file.

#### Bus record tail: bus shunt and voltage limit lists

PowerWorld keeps four per bus voltage limit sets, A to D (`BusVoltLimLow:1`
to `:4` and `BusVoltLimHigh:1` to `:4`, also named `LimitLowA` and so on),
plus `BusVoltLim`, a YES/NO switch between those limits and the bus's limit
group. In records with flag bits 5, 6, 8, 12, and 13 clear the tail runs,
from the end of the decoded head:

| field | notes |
|---|---|
| u8 | bus shunt presence: 1 none, 0 the bus shunt's nominal G and B (`BusG:1`, `BusB:1`) follow as two per unit f32 |
| f32 | finite; undecoded |
| u8 | 5 |
| f32 | positive; 1.0 in the records inspected (the DCLossMultiplier of the bus table) |
| u8 | 0 |
| u8 | 0, from header 483 on only |
| u8, u8 | 1, 0 |
| bit 4 list | flag bit 4 only: a zero byte, a u32 count, 9 byte entries |
| u8, u8 | 0x40 (0x43 when bit 5 is set), 0 |
| u8 | `BusVoltLim`: 1 YES, 0 NO |
| u8, f32 × n | n low limits, sets A to D in order (n is 0 or 4) |
| u8, f32 × n | n high limits, the same count |
| 5 bytes | zero |
| u8 | 0x10 (0x00 under header 338), then fields not decoded |

Header 577 inserts its one extra byte right after that 0x10. Simulator keeps
the lists when `BusVoltLim` is NO (it then monitors with the limit group), and
writes none for a bus that never had limits. Setting `BusVoltLim` to YES
without values fills them with its 0.9/1.1 defaults.

The reader takes the first entries (set A) as `vmin`/`vmax` whatever
`BusVoltLim` says, as the aux reader reads `BusVoltLimLow:1` and
`BusVoltLimHigh:1`. A record without lists, with any other flag word or
header constant, or whose tail misses an anchor above keeps the 0.9/1.1
defaults. The reader also keeps those defaults if set A has an inverted
interval or the list crosses into the next bus or load table. The table
walk establishes these boundaries independently of the optional limits.

Evidence: Simulator 24 opened or saved each file and reported its own values
of all nine fields, and every bus in the decoded family matches them:

| files | headers | buses | with lists |
|---|---|---|---|
| Simulator 24 saves of the edited case14 fixture (bus shunts on three buses, set A to D distinct on one, `BusVoltLim` NO with lists on two, no lists on one) | 338, 368, 425, 483, 508, 537, 554, 577 | 14 each | 13 |
| Simulator 24 saves of case14 with three remote regulators | 338, 368, 425, 537, 554, 577 | 14 each | 14 |
| Simulator 24 saves of case118 | 483, 508, 554, 577 | 118 each | 118 |
| Simulator 24 saves of case2869pegase | 425, 577 | 2869 each | 2869 |
| Simulator 24 saves of ACTIVSg200 | 483, 508, 554, 577 | 200 each | 0 |
| Texas2000 June 2016 (190 of its records with bit 4 lists), RTS-GMLC | 425 | 2007, 73 | 0 |

The bit 5 set family (vendored 2018 ACTIVSg200, ACTIV_SG_2000_v19) has 12 more
bytes between the marker and the `BusVoltLim` byte, zero there in both files,
whose buses store no per bus limits; Simulator 24 clears bit 5 when it saves
them, so no file with lists in such a record is available and the reader
leaves that family undecoded. The same holds for bits 6 and 8, which
`bus_tail_location` counts into the same stretch of the tail, and for the bit
12 and 13 family, whose coordinate decode requires three zero bytes exactly
where the `BusVoltLim` byte and the two counts would sit.

### Bus record flag words with bit 2 clear (header 425 and 537)

A later corpus of twenty saves adds the first family with bit 2 clear and
bits 12 and 13 set. Its 5000 bus records carry six flag words, and no others:

| flag word | bits set beyond 1, 12, 13 | records |
|---|---|---|
| 0x3002 | none | 42 |
| 0x3003 | 0 | 208 |
| 0x3022 | 5 | 10 |
| 0x3062 | 5, 6 | 646 |
| 0x3162 | 5, 6, 8 | 142 |
| 0x3163 | 0, 5, 6, 8 | 3952 |

Bit 0 is clear on the generator buses exactly as in the older families, and
bit 5, which selects the tail family, is clear over one whole table and set
over the other nineteen, so this vintage writes both tails. The head layout
is unchanged, and the whole table decodes: consecutive bus numbers from 1,
each name the decimal spelling of its own number, nominal kV drawn from
345/230/138/69/14, area and zone 1, one shared bus label, and the solved
voltage pair as two f64. Every one of those fields matches the PSS/E `.RAW`
and MATPOWER `.m` exports of the same case at their print quanta (the `.RAW`
prints the magnitude at five decimals and the angle at four, the `.m` at
seven and five).

Bit 2's own field is not in the decoded head, so the reader's mask moved it
into the presence set: the accept rule is now bit 1 set with every other bit
outside `0x3575` clear. Bit 2 stays in the record family key, which keeps a
bit 2 clear table from chaining with a bit 2 set one.

Nineteen of the twenty saves carry header constant 425 and one carries 537,
and both write the 425 era generator record, which makes 537 the second
constant after 508 observed with either generator record shape. The reader
therefore tries both shapes in sequence under 537.

An earlier draft of this section read the Texas7k generator table as "the
leading u32 equals the aux BusNum on roughly three quarters of the
records, the rest store a nearby bus and regroup unit IDs", and concluded
node level storage was blocking the 483 decode. The actual story is a
four byte field insertion: the 2021 era generator record carries the
regulated bus number as a second u32 after the terminal bus, and the
probe had keyed the record start one field late, reading the regulated
bus as the terminal bus. Plants regulating a remote bus (184 of 731
machines) are what made "a quarter" of the records look wrong. The older
eras store the same pair, and their reader had the same fault until its
record start was re-fit the same way (see the generator record section). With the
boundary re-fit, every Texas7k table decodes against the same day aux:
buses (6717), loads (5095, values exact at f32 precision), generators
(731, every field plus the in service bit), shunts (634), branches
(9140, every identity, impedance, rating, and tap). The generator record
layout is in its own section below.

The TAMU repository sets re-downloaded in June 2026 supply what that fit
was missing, same source aux siblings for the bit 6/8 family: ACTIVSg500
(header 425), the published ACTIVSg2000 set (header 425), and Hawaii40
(header 508). With the flag masks widened to admit bits 6 and 8 (both
leave the bus head layout untouched; their fields live in the undecoded
tails), the two ACTIVSg2000 current era exports decode end to end, and
the published set export carries full value parity against its same set
aux on every decoded quantity (the test next to the other vintages'). ACTIVSg500's branch records with flag bit 4
append large tail structures: per bus f64 vectors (a u32 count equal to
the bus count is visible inside), ascending bus number arrays, and
contingency label text, up to 406 KiB on one record. The reader handles
them by extending the resync scan to the buffer end after a bit 4 branch
record (the ~90 byte structural gauntlet keeps blob bytes from forging a
record; two forged record heads were found inside blobs and both fail
it). With that rule ACTIVSg500 decodes with full value parity against
its aux. Hawaii40 (2022, header constant 508) decodes with full parity
the same way, which is the evidence admitting the 508 header era; its
aux uses the 2022 concise vocabulary (see the mapping notes).

The header constants past 508 fell with the Texas7k saves. The v21
resave (508) needed the bus bit 6 family fix and a 52 byte bus table
glue plus an 86 byte generator table glue (string metadata sits between
the count word and the first record); with those, the whole paired
family decodes through one record model set: the v22 save (551), the
2030 build (550, 7132 buses with the pres bit 5 generator records and
the long bit 4 bus lists), the 2030 v22 save (537), and the November
2021 scenario snapshot (537). v21 and v22 carry committed parity tests
against their same day 2022 aux; the 2030 saves were value checked by
strict offline alignment against their aux (1058 of 1058 generators,
bus, regulated bus, ID, MW, and status each) and their name keyed aux
export (BusName_NomVolt keys instead of BusNum) keeps them out of the
committed aux comparison until the aux reader learns that vocabulary.

Header 554 keeps the same bus, load, shunt, and branch heads, but widens the
load table glue to 104 bytes and uses a regulated generator record without
the 2021 era presence byte: terminal bus, regulated bus, fixed ID, two zero
bytes, the shared f32 generator block, then the same status/RMPCT tail. Its
branch table count can include one trailing non branch record; the accepted
branch run still has to pass the normal branch record validation and end check.

### Header 577 (Simulator 24's own layout)

Established with PowerWorld Simulator 24 through SimAuto: each case was
written as aux by PowerIO's writer, loaded with `ProcessAuxFile`, and saved
with `SaveCase` as `PWB` (577), `PWB23` (554), `PWB21` (508), and `PWB20`
(483), so the four saves of a case hold the same data.
`GetParametersMultipleElement` on the loaded case is the oracle for every
field. The cases: MATPOWER's
case9, case14, case30, case57, case118, and case2869pegase, ACTIVSg200 from
its vendored aux, and case14 with three machines given a remote regulated bus.

577 changes no decoded record head. The bus, load, generator, shunt, and
branch heads and table glues are the 554 ones byte for byte; the one change
in the decoded tables is one byte inserted in every undecoded bus record
tail, which the record resync skips. It sits right after the 0x10 byte
that follows the voltage limit lists (see the bus record tail section):
25 bytes into the tail in ACTIVSg200 (tails of 106 bytes become 107), 57 in
the PowerIO written cases, whose tails carry the lists. Every case decodes
in all four layouts to the same records, and every decoded value equals
Simulator's own at f32 precision, with one exception that is not layout
dependent: Simulator reports zero output (`GenMW`, `GenMVR`) for the nine
open ACTIVSg200 machines whose records store their setpoints (the decode
reads the setpoint and the open status, as the vendored aux states them).
pegase's shunt MW and transformer phase shift, which this comparison first
exposed, are decoded since (see the shunt and branch sections).

Three reader changes came out of the comparison:

- 577 is admitted with 554's rules.
- 483, 554, and 577 admit both regulated generator records. Simulator 24
  writes the record without the presence byte (`+11` and `+12` zero) for
  every PowerIO written case in all three layouts, and the presence byte
  record (`+11` = 1) for ACTIVSg200; the 2021 era Texas7k export (483) uses
  the latter. Before the change, a 483 save of any PowerIO written case and
  a 554 or 577 save of ACTIVSg200 failed with "no table chain matches".
- A generator limit slot accepts exactly the +-1e10 MVA sentinel the aux
  writer states for an infinite limit (f32 1e8 per unit). pegase's four
  machines with infinite MVAr limits failed the plausibility bound, the
  table walk lost four records, and the chain search exhausted its budget
  in every layout.

The remote regulator variant of case14 pins the terminal bus: every layout
stores the terminal bus first, and the decodes place the three machines on
their terminal buses with their regulated buses, the 508 save through the
older generator record reader (see the generator record section).

### Load record (validated on all 160 + 1417 + 1350 + 5095 loads of four files)

u32 BusNum, variable length ShortString LoadID, one undecoded byte, then
f32 values in per unit on the system base: LoadSMW/100, LoadSMVR/100.
Remainder undecoded (I/Z components are zero in every available case). The
byte after the ID is 0x00 in every 425 era record and 0x01 in every 483
era one while both auxes mark every load Closed, so it is not a status
byte; an earlier draft treated it as one. The 2021 era layout is otherwise
identical: the Texas7k exports and every later save of the family carry
per load value parity against their auxes at f32 precision.

### Generator record (validated on all 49 + 282 + 545 machines of three files)

u32 BusNum (the terminal bus), u32 GenRegNum (the regulated bus), GenID as
ShortString[2] (fixed three byte field), then bytes whose count varies, then
eight consecutive f32 per unit values anchored at +13 or +14 (2016/2017
exports; the gap varies per record) or +15 (2018) from the record start: MW
setpoint, MVAr setpoint, MVRMax, MVRMin, GenVoltSet (p.u., scale 1),
GenMVABase (MVA, scale 1), MWMax, MWMin. The voltage setpoint and MVA base
ranges pick the anchor per record. In the 2018 file also verified: GenRMPCT
at +57, GenZR/GenZX as f64 near +151/+197. Record length varies with
embedded strings.

The record starts at the terminal bus. An earlier model started it at the
regulated bus (u32 BusNum, the ID, the block at +9 to +12), which reads
the same on a machine that regulates its own bus, as every machine of the
three files above does; on a remote regulator it read the regulated bus as
the machine's bus. In every generator table of the 338, 368, 425, 508, and
537 files in the corpus the ID follows two bus numbers, equal except on the
remote regulators, and the bytes between the ID and the block take four
shapes:

| bytes after the ID | block at | records |
|---|---|---|
| `00 00` | +13 | the June 2016 export (28 of 282), RTS-GMLC (160), the IEEE 300 bus sample (69, header 338), the IEEE RTS-96 sample (33), a 13 bus 508 save (1 of 5), a 7 bus 537 save (5), and every Simulator 24 save of a PowerIO written case |
| `01 xx 00` | +14 | the June 2016 export (254 of 282), v19 (545) |
| `01 xx 02 yy` | +15 | ACTIVSg200 (49), the 13 bus 508 save (4 of 5) |
| `04 00` | +13 | the 39 bus sample (10, header 425) |

The first three are the heads of the 2021 era record below with and
without its presence byte, and one table can mix them, so the byte after
the ID reads as a flag whose bit 0 brings in the varying byte and the
presence byte. The reader does not decode that byte; it keeps probing the
anchors, now counted from the terminal bus, and requires the regulated bus
to be a known bus as it requires the terminal one. A regulated bus that
differs from the terminal bus is the machine's `regulated_bus`, in every
generator record reader.

Three sources pin the terminal bus. Simulator 24 saved three remote
regulator cases through SimAuto as `PWB17`, `PWB18`, `PWB19`, `PWB21`, and
`PWB22` (338, 368, 425, 508, 537), and as `PWB20`, `PWB23`, and `PWB` for
comparison: case14 with the machines at 2, 6, and 8 regulating 4, 13, and 7
(the committed fixtures), the same case with an open remote regulator, a
second machine on bus 6 with ID `10`, and a machine on bus 8 with ID `12`
regulating bus 14, and case118 with 27 of its 54 machines regulating a
neighbour, every third with a two character ID and every seventh open.
Every save decodes every machine onto the terminal bus and with the status
`GetParametersMultipleElement` reports. The 13 bus 508 save above, written
by Simulator 21 (2020 build), has one remote regulator; its PSS/E export,
from the same Simulator, puts the machine on bus 5 with `IREG` 6, and the
decode places it on bus 5 with regulated bus 6.

Some writers of this era follow the f32 block with the same status tail the
2021 era regulated record carries: a zero byte at block +32, the status byte
at block +33 (9 in service, 8 open, bit 0 the service bit), then GenRMPCT as
an f32 at block +34. Eighteen of the twenty saves of the bit 2 clear corpus
carry it on every record of their generator tables, always with GenRMPCT
100.0. The decoded status is 5 open machines in two of those saves, 12 in one,
13 in one, and none in the other fourteen, and on all twelve of them that have
a PSS/E or MATPOWER export of the same case it matches the open machine set
that export states. The remaining two saves, and ACTIVSg200, put 21 at block
+32 and unrelated bytes after it, so the tail is a per writer property, not a
per era one. The reader
therefore reads the status only when every record of the accepted table
carries the tail; any other table reads every machine as in service and
`parse_pwb_with_warnings` says so. Reading the status changes the derived bus
kind: a bus whose only machine is open becomes PQ, where a PSS/E or MATPOWER
export of the same case keeps the bus type PV, because PowerWorld stores no
bus type and the reader derives it from the closed machines.

### Generator record, 2021 era (validated on 731 ×3 + 1058 ×2 machines of five files)

The 2021 era writer (Texas7k export and every later save of the family)
pins the layout to fixed offsets:

| offset | type | field |
|---|---|---|
| +0 | u32 | BusNum (terminal bus) |
| +4 | u32 | GenRegNum (equals BusNum except on the 184 remote regulating machines, whose `regulated_bus` it is; equal to the aux's GenRegNum on all 731) |
| +8 | ShortString[2] | GenID |
| +11 | u8 | constant 1 |
| +12 | u8 | varies per record (7 through 37 observed), undecoded |
| +13 | u8 | presence byte: bit 0 inserts an f32, bit 1 one byte (the 2021 export), bit 5 another f32 (the 2030 build); the inserted values are undecoded |
| +14.. | f32 ×8 | the same block as the older eras: MW setpoint, MVAr setpoint, MVRMax, MVRMin, GenVoltSet, GenMVABase, MWMax, MWMin |
| block +32 | u8 | constant 0 |
| block +33 | u8 | status: 9 in service, 8 open; bit 0 validated against the aux on 637 Closed + 94 Open machines per file, the corpus's only located device status |
| block +34 | f32 | GenRMPCT (100.0 on every record), a structural anchor |

The record tail (undecoded) carries the piecewise cost curve as f32
pairs and per record strings; tail lengths run 238 to 274 bytes in the
2021 export.

The older eras' records start the same way (see the section above): the
vendored 2018 ACTIVSg200 save stores terminal bus 49, regulated bus 49, the
ID, then `01 01 02 12` before the f32 block, which is this record with
presence bit 1 and without the status tail.

The f32 block's limit slots (MVRMax, MVRMin, MWMax, MWMin) may hold exactly
the +-1e10 MVA sentinel the aux writer states for an infinite limit, stored
as f32 1e8 per unit; the reader accepts that magnitude and no other past
its 1e6 per unit bound. case2869pegase's four machines with infinite MVAr
limits are the evidence.

### Branch records (validated on all 246 + 3043 + 3202 branches of three files)

u32 from bus, u32 to bus, u16 flags, then in order:

- circuit ID as ShortString[2] (three byte field), unless flag bit 0 says
  it is omitted (PowerWorld's default " 1" applies);
- f32 LineR, LineX, LineC, LineG (per unit);
- inline per unit rating f32s: LineAMVA, LineAMVA:1 when flag bit 1 is set
  (the 2018 and v19 exports), plus LineAMVA:2 when it is clear (June 2016);
- a constant u32 tag = 12, a structural anchor every record carries;
- eleven f32 slots, zero in every available case (presumably further rating
  locations; left undecoded);
- one zero byte, then the kind byte: 0x01 line, 0x00 transformer, with the
  transformer's LineTap as f32 immediately after.

The flags word is the Delphi field presence bitmask, base bits 0x6C: bit 0
omits the circuit ID, bit 1 selects two inline ratings instead of three,
bit 4 appends a count prefixed list to the record tail (as in the bus
records), and bit 7, set on every record of every 425/508 era export, is
per record in the 2021 era: the Texas7k export clears it on 7135 of its
7173 lines while setting it on every transformer and the remaining 38
lines, with the head layout identical either way (its field is in the
undecoded tail; the transformer tails carry a regulation block with the
tap limits and the to bus echoed). Observed words: 0xEC/0xFC (2016,
2899 + 144 records), 0xEE/0xEF (2018 and v19), 0xFE/0xFF (v19, 195 + 5),
0x6C and 0xEC/0xED (Texas7k: 7135 + 2000 + 5). In the 2018 file also verified,
within the transformer tail: tap limits +104/+108, step +122, nominal kV
pair +169/+173, XFMVABase +177 from the record start. The branch status is
unlocated (every available record is in service); an earlier draft of this
section took the circuit ID's unused capacity byte for the status and the
byte before the kind byte for the kind, which made every 2018 line read as
a zero tap transformer in extras until the v19 parallel circuits exposed
both.

The transformer's phase shift (`LinePhase`, degrees) is the f32 right after
the tap, and the reader reads it as `shift`. case2869pegase is the first
case with a nonzero phase. Simulator 24 opened or saved each file below and
reported its own `LinePhase` through `GetParametersMultipleElement`, and the
slot equals it on every transformer:

| files | headers | transformers | nonzero phase |
|---|---|---|---|
| Simulator 24 saves of case2869pegase (`PWB16` through `PWB24`) | 305, 338, 368, 425, 483, 508, 537, 554, 577 | 505 each | 12 |
| Simulator 24 saves of the edited case14 fixture (`PWB17` through `PWB24`) | 338 through 577 | 3 each | 1 |
| ACTIVSg200 (vendored, 2018), Texas2000 June 2016, ACTIV_SG_2000_v19, RTS-GMLC | 425 | 66, 562, 861, 15 | 0 |

The older exports store 0.0 in the slot on every transformer, as their phase
states. The reader rejects a record whose phase is not finite or exceeds 360
degrees in magnitude, the same plausibility gate the other branch slots
pass. The legacy tail (tag 5) has no located phase and reads zero.

Paired export precision matters for transformer parity: the aux transformer
Branch section prints impedances at 6 decimals while the line section prints
the f64 widening of the stored f32 at 20 decimals. The binary stores the
full f32 either way, confirmed by the paired RAW export's 6 significant digits:
transformer (15,14) R reads 0.000637329 from the binary, prints 6.37329E-4
in the RAW and 0.000637 in the aux and the .m. Parity tests therefore
compare transformers against the aux at its print quantum and against the
RAW at full precision.

### Shunt record (validated on all 4 + 41 + 154 shunts of three files)

| offset | type | field |
|---|---|---|
| +0 | u32 | BusNum |
| +4 | ShortString[2] | ShuntID (a one character ID leaves the capacity byte unused) |
| +7 | f32 | nominal MW (`SSNMW`) per unit |
| +11 | u32 | equals BusNum in every observed record; undecoded |
| +16, +20 | f32 | 1.0/0.99 in the TAMU exports, 1.05/0.95 in RTS-GMLC, zero in some v19 records; consistent with a regulation voltage range, undecoded |
| +24 | f32 | nominal MVAr (`SSNMVR`) per unit, every vintage |

An earlier draft read +20 as the nominal MW candidate and set G = 0 when it
held 0.99. The MW slot is +7: Simulator 24 opened or saved each file below
and reported its own `SSNMW`, and the slot equals it on every shunt:

| files | headers | shunts | nonzero MW |
|---|---|---|---|
| Simulator 24 saves of case2869pegase (`PWB16` through `PWB24`) | 305 through 577 | 2197 each | 46 |
| Simulator 24 saves of the edited case14 fixture | 338 through 577 | 1 each | 1 |
| ACTIVSg200 (vendored, 2018), Texas2000 June 2016, ACTIV_SG_2000_v19, RTS-GMLC | 425 | 4, 41, 154, 3 | 0 |

The fixed capacity of the ID is what puts the MW at +7, so the reader
rejects a shunt record whose ID is longer than two characters (none is
observed), and one whose MW is not finite or exceeds 1e6 MW, as for the
MVAr slot.

### Open questions (inventoried, not guessed)

- Status bytes: the generator status is located and validated wherever the
  record carries the status tail (bit 0 of the byte one past the f32 block,
  against 94 open machines in the 2021 era files and 35 in the 425 era files
  that carry the tail). What the 425 era writers that put other bytes there
  store instead is undecoded, so those machines read as in service. Every
  other device in every available case is Closed/in service, so no other
  status offset is validated and those devices read as in service.
- The meaning of the bit 4 tail lists (u32 count, then 9 byte entries
  observed as u8 = 3, u32 number, u32 = 1) and of the constant u32 12 tag
  in branch records.
- The eleven zero f32 slots after the branch rating tag, and the bus and
  branch record tail bytes beyond the fields above (the 2021 era
  transformer tails hold a regulation block and the generator tails the
  piecewise cost curve, both undecoded; branch flag bit 7's field).
- The 2021 era generator record's presence gated values (bits 0 and 5
  insert f32s, bit 1 a byte; observed values 4.0/5.0 and 1.17) and its
  constant +11/+12 bytes.
- The older generator record's bytes between the ID and the f32 block
  (`00 00`, `01 xx 00`, and `01 xx 02 yy`, mixed within one table, and
  `04 00` in one file): what the flag byte's other bits mean, and whether
  the presence byte inserts here what it inserts in the 2021 era record.
- Whether load IDs are also fixed capacity (every observed load ID already
  fills two characters or parses either way).
- Table glue blocks between count and first record (the v21 resave's bus
  and generator glues carry 52 and 86 bytes including string metadata).
- Per bus voltage limits outside the decoded tail family (see the bus
  record tail section). The bit 2 clear corpus holds two saves of one case
  that differ only in the limits (0.92/1.06 on load buses and 0.98/1.10 on
  generator buses in one, 0.95/1.04 and 1.00/1.06 in the other), and no f32
  at any fixed offset from either the bus record start or the decoded head
  end tracks them across both saves. That corpus's coordinate decode
  requires zero bytes where the `BusVoltLim` byte and the list counts sit,
  and it decodes every bus, so those saves likely keep their limits in the
  limit groups (`BusVoltLim` NO) rather than per bus. The limit group
  objects are undecoded; probing that corpus's tails for the `BusVoltLim`
  byte and the list counts would settle it.
- Substation, area/zone names, contingency tables: present after the
  branches, undecoded in this pass.

## The .pwd display records

`.pwd` files are display artifacts rather than network cases. The top-level
facade's `parse` operation reads one into `PioValue::GeoLayer`; the layer can
then travel through PowerIO IR and the ordinary module emission path.

The `.pwd` decoder reads substation symbols, supported bus symbols, and
supported branch paths. Palettes, fonts, field labels, branch pies, and other
decorative objects remain outside the equipment layer. Substation checks use
seven files spanning June 2016 through 2022; bus and path checks use the New
England drawing and small generated records in unit tests.

Header: u32 = 50, two u16 canvas dimensions, a u16 = 10070, then an optional
canvas title (a u16 length at offset 10, a zero u16, the text) and eight zero
bytes, then a per file stamp that every drawing object record repeats at +18,
then a u32 = 10105. The stamp is the anchor the record scan keys on. Every
earlier probed save carries no title, which puts the stamp at offset 22, so
the reader read it there; a titled save puts title text at 22 instead, which
reads as a zero stamp, and the reader refused such a file as an unrecognized
header. The 10105 word one past the stamp pins which of the two positions
holds it, so a titled save now parses. A header that does not have the title
shape reads offset 22 unchanged.

A correction to the earlier probe notes: the type name list behind "Previous
Select By Criteria Set Used" in 2017+ saves is the object type list of that
dialog's last use (UI state), not a registry of the record types in the file
(ACTIVSg200.pwd lists only DisplaySubstation yet draws eight plus types);
the decoder takes nothing from it, and the June 2016 save has none.

Two structures carry substations when the display includes substation symbols:

- The identity table, behind the file's only `ff ff ff ff 3d 0f` sequence
  (sentinel plus table tag 0x0f3d): records of u32 number, the same u32
  again, u32 length, name, 0x02, terminated exactly by the next
  `ff ff ff ff`. Display order, not case order. A bus identity table (tag
  0x0f3c, no coordinates) directly precedes it and identifies bus symbols.
- The DisplaySubstation drawing records: u16 type tag, f32 x, f32 y at
  +2/+6 (echoes), u32 flag, zeros, u16 0x000a, the header stamp at +18,
  f64 x at +22, f64 y at +30, f64 0.0, then a style tail holding a digit
  string (1 to 4 characters, shifts later fields), `ff ff ff ff`, a marker
  byte, the u32 substation number, a 4 x f64 bounding box, and font
  fields. Record lengths run 139 to 162 by era. The type tag (0x27e2,
  0x27e3 observed) and the marker (0x03, 0x07) drift across writer eras,
  so the reader keys on structure instead: stamp echo at +18, the f32/f64
  dual coordinate equality, magnitude in [1, 1e7), and a marker plus
  number link to every identity row in table order. Two real decoy groups
  force that gauntlet: the era B substation field label group (same
  count, different order; positional pairing scores \\(r^2 = 0.01\\) against the
  oracle) and the Texas2016 interleaved label group (marker 0x05). Both
  fail the link check; if several groups ever pass, the reader rejects
  rather than guesses.

Some display files have a valid PowerWorld display header but no substation
identity table. Those decode as `PwdDisplay` with an empty `substations` list;
The layer decoder checks supported bus and branch records independently.
If no supported equipment positions can be decoded, it returns an error.

The coordinates are diagram positions, not geography (no probed file
stores latitude or longitude; needle scans came back empty). The auto
generated layouts match:
\\[
x = k \cdot \mathrm{longitude}, \qquad
y = k \cdot \mathrm{merc}(\mathrm{latitude})
\\]
with
\\[
\mathrm{merc}(\mathrm{lat}) =
\operatorname{degrees}\!\left(\ln\left(\tan\left(45^\circ + \frac{\mathrm{lat}}{2}\right)\right)\right)
\\]

Hawaii40, never hand edited, reproduces it to f64 rounding (max residual
\\(2.9 \times 10^{-11}\\)) and pins \\(k = 535.8160803622592\\). The TAMU layouts
carry hand moved symbols (median residual 0.006 to 43 units across files), and
the June 2016 writer used a different transform entirely. The reader therefore
exposes x/y as stored;
projecting back to geography is the consumer's choice, and consumers who
want coordinates as data should read the aux Substation latitude and
longitude instead.

Per file evidence (powerio/tests/powerworld_pwd.rs asserts the committed
subset; the rest ran in the scout probes):

| file | substations | aux (number, name) match | x vs longitude \\(r^2\\) | y vs merc(lat) \\(r^2\\) |
|---|---|---|---|---|
| ACTIVSg200 (vendored) | 111 | 111/111 | 0.99992 | 0.99980 |
| Illinois display mislabeled ACTIVSg2000.pwd | 111 | 111/111 | 0.9972 | 0.9951 |
| ACTIVSg500 (local) | 208 | 208/208 | 0.99999 | 0.999995 |
| ACTIVSg2000 published set (local) | 1250 | 1250/1250 | 0.999999 | 0.999999 |
| ACTIV_SG_2000_v19 (fetched) | 1250 | 1248/1250 vs the published aux (vintage skew) | 0.9935 | 0.9961 |
| Texas2000 June 2016 (fetched) | 1500 | 1500/1500 | 0.99962 | 0.99966 |
| Hawaii40 (local, 2022) | 31 | 31/31 | exact | exact |

## Coverage matrix

The committed `powerworld_corpus.rs` test pins the vendored and fetched rows.
Local only rows live outside the repository; machine specific paths belong in
the gitignored local manifest. Tiers: decoded with parity, classified and
rejected, out of scope.

| file | provenance | header | bus flags | oracle | verdict | counts |
|---|---|---|---|---|---|---|
| ACTIVSg200.pwb | vendored (TAMU) | 425 | 0x26/0x27 | same snapshot aux + 2017 RAW | decoded, parity on every quantity | 200 buses, 246 branches |
| case14_edits_v577.pwb, case14_edits_v425.pwb, case14_edits_v338.pwb | vendored (Simulator 24 `PWB`, `PWB19`, `PWB17` saves of an edited case14, cut) | 577, 425, 338 | 0x06/0x07 | case14.m with the edits; Simulator's own field values | decoded, parity on every quantity including bus voltage limits, shunt MW, bus shunts, and phase shift | 14 buses, 20 branches |
| Texas2000_June2016.pwb | fetched (TAMU) | 425 | 0x06-0x17 | same day aux | decoded, parity on every quantity | 2007 buses, 3043 branches |
| ACTIV_SG_2000_v19.pwb | fetched (powerworld.com) | 425 | 0x26-0x37 | published case .m, deltas pinned | decoded, parity | 2000 buses, 3202 branches |
| RTS-GMLC.PWB | fetched (GridMod/RTS-GMLC @3ece0d3) | 425 | 0x06/0x07 | same commit .m + .RAW | decoded, parity | 73 buses, 120 branches |
| Texas7k 2021 export | local only | 483 | 0x66-0x167 | same day aux + .m | decoded, parity on every quantity including the 94 open machines, the 184 remote regulators' regulated buses, and the .m topology | 6717 buses, 9140 branches |
| Texas7k saved as v21 | local only | 508 | 0x26-0x167 | same day 2022 aux | decoded, parity (the bus bit 6 evidence) | 6717 buses, 9140 branches |
| Texas7k saved as v22 | local only | 551 | 0x26-0x167 | same day 2022 aux | decoded, parity | 6717 buses, 9140 branches |
| Texas7k 2030 build | local only | 550 | 0x66-0x167 | aux, offline strict alignment (name keyed export) | decoded, counts committed; 1058/1058 generators value checked offline | 7132 buses, 9555 branches |
| Texas7k 2030 saved as v22 | local only | 537 | 0x66-0x167 | aux, offline strict alignment | decoded, counts committed | 7132 buses, 9555 branches |
| Texas7k 2021 scenario snapshot | local only | 537 | 0x66-0x167 | same grid as the 2021 export | decoded, counts match the 2021 case | 6717 buses, 9140 branches |
| IEEE 14 PowerWorld save | local only | 554 | 0x06/0x07 | standard IEEE 14 topology | decoded offline | 14 buses, 20 branches |
| case14_v577.pwb | vendored (Simulator 24 save, cut) | 577 | 0x06/0x07 | case14.m; Simulator's own field values | decoded, parity on every quantity including three remote regulators' terminal and regulated buses | 14 buses, 20 branches |
| case14_v483.pwb | vendored (Simulator 24 `PWB20` save, cut) | 483 | 0x06/0x07 | case14.m; Simulator's own field values | decoded, parity on every quantity including three remote regulators' terminal and regulated buses | 14 buses, 20 branches |
| case14_v338.pwb, case14_v368.pwb, case14_v425.pwb, case14_v508.pwb, case14_v537.pwb | vendored (Simulator 24 `PWB17`, `PWB18`, `PWB19`, `PWB21`, `PWB22` saves, cut) | 338, 368, 425, 508, 537 | 0x06/0x07 | case14.m; Simulator's own field values | decoded, parity on every quantity including three remote regulators' terminal and regulated buses (older generator reader); the same records as case14_v577.pwb | 14 buses, 20 branches |
| Simulator 24 saves of three remote regulator cases (two case14 variants, case118) | local only (generated) | 338, 368, 425, 483, 508, 537, 554, 577 | 0x06/0x07 | Simulator's own Gen field values through SimAuto | decoded; every machine on its terminal bus with its status, including open remote regulators and two character IDs; the same records in all eight layouts | 14 and 118 buses |
| 13 bus case saved by Simulator 21 | local only | 508 | 0x3026-0x3067 | its PSS/E export from the same Simulator | decoded; generator terminal buses match the export's, including its one remote regulator | 13 buses, 19 branches |
| Simulator 24 saves of case9, case14, case30, case57, case118, case2869pegase, ACTIVSg200 | local only (generated) | 577, 554, 508, 483 | 0x06/0x07 | Simulator's own field values through SimAuto | decoded, parity on every quantity except the open ACTIVSg200 machines' reported output; shunt MW, phase shift, and bus voltage limits checked separately (see their sections) | up to 2869 buses, 4582 branches |
| Simulator 24 `PWB17`/`PWB18`/`PWB19`/`PWB22` saves of case2869pegase and the remote regulator case14 | local only (generated) | 338, 368, 425, 537 | 0x06/0x07 | the 554 save of the same case | decoded, same records as the 554 save | up to 2869 buses, 4582 branches |
| Simulator 24 `PWB16` saves | local only (generated) | 305 | — | — | rejected: header constant | |
| 39 bus sample case | local only | 425 | 0x06/0x07 | paired RAW/EPC exports | decoded; counts, totals, and branch topology match | 39 buses, 46 branches |
| 118 bus sample case | local only | 338 | 0x06 family | paired RAW/EPC exports | decoded; counts, totals, and branch topology match | 118 buses, 186 branches |
| 12 bus course case | local only | 134 | — | — | rejected: header constant | |
| 10 bus sample case | local only | 196 | — | — | rejected: header constant | |
| 3 bus sample case | local only | pre 425 shape | — | — | rejected: header words | |
| ACTIVSg500 export | local only | 425 | 0x66-0x177 | same set aux | decoded, parity on every quantity | 500 buses, 599 branches |
| ACTIVSg2000 published set export | local only | 425 | 0x66-0x177 | same set aux | decoded, parity on every quantity | 2000 buses, 3206 branches |
| ACTIVSg2000 current era export | local only | 425 | 0x66-0x177 | published case | decoded, counts verified; value parity test pending | 2000 buses, 3206 branches |
| Hawaii40 2022 export | local only | 508 | 0x66-0x167 | same set aux (2022 vocabulary) | decoded, parity on every quantity | 37 buses, 89 branches |
| 12 bus course case saved as v21 | local only | 508 | — | — | decoded, counts verified | 12 buses, 18 branches |
| .pwd display files | local/fetched | 50 | — | paired aux Substation latitude/longitude | substation coordinates decoded, matched 1-1 (see the .pwd section) | 111 through 1500 substations across seven files |

## Object inventory of ACTIVSg200.aux

| object | rows | fields | notes |
|---|---|---|---|
| PWCaseInformation | 1 | 1 | PWCaseHeader SUBDATA holds the case description |
| Owner | 1 | 3 | |
| Substation | 111 | 8 | latitude/longitude per substation |
| Limit_Monitoring_Options_Value | 1 | 2 | |
| LimitSet | 1 | 19 | |
| RatingSetNameBus | 4 | 3 | |
| RatingSetNameBranch | 15 | 3 | |
| RatingSetNameInterface | 15 | 3 | |
| Bus | 200 | 36 | |
| Gen | 49 | 62 | |
| Load | 160 | 25 | ZIP components |
| Branch (lines) | 180 | 55 | |
| Branch (transformers) | 66 | 76 | tap, regulation fields |
| Shunt | 4 | 23 | |
| Area | 1 | 21 | |
| BalancingAuthority | 200 | 7 | |
| Zone | 7 | 6 | |
| Sim_Solution_Options_Value | 69 | 2 | |
| PostPowerFlowActions | 1 | 1 | |
| GICXFormer | 66 | 15 | ground ohms |
| Contingency | 245 | 32 | 490 SUBDATA (CTGElement, LimitViol) |
| ContingencyElement | 245 | 11 | |

## Bus geographic records in PWB

Supported header constants 425 and 537 carry a geographic tail after the bus
head. The decoder checks the bus flags, optional shunt section, style tags,
and available byte count before reading latitude and longitude. Latitude must
be finite and within -90 to 90 degrees; longitude must be finite and within
-180 to 180 degrees. Zero is a valid coordinate. An unrecognized layout leaves
the location unavailable instead of interpreting arbitrary doubles as a point.

The supplied New England collection contains 20 PWB cases. Each decodes 250
bus locations, including the common first point (-75.91, 43.98). Unit tests
cover both header constants, optional shunts, invalid coordinates, and truncated
tails. Coordinates travel through the existing typed location and IR records;
no C structure layout changes are required.

## Bus symbols and branch paths in PWD

The bus identity table begins at tag `0x0f3c` and ends at the substation table
sentinel. Each row includes a bus number, a length-prefixed name, a repeated
number, a label, and nominal voltage. Duplicate or ambiguous identities fail.

Supported drawing positions repeat the header stamp at +18, store x/y doubles
at +22/+30, and repeat the values as floats at +2/+6. Bus tag `0x277e` uses a
length-prefixed style label at +67 and a bus reference after the style tail.
Line tag `0x27b3` and transformer tag `0x27b7` carry endpoint identities and a
child `0x3131` polyline. The child supplies a checked vertex count followed by
finite x/y double pairs. Unmatched endpoints or incomplete paths produce
reported omissions; an incomplete path is never shortened into a different line.

The supplied New England drawing decodes 250 bus positions and 339 branch
paths. These are raw drawing coordinates. The layer stores them independently
of geographic coordinates in the paired PWB case.
