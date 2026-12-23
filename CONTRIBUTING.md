# Contributing

PowerIO takes fixes, formats, validation evidence, and bug reports from
anyone. At present one maintainer, [@samtalki](https://github.com/samtalki),
reviews and merges every pull request, so review time is the scarce resource
here, not code. Most of this guide is about spending it well: agree on a plan
before you write a large change, keep each pull request to one change, and
show the checks you ran.

[AGENTS.md](AGENTS.md) holds the repository facts: the crate layout, the
formats, and the electrical conventions every change keeps. This file holds
the process.

## The short version

1. A small fix goes straight to a pull request against `main`, with a test
   that fails without it.
2. A change that makes a design decision starts as an issue with a plan. Wait
   for the maintainer to answer its open questions, and say on the issue that
   you are taking the work.
3. One change per pull request, targeting `main`. Past about 1,000 changed
   lines of hand written code and tests, agree on the size in the issue first.
4. Run the checks for what you changed while you work, and the full set in
   [Before you push](#before-you-push) before you ask for review.
5. By default, keep at most three pull requests awaiting review at a time.
6. Push follow ups to the same branch. Never open a second pull request for
   a change that already has one.

## Reporting a bug

Open an issue with the PowerIO version (`powerio --version`,
`powerio.__version__`, or the crate version), the smallest input that shows
the problem, the command or call, what happened, and what you expected. For
a reader or writer defect, name the tool and version that produced the file,
and say what another importer (the vendor tool, PowSybl, MATPOWER,
PowerModels) does with it. If the file cannot be shared, describe the records
involved.

Report anything exploitable privately, as [SECURITY.md](SECURITY.md)
describes.

## Before you write code

### Changes that need a plan

Discuss the plan in an issue, and resolve the maintainer's open design
questions, before you start substantial implementation when the change:

- adds a format, a crate, a `PioValue` type, or a substantial public API;
- changes the PowerIO IR layout, the C ABI, a numerical convention (a sign, a
  unit, a per unit base, an index order), or the fidelity rules a conversion
  follows;
- changes CI, release, or dependency policy;
- implements an unresolved issue whose title starts with `RFC:`. Code written
  before an RFC concludes usually has to be redone.

A small fix that restores documented behavior goes straight to a pull
request with a regression test and the evidence for the expected behavior,
even when it changes numbers or a conversion matrix baseline. If the intended
behavior is unclear, discuss it first. An agreed plan covers the follow ups
it lists; they need another agreement only when their scope or design
changes.

The plan names the target (format version, profile, or standard), says which
PowerIO types the source data maps to and what is reported as a diagnostic
instead, lists the fixtures and their licenses, says which independent tool
the result will be checked against, and says how the work splits into pull
requests. It ends with the questions the maintainer has to decide, numbered.

Issue [#456](https://github.com/eigenergy/powerio/issues/456) (distribution
CIM) is the model. The plan listed its open questions, the maintainer
answered them within a day, the base pull request merged as it stood, and the
rest of the work became a list of follow ups, each a pull request from
`main` that a contributor claims before starting.

### Claim the work

Before you start, search the open pull requests, drafts included, and the
issue thread for the same change. Then comment on the issue to say you are
taking it. If someone has already claimed it or opened a pull request, work
with them on theirs: review it, test it, or offer a commit. Two pull requests
for the same defect cost two reviews, and one of them is thrown away.

A claim with no visible progress for two weeks lapses. Ask on the issue
before you take over someone else's.

## Shape of a pull request

### One change

- A bug fix gets its own pull request against `main`. It never rides inside a
  feature or sits at the bottom of a stack, so it can merge first.
- Unrelated changes to workflows, the CI and release scripts under
  `scripts/`, or dependency versions go in a separate pull request, with an
  issue when they change policy. Changes required to build, test, or ship the
  implementation, such as a new crate's build and publish steps, a validation
  job for a new format, or the dependency a new reader uses, go in the same
  pull request, each explained in the description. Never weaken or bypass a
  check to make a feature or fix pass.
- Code you are not otherwise changing stays as it is: no reformatting,
  renames, or moves on the side.

### Size

Aim for a pull request a reviewer can understand in one sitting. If it
exceeds about 1,000 changed lines of hand written code and tests, explain why
it forms one coherent change and agree on a review approach with the
maintainer. Split work at boundaries that can be tested and reviewed on their
own; do not leave out tests or split an atomic change only to meet the line
count. Generated files do not count, as long as the description names them and the command
that regenerates them: the IR schema snapshot under `docs/schema/`,
`powerio-capi/include/powerio.h`, and regenerated examples and goldens.
Fixtures do not count either; they have their own limit under
[Test fixtures](#test-fixtures).

Larger work splits along the lines the plan agreed. For example, a new format
can land as the model change, then the reader, then the writer, then the
bindings, each merged before the next one is opened for review.

### Stacks

Target `main` whenever you can. A pull request may build on one unmerged
parent, no deeper, and the first line of its description names the parent.
Each pull request in a stack has to make sense on its own.

A stack merges all or nothing: one stalled parent holds every child, and each
restack reruns all of CI on every pull request above it. A pull request from a
fork can only target branches of this repository, so it targets `main`; open
the next one as a draft until the first merges.

### Open pull requests per author

By default, keep at most three pull requests awaiting review per author,
maintainers included. Keep further work on a branch, or in a draft that says
it is not asking for review. Agree with the maintainer before you go past the
limit, for example for an urgent fix or an agreed set of independent changes.
Ten green pull requests opened in one afternoon do not merge sooner than
three: they wait in the same queue, and the ones that touch the same files
conflict as each one lands. Dependabot and the release bot are exempt.

### Update in place

Push follow up commits to the same branch. To pick up `main`, merge it into
your branch; a merge keeps the commits a reviewer has already read, which a
rebase and force push replaces. Do not rewrite a branch after review has
started unless the reviewer asks.

Never open a replacement pull request for a change that already has one. If a
branch is beyond repair, close the old pull request in the same step, with a
link to the new one, so two versions of one change are never open together.

Do not update a branch only to keep up with `main`: each push reruns about
fifty CI jobs. If a conflict is limited to `CHANGELOG.md`, note it and wait
until the pull request is otherwise ready to merge. The author resolves it
when asked, or the maintainer may resolve it while merging. Keep every
unreleased entry when you resolve it.

## Writing the pull request

### Title

Use a conventional commit subject: `feat:`, `fix:`, `perf:`, `refactor:`,
`docs:`, `test:`, `ci:`, or `chore:`, with an optional scope such as
`fix(psse):`. A squash merge makes the title the commit subject on `main`
(see [Review and merge](#review-and-merge)). Commits on the branch use the
same form.

### Description

A reviewer reads the description before the diff. Keep it as short as the
change allows, in this order:

1. What changes and why, in a few sentences, with the issue (`Fixes #N` or
   `Part of #N`).
2. The decisions you need from the maintainer, numbered.
3. What the pull request leaves out, and the follow ups.
4. Every file outside the main change and why it is there: a regenerated
   header, a schema snapshot, a baseline edit, a workflow. The description
   covers the whole diff. A reviewer who finds an unmentioned change has to
   start the review over.
5. New fixtures: the path, the bytes and lines from `wc -lc`, the source, and
   the license.
6. The checks you ran, as commands, and the checks you did not run, with the
   reason.

The [pull request template](.github/pull_request_template.md) has these
headings. Edit the description when the pull request changes instead of
appending update sections. Comment when something changes that the reviewer
needs to know, and leave out status narration.

### Changelog

A change a user can see adds one entry under `## Unreleased` in
[CHANGELOG.md](CHANGELOG.md), one to three lines long. A longer explanation
belongs in the pull request description and, at release time, in the release
notes. Never add to a released `## X.Y.Z` section.

## Before you push

Before you open a Rust or C ABI pull request for review, run:

```
cargo fmt --all --check
bash scripts/ci-clippy.sh
cargo test
cargo test -p powerio-capi
```

CI denies clippy warnings and requires Rust code formatted for edition 2024.
The clippy script covers the same feature combinations CI uses, including the
Python extension and the optional C features.

During review, rerun the checks each change affects, and before you ask for
another review, make sure the checks cover the current diff. For a change to
prose only, run the checks under [Documentation prose](#documentation-prose)
and `bash scripts/terminology-gate.sh`; the compilation suites are needed
only when the change touches code examples or generated API files. List any
check you could not run and why.

`bash scripts/ci-mirror.sh` runs most of the Rust, Docs, and Python workflows
locally: the suites for each feature configuration CI tests, the terminology
and header gates, schema regeneration, packaging, the book, and the Python
tests. Run it before you mark a larger implementation change ready for
review. It leaves to CI the
MSRV build, `cargo deny`, Miri, the macOS, Windows, and FreeBSD jobs, and the
Julia binding, validation, PowSybl, and fuzz workflows.
[Testing and release checks](https://eigenergy.github.io/powerio/guide/contributor-workflow.html)
lists the extra checks for each kind of change.

For the Python bindings, build a wheel from the repository root with
`maturin build --release -o dist`, install it into a virtual environment, and
run `pytest python/tests`. Use the wheel rather than an editable install,
because the `powerio/` crate directory shadows an editable install when pytest
runs from the root.

CI is not the compiler. If your environment cannot build the workspace, for
example an agent that works only through a GitHub connector, open the pull
request as a draft, say so, and mark it ready once the checks pass somewhere.

### When CI fails for a reason outside your pull request

Some failures come from `main` or from outside the repository: a new RustSec
advisory against a locked dependency fails `cargo deny`, a dependency release
raises its minimum Rust version above the MSRV, a runner image changes. Check
whether the same job fails on `main` or on other open pull requests. If it
does, say so in one comment with a link to the issue that tracks it, and open
that issue if there is none. Do not fix it inside your pull request, and do
not open another pull request for it when one exists. Once the fix lands on
`main`, merge `main` into your branch.

The same holds for Dependabot. Comment on a failing Dependabot pull request
with what fails; do not open a pull request that replaces or repairs it.

## Coding agents

Agents are welcome, and much of PowerIO is written with them. Their output
follows every rule in this file, and these as well:

- The person who opens the pull request is its author. Read the whole diff
  before you ask for review, and be ready to answer for any line of it.
- Check the description against the diff. An agent's summary of its own work
  is often wrong about what it touched.
- Request a bot review (`@codex review`, Copilot, `@claude`) at most once
  after a substantive change. Bot reviews are advisory and replace none of
  the checks above.
- Point the agent at [AGENTS.md](AGENTS.md) for the repository facts and at
  this file for the process.

An agent makes code cheap to write and leaves it exactly as expensive to
review. The size, stack, and open pull request limits exist for that reason.

## Review and merge

- If a ready pull request has had no response for a week, comment on it once
  and mention @samtalki.
- The maintainer may push commits to your branch to finish it: a merge from
  `main`, review fixes, tests. On a fork, leave "Allow edits by maintainers"
  checked.
- The maintainer may fold your work into another pull request, with credit in
  the commit and the changelog (see [Contributor credit](#contributor-credit)),
  and says so on yours before closing it.
- Most pull requests are squash merged. A branch that carries commits from
  several people, such as one the maintainer finished, may be merged with a
  merge commit so that each author keeps their commits.
- Only maintainers apply the `release-blocker` and `semver-major` labels. Ask
  in a comment if you think one applies.
- Duplicate and superseded pull requests are closed with a link to the one
  that stays open.

### Pull requests from forks

- A first time contributor's CI waits until a maintainer approves the run.
- The conversion matrix report is posted as a comment only for branches in
  this repository. Run
  `cargo test -p powerio-cli --test conversion_matrix_report -- --nocapture`
  to see it locally.
- A PowerIO.jl companion in a fork is pinned by commit rather than found by
  branch name; see
  [Tandem changes with PowerIO.jl](#tandem-changes-with-poweriojl).

## Contributor credit

Record issue reports, reproductions, and proposals that lead to merged work in
[CONTRIBUTORS.md](CONTRIBUTORS.md). Name the concrete contribution and link both
the source issue and the implementing merged pull request or commit. An open
issue can qualify when part of its proposal has landed; state the implemented
part rather than implying that the whole issue is resolved.

Acknowledgment and commit coauthorship are different. Use a `Co-authored-by`
trailer when the commit incorporates the person's actual contribution,
including design or reproduction material, not merely because it adds their
name to the list. Use a verified account-associated name and email, preferring
the person's GitHub noreply address when appropriate. Do not rewrite published
history solely to add recognition.

When squash merging, preserve justified trailers in the final commit message,
after an empty line, and check the landed commit's attribution. A list entry or
a trailer alone does not guarantee every GitHub contributor display will show
the person; default-branch and account-association requirements also apply.
See GitHub's [coauthor instructions](https://docs.github.com/en/pull-requests/how-tos/commit-changes/creating-a-commit-with-multiple-authors)
and [repository contributors guidance](https://docs.github.com/en/repositories/viewing-activity-and-data-for-your-repository/viewing-a-projects-contributors).

## Rules every change follows

### Fidelity and numerical changes

The domain rules (bus ids, per unit conventions, taps, reference buses, DC
signs) are in [AGENTS.md](AGENTS.md). Three apply to every reader, writer,
and calculation:

- Nothing is dropped silently. Whatever the target cannot represent becomes a
  `Diagnostic`.
- A conversion refuses rather than writes an electrically invalid
  placeholder, such as a line with zero impedance.
- A change to numerical semantics comes with tests and a short note in code
  or docs saying why. A performance change comes with before and after
  measurements.

`powerio-cli/tests/conversion_matrix_report.rs` pins the level and finding
codes of every source and target pair in
`powerio-cli/tests/conversion_matrix.baseline`, one line per pair. An
intentional change regenerates that file with `POWERIO_MATRIX_BLESS=1` in the
same pull request, and the description lists the cells that changed and why.

### Rust API changes

A release line takes compatible fixes, performance work, and additive change;
a break in the public Rust API goes into the next minor release. The Semver
workflow runs `scripts/check-semver.sh` on every pull request: it compares
each publishable crate with cargo-semver-checks against the newest stable
release tag at or below the workspace version. A new public field on a struct
that is not `#[non_exhaustive]`, a changed signature, or a removed item fails
it. Add instead: a new function or options type beside the old one, or a new
variant on a `#[non_exhaustive]` enum. Leave the old item without
`#[deprecated]`, because CI asserts that the workspace carries none. A break
meant for the next minor carries the `semver-major` label, which turns the
failure into a warning that still lists every break; bumping the workspace
version to that minor passes on its own.

To run the check locally, install it with
`cargo install cargo-semver-checks --locked` and fetch the release tags from
this repository (`git fetch --tags`, or from `upstream` on a fork) before
`bash scripts/check-semver.sh`.

### PowerIO IR changes

The DTOs in `powerio/src/stored/dto.rs` define the IR document layout. Follow
the [schema compatibility rules](docs/schema/README.md#compatibility): the
document version and schema catalog identify the release, and published
snapshots keep their exact bytes. Within a release series, new structural
types, allowed names, and distinctly tagged alternatives can be added;
existing record layouts cannot gain arbitrary fields. Older readers refuse
types or names they do not implement.

The [schema update procedure](docs/schema/README.md#regenerating-the-current-schema)
lists the version constants and test paths to update. Regenerate the current
snapshot with
`cargo run -p powerio --example generate_schemas --features schema -- docs/schema`,
then run the frozen-schema and IR compatibility checks. Integer-version-2
documents from 0.11 remain readable; new 0.12 documents use a release string.

### C ABI changes

`powerio-capi/include/powerio.h` is generated, so do not edit it by hand.
After any change to a public `pio_*` function, regenerate it:

```
cbindgen --config powerio-capi/cbindgen.toml --crate powerio-capi --output powerio-capi/include/powerio.h
```

CI runs two header checks plus a C smoke test against the built library.
`scripts/capi-header-parity.sh` compares symbol names and runs in every feature
job. `scripts/capi-header-regen.sh` regenerates the header with cbindgen and
diffs it, which is what catches a reordered argument, a changed type, or a
changed struct field; it runs once.

Within a release series the C ABI only gains symbols: a program compiled
against the header of release X.Y.Z works with any library from the same
series at X.Y.Z or newer. `scripts/check-capi-header.py` compares the header
with the header of the newest release tag at or below the workspace version
and fails when a function, struct, opaque type, or `#define` of that header
is missing or declared differently. Add a new entry point or struct beside the
old one instead. A break that belongs in the next release series carries the
`semver-major` label, which turns the failure into a warning that still lists
every break, and needs a PowerIO.jl companion branch of the same name.


### Tandem changes with PowerIO.jl

The `Julia binding` CI job builds this repository's C ABI and runs PowerIO.jl's
test suite against it. It runs when a pull request touches the workspace
manifests, one of the library crates the C ABI builds from, or the companion
pin described below. A pull request that changes something the two
projects share (JSON shapes, schema versions, `pio_*` behavior) can fail that
job against PowerIO.jl `main`. When that happens, push a PowerIO.jl branch
with the same name as the powerio branch; the job tests against the companion
branch when one exists, and a stacked pull request falls back to its parent's
companion. A new `pio_*` entry point fails that job until the companion
branch calls it or lists it in PowerIO.jl's `gen/unbound_entry_points.txt`
with a reason. Open both pull requests and merge them in either order.

The job looks for companion branches only in `eigenergy/PowerIO.jl`. A pull
request can instead pin a reviewed PowerIO.jl commit, including one in a fork,
in `.github/powerio-jl-companion.json`: the `repository` (`owner/PowerIO.jl`),
the full 40 character `sha`, and the `pull_request` link to its
`eigenergy/PowerIO.jl` review. On pull requests the pin takes precedence over
branch discovery, and on pushes to `main` it is ignored. A pin that reaches
`main` still applies to every pull request opened from `main` after it, so
remove it once the PowerIO.jl pull request merges. Keep PowerIO.jl's test
assertions on the shared pieces at schema strength (same major, shape present)
rather than byte equality, so additive powerio changes do not fail the tandem
job.

### Test fixtures

Use the smallest fixture that exercises the behavior under test. A new fixture
larger than 100 KiB needs explicit maintainer approval for that exact file,
given after you have put its byte count, line count, source, and license in
the pull request. Approval of a feature or test plan is not approval to vendor
its input data. Do not commit material without a license that permits
redistribution, and record the license in the fixture directory, as the
`License.md` files under `tests/data/dist/` do.

When source fidelity is itself under test, vendor real cases from the upstream
projects (MATPOWER, pglib) rather than writing bespoke fixtures: record the
source URL, upstream commit, and license, then pin the fixture bytes. For
parser and problem assembly tests, prefer synthetic fixtures. Before you
commit a fixture, run `wc -lc` on it and look at the pull request diff
statistics.

### Naming

The [language API guide](https://eigenergy.github.io/powerio/guide/languages.html)
defines the public verbs. `parse` reads a grid exchange representation, `emit`
produces one, and `serialize` and `deserialize` read and write PowerIO IR.
Derived calculations use `calc_*`, and `to_*` is reserved for semantic
transformations.

### Text encoding

Use UTF-8 with LF line endings and no BOM. CI rejects a UTF-8 BOM in any
file, and cp1252 mojibake in any file outside `tests/data`, where vendored
fixtures keep their committed bytes exactly as they are. It also rejects a
path that Windows cannot check out, such as a file named after a reserved
device (`aux`, `con`, `nul`). If you work on Windows, configure your editor
accordingly.

### Documentation prose

Public documentation describes behavior, inputs, outputs, conventions, and
failure conditions before it gets into implementation detail. Keep sentences
about ownership, units, indices, feature gates, and errors short. Use these
terms consistently: module, value, network, calculation instance, solution,
operating point, source ID, dense index, and diagnostic code.

Define an architectural rule once and link to it from everywhere else. Keep
design debate, implementation history, and proposed APIs in issues. Remove
sentences that repeat a heading or add no technical information. Reviewers
enforce these rules as prose; the project does not use an AI detector or
phrase blacklist.

After changing public prose or examples, run `mdbook build docs`,
`mdbook test docs`, and
`RUSTDOCFLAGS="-D warnings" cargo doc --workspace --no-deps --all-features`;
CI documents with every feature on, so a doc comment behind a feature gate
can fail it while a default build passes. Regenerate the
committed schemas when their source rustdoc changes, and regenerate
`powerio.h` and run `scripts/capi-header-parity.sh` when C doc comments
change.

## Releasing

This section is for maintainers. A release is a version bump, a tag, and a
published draft. PowerIO.jl releases itself after each published release.

The release version lives in `[workspace.package]` and the workspace dependency
pins in `[workspace.dependencies]`. Update them together; the next Cargo command
updates `Cargo.lock`. Set `PIO_VERSION_MAJOR`, `PIO_VERSION_MINOR`, and
`PIO_VERSION_PATCH` in `powerio-capi/src/lib.rs` to the same release and
regenerate `powerio.h`; `scripts/check-release-versions.sh` checks both.
PowerIO.jl refuses a library from another release series, so a bump that
starts a new series also needs a PowerIO.jl companion branch of the same name
that regenerates `src/LibPowerIO.jl` from the new header; merge it before the
tag. Then:

1. Merge the bump with a `CHANGELOG.md` section headed exactly `## X.Y.Z`
   and release notes at `docs/release-notes/X.Y.Z.md` titled
   `# PowerIO X.Y.Z release notes`, and wait for main CI. Move every entry
   under `## Unreleased` into that section first; the tag workflow's
   `check-release-versions.sh --release` refuses a nonempty `## Unreleased`.
   `bash scripts/release-preflight.sh` fails on anything that still states
   the old version, such as the C ABI goldens under `tests/data/capi_matrix`.
2. Create an annotated `vX.Y.Z` tag on the tested main commit and push it.
   The release-binaries workflow tests PowerIO.jl `main` against the tagged
   library, checks the tag against the workspace version and that heading,
   and builds the C ABI tarballs. On each platform it then installs the
   tarball the way PowerIO.jl will after publication and runs the PowerIO.jl
   tests against it. Only then does it stage a draft GitHub release whose
   body is that section. If PowerIO.jl fails, merge the PowerIO.jl fix, then
   re-run the failed run. "Run workflow" builds and checks the tarballs but
   stages no draft.
3. Inspect the draft and its five binary assets, then publish the release.
   For API edits, address the draft by its release ID and include the exact
   `tag_name` and tested commit SHA as `target_commitish`, even when changing
   only the notes. A draft's `untagged-*` URL is not its release tag. Read back
   the same release ID, verify its `tag_name`, and confirm the annotated tag
   still resolves to the tested commit before publishing. The publication
   request must preserve these explicit tag and commit fields too.
   The release event fires the PyPI publish
   (python.yml), the crates.io publish (crates.yml: powerio-core,
   powerio-water, powerio-archive, powerio-tx, powerio-dist, powerio-tnd, powerio-prob, powerio-synth,
   powerio-matrix, powerio, and powerio-cli, in dependency order), and the
   npm publish (npm.yml: the `wasm-pack build --target web` output of
   `powerio-wasm`, the converter's build, as the npm package `powerio-wasm`).
   npm.yml runs `cargo test -p powerio-wasm` and refuses a package whose
   version is not the workspace version. All three deploy through reviewer
   protected environments (`pypi`, `crates-io`, and `npm`; the protection
   lives in the repo settings). A rerun skips the PyPI files, crates.io
   versions, and npm version that are already published, so it publishes
   only what is missing; it does not fix a publish that fails for a reason a
   rerun does not change.

   A crate's first version cannot use trusted publishing
   ([crates.io](https://blog.rust-lang.org/2025/07/11/crates-io-development-update-2025-07/)).
   For a release that adds a crate, run `scripts/release-verified.py` from a
   clean checkout of the tested main commit with `--bootstrap-crate <name>`,
   using your existing GitHub CLI login and local Cargo credentials. It waits
   for all nine main workflows on the pinned commit, the native packages and
   Julia checks. It stops with exit code 3 at the draft. Inspect the notes, tag
   and five archives before publishing in GitHub. Rerun the same pinned
   command to follow the protected crates.io, PyPI and npm jobs and verify
   their registry entries and Julia registration. If crates.io fails at the
   new crate after approval, the helper publishes only the named
   crate, checks the registry, and reruns the job to publish the rest. When a
   protected environment awaits approval, approve it in GitHub and rerun the
   same command; the helper never approves it. Afterwards configure the new
   crate's trusted publisher: owner `eigenergy`, repository `powerio`,
   workflow `crates.yml`, environment `crates-io`.

   npm has the same rule, and npm.yml publishes only through trusted
   publishing (OIDC, with provenance), never with a token. Until the
   `powerio-wasm` package exists, its publish job fails with a message that
   names `scripts/npm-bootstrap.sh`. Run `scripts/npm-bootstrap.sh vX.Y.Z`
   once, after npm.yml's build job has passed, with your own `npm login`. It
   downloads the tarball that job built (`--build` builds it from the tag
   instead), checks its name, version, license, and README, publishes it,
   and prints the trusted publisher to enter on npmjs.com: owner
   `eigenergy`, repository `powerio`, workflow `npm.yml`, environment `npm`.
   Rerun the failed job afterwards; it skips the published version.
4. Publishing also starts PowerIO.jl's "Release" workflow, which releases
   PowerIO.jl X.Y.Z with no PowerIO.jl change: it sets the version, pins the
   release tarballs in `Artifacts.toml`, runs the Julia tests against them,
   pushes the release commit, and requests registration in General. Julia
   release notes go under `## Unreleased` in PowerIO.jl's `CHANGELOG.md`.
   [PowerIO.jl's release section](https://github.com/eigenergy/PowerIO.jl/blob/main/CONTRIBUTING.md#releasing)
   covers a failed run and how to hold a release.

A breaking C ABI change starts a new release series; see
[C ABI changes](#c-abi-changes) above.

### Starting a release series

A release that starts a new series (0.12.0 after 0.11.x) has four more
steps around the ones above:

- Finish any pending patch release of the previous series first, including
  its PowerIO.jl artifact tests and registration, so that patch's Julia
  follow-up is not built against the new C ABI.
- Check that the `CHANGELOG.md` breaking list and the migration guide name
  every Rust API break. On a new series `scripts/check-semver.sh` runs a
  second, non-failing pass with the minor rules that lists the breaks against
  the previous series, since cargo-semver-checks skips every lint for what it
  sees as a major change. It does not see every break, such as a return type
  that changed from `impl Iterator` to `Vec`, so read the public diff too.
- Merge the PowerIO.jl companion branch with a merge commit before the tag.
  Its `main` must read the new C ABI before the tag workflow tests it against
  the tagged library.
- Merge the release pull request into `main` with a merge commit, so the pull
  requests whose heads are its ancestors are recorded as merged with their
  authors. Wait for checks on both resulting `main` commits; if Julia's source
  check ran against the older Rust `main`, rerun it after the Rust merge.

### Prereleases

PowerIO releases final versions. When a prerelease is ever wanted, it follows
Cargo's conventions:

- The workspace version carries the suffix (`1.0.0-rc.1`), and every
  intra-workspace requirement in `[workspace.dependencies]` pins it exactly
  (`version = "=1.0.0-rc.1"`). A caret requirement on a prerelease also
  matches later prereleases and the final release, so a published prerelease
  could resolve to sibling crates from another build.
  `scripts/check-release-versions.sh` requires the exact pin for a prerelease
  and the caret requirement otherwise.
- The numbers a consumer compares state the core release (`1.0.0`): the
  PowerIO IR schema directory and `IR_VERSION`, `PIO_VERSION_*`, and the C
  header. The crate versions, `pio_version()`, and the Python version (which
  maturin writes in its PEP 440 form, `1.0.0rc1`) carry the suffix.
- Its `CHANGELOG.md` section, release notes, and tag name the prerelease
  (`## 1.0.0-rc.1`, `docs/release-notes/1.0.0-rc.1.md`, `v1.0.0-rc.1`), and
  its GitHub release is published with **Set as a pre-release** checked.
- The release event does not publish a GitHub prerelease anywhere else:
  crates.yml and python.yml skip crates.io and PyPI, and notify-powerio-jl.yml
  does not start PowerIO.jl's Release workflow. Publishing a prerelease to
  crates.io or PyPI is a deliberate maintainer decision for that prerelease,
  not a side effect of the tag; a published version cannot be withdrawn, only
  yanked. The workflows' manual-dispatch recovery paths also refuse a
  prerelease, so publishing one is a manual step outside the workflows,
  crate by crate in the crates.yml order.
- The final release is a new version and tag. Drop the suffix, return the
  intra-workspace requirements to caret, fold the prerelease's changelog
  section into the release's, and follow the release steps above. Never move a
  prerelease tag or turn its GitHub release into a stable one. A further
  prerelease takes the next number (`1.0.0-rc.2`).
