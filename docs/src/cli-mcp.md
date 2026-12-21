# CLI and MCP

## The powerio command

The `powerio` binary runs the same operations from a shell, and with no subcommand it opens the interactive TUI.

```sh
powerio convert case14.m --to psse -o case14.raw   # parse + emit, findings on stderr
powerio summary case14.m                           # the canonical network summary JSON
powerio serialize case14.m -o case14.pio.json      # PowerIO IR
powerio verify case30.m --kind bdoubleprime        # matrix stats and the SDDM check
powerio verify case.raw --stated-state             # AC bus balance at the stored voltages
powerio batch -i tests/data -o out --matrices bprime,bdoubleprime
powerio sensitivities case30.m -o out              # PTDF and LODF
powerio dcopf case30.m -o out                      # the static DC OPF bundle
powerio gridfm case14.m -o out                     # a GridFM Parquet dataset
powerio geo extract case.aux -o layer.geo.json     # standalone geographic layers
```

The other subcommands are `batch`, which writes matrix families for every
case in a directory, `gen`, which writes synthetic cases, `geo apply` and
`geo convert`, `contingency resolve` and `contingency expand`, which bind
PSS/E `.con`, `.sub`, and `.mon` files to a case and expand a `.con` file's
automatic specifications, as described in
[PSS/E contingency analysis files](contingency-files.md#command-line),
`corpus`, the private corpus harness described in
[Corpus harness](corpus-harness.md), and `tui`. `dcopf` accepts the alias
`dc-opf`. For `--from`, use a network or calculation token from the
[format catalog](format-catalog.md). Check `powerio convert --help` for the
accepted command-line names.
`--to` accepts their supported output formats except GridFM; use the
`gridfm` subcommand to write those datasets. `iidm` and `rawx` are input
spellings only. The geographic layer, PowerWorld display, and PSS/E
contingency file tokens are not `--from` values: the `geo` and `contingency`
subcommands read those files.

`convert --id-map PATH` also writes the element map JSON: which written row
each bus, branch, and generator became, for `--to` `matpower`, `psse`,
`pandapower-json`, `pypsa-csv`, `surge-json`, `egret-json`, or
`powersystems-json` ([Element maps](format-fidelity.md#element-maps) gives
each target's tables and keys). When the output is the retained source or
another target, it writes nothing and reports `EMIT.CLI.ID_MAP_UNAVAILABLE`.

`convert`, `summary`, and `verify` take `--merge-buses SPEC`, which merges
buses before the command runs (see
[Merging buses](transmission.md#merging-buses)). `SPEC` is `switches` for
closed switches, `exact` for those and branches with `r = 0` and `x = 0`,
`psse` for those and PSS/E zero impedance lines at the case's `THRSHZ`,
`psse=<x>` for the same at threshold `x`, or `impedance=<z>` for closed
switches and non-transformer branches whose impedance magnitude is at most
`z`. `summary` adds a `bus_merge` block with the counts. Its
`topology.islands` block lists the AC islands with their bus counts, reference
buses, generators, and HVDC ties to other islands, and counts the unsupplied
islands an HVDC line still feeds (see
[Islands and reference buses](transmission.md#islands-and-reference-buses)).

Format names, structural value types, and diagnostic codes are the same
strings the language APIs use. Diagnostics print one per line on stderr as
`CODE: message`.

### Standard input and output

`convert`, `summary`, `serialize`, `verify`, `dcopf`, and `sensitivities` read
the case from standard input when the input is `-`. A stream has no file name
to infer a format from, so `--from` is required, and a gridfm dataset is a
directory, so it cannot arrive on a stream at all. `convert` and `serialize`
write a single text result to standard output when `-o` is `-` or omitted; a
directory format such as `pypsa-csv` or `cgmes` needs an output directory.

```sh
cat case9.m | powerio convert - --from matpower --to psse -o - > case9.raw
powerio serialize - --from psse < case9.raw
```

### Exit status

| Status | Meaning |
|---|---|
| 0 | success |
| 1 | a failure without a PowerIO error category |
| 2 | `request`: the arguments name something the request cannot satisfy (a format the writer cannot produce, a missing `--from` for standard input); clap usage errors also exit 2 |
| 3 | `io`: a path could not be read or written |
| 4 | `parse`: the input is malformed, or a refused include left the output incomplete |
| 5 | `data`: valid input that the operation cannot satisfy |
| 6 | `output`: the writer could not produce the requested format |

The categories are the `ErrorCategory` values the Rust and Python APIs report
on every failure, so a shell script and a Python caller branch on the same
five names.

Every failure the binary reports is a PowerIO error with a registered
diagnostic code, including the ones the command line raises itself
(`REQUEST.CLI.FORMAT_REQUIRED`, `REQUEST.CLI.TARGET_UNSUPPORTED`,
`REQUEST.CLI.OUTPUT_REQUIRED`, `REQUEST.CLI.FAMILY_MISMATCH`,
`REQUEST.CLI.OPTION_INVALID`, `REQUEST.CLI.NO_CASES`,
`PARSE.CLI.ERRORS_REPORTED`, `VALIDATE.CLI.INPUT_LACKS_DATA`,
`EMIT.CLI.SIDECAR_PATH`, `EMIT.CLI.ERRORS_REPORTED`). A reader that reports
errors ends the run with `PARSE.CLI.ERRORS_REPORTED` and status 4 after the
output is written; a writer that reports errors ends it with
`EMIT.CLI.ERRORS_REPORTED` and status 6. A failure that reaches the top of
the program without a registered code is reported as `BIND.CLI.UNCLASSIFIED`
and exits 1.

### Diagnostics format

`--diagnostics-format text` (the default) prints one `CODE: message` line per
diagnostic as the command runs, `wrote <path>` when a file lands, and a failure
as `Error:` and `Caused by:` lines.

`--diagnostics-format json` (accepted before or after the subcommand) prints
one JSON array on stderr when the command ends, and nothing else. The array
holds every diagnostic the run produced, warnings and errors alike, as PowerIO
IR diagnostic records: the same encoding a module's `diagnostics` field carries
in a `.pio.json` document, with the same fields (`id`, `severity`, `code`,
`message`, `target`, `spans`, `related`, `details`, `suggested_action`). A
failure adds its record, and each further reason in its cause chain becomes a
`note` record whose `related` names the failure record:

```json
[{"id": "failure", "severity": "error", "code": "READ.IO.OPEN",
  "message": "cannot open source `case9.m`"},
 {"id": "d0", "severity": "note", "code": "READ.IO.OPEN",
  "message": "No such file or directory (os error 2)", "related": ["failure"]}]
```

The exit status stays the process exit status and is not repeated inside the
records.

## The MCP server

`powerio-mcp` (from the Python package) calls the public Python API directly.
Its tools are `parse`, `emit`, `summarize`, `diagnostics`, `to_normalized`,
`calc_matrix`, `to_balanced_report`, `to_balanced`, and `about`.
`parse` reads a PowerWorld `.pwd` display to a `GeoLayer`; the `display` tool,
which returned the raw display record, was removed in 0.12.
`parse` returns serialized PowerIO IR, and the tools that accept `powerio_ir`
deserialize that same IR rather than defining a network, collection,
calculation, update, or solution representation of their own.

You address a collection entry with a plain zero based `time_index` or a
`scenario_id`; no tool exports or expands an entry into a static network.
`calc_matrix` names both axes of every result: `row_ids` and `col_ids` carry
bus ids or branch identities, `skipped_branch_rows` lists the zero impedance
branches dropped under `skip_zero_impedance`, and six of the eight DC
calculations (`incidence`, `branch_susceptances`, `bus_susceptance`,
`branch_flow`, `branch_phase_shift_injection`, `bus_phase_shift_injection`)
join the matrix names, a vector coming back as
`{"format": "vector", "data": [...]}`. The other two, `calc_branch_flow_dc`
and `calc_bus_injection_dc`, need voltage angles and are not matrix names.
Those six take `skip_zero_impedance`, as do `bprime`, `bdoubleprime`,
`admittance_real`, `admittance_imag`, and `lacpf`; `ptdf`, `lodf`,
`adjacency`, and `weighted_laplacian` reject it rather than ignoring it.
`emit(format, destination)` writes a file or directory, and if you omit
`destination` it returns the artifacts in memory. Diagnostics stay structured
records with code, severity, message, target, and source spans.

```sh
pip install 'powerio[mcp]'   # Python 3.10 or later
powerio-mcp                  # stdio transport
```

The server accepts exactly one input source: serialized PowerIO IR, a grid
exchange path, or grid exchange content in memory. Filesystem reads and
writes default to the directory captured at server startup.
`POWERIO_MCP_ALLOWED_ROOTS` selects explicit directories instead. Remote URI
schemes are rejected. A directory input is held to the bounds PowerIO's own
directory listing keeps, counted the same way: no subdirectory may sit 64
levels below it, and the files found plus the subdirectories not yet listed
may never pass 4,096 while the server walks it.

Tool arguments come from the client, so the server parses them under smaller
byte limits than the 1 GiB library defaults meant for local use. When
`powerio-mcp` or `python -m powerio.mcp` starts, it sets
`POWERIO_MAX_PRIMARY_BYTES` and `POWERIO_MAX_REFERENCED_BYTES` to 256 MiB
(268435456 bytes) for whichever of the two the host environment leaves unset
or empty. That leaves room for a case such as CIM bench's RealGrid, whose
CGMES archive expands to 82.5 MiB of XML. A file named by `path` may hold at
most the primary limit, checked before memory is reserved, and the files a
case references or a directory holds share the referenced limit. Inline
`content` and `powerio_ir` arguments are held to the primary limit in UTF-8
bytes and refused before parsing. The stdio transport reads and decodes each request whole
before any tool runs, so these limits bound what the server parses, not the
size of a request. To accept larger inputs, set either variable in the
server's environment to a positive decimal byte count; the server keeps any
value the operator sets. Importing `powerio.mcp` changes neither setting.

Outside the server, both limits default to 1 GiB for Rust, C, Python, and
Julia path-based acquisition. CGMES XML counts against the referenced limit
from a path or from memory, so a CGMES file above 1 GiB needs both settings
raised. XIIDM and JIIDM documents keep a fixed 64 MiB limit, and an OpenDSS
case stops following includes once they have loaded 64 MiB of script text,
unless `--dss-max-include-bytes` raises that for `convert`, `summary`, or
`serialize`.
[Resource limits](pio-json-schema.md#resource-limits) lists every limit.
