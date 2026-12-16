#!/usr/bin/env bash
# The Linux side of rust.yml, docs.yml, and python.yml, in the same feature
# combinations. docs/src/contributor-workflow.md lists what stays CI only.
#
# `cargo test --workspace` is not this: Cargo unifies features across the
# workspace, so it tests one configuration. powerio-cli turns gridfm on in the
# facade and matrix crates, so no build without it is checked, and nothing
# turns on the facade's matrix feature or the C ABI's gridfm feature. It builds
# powerio-capi with default features only, so the C ABI release-feature
# diagnostic tests are skipped, and it does not test each crate's opt-in
# features in isolation. The commands below exercise each configuration CI
# supports, minimal builds included. `--workspace` also selects powerio-py,
# which needs a Python installation to build.
set -euo pipefail
cd "$(dirname "$0")/.."

run() { echo "=== $* ==="; "$@"; }

run cargo fmt --all --check
run ./scripts/ci-clippy.sh
run bash scripts/terminology-gate.sh
run bash scripts/deprecated-inventory.sh --assert-empty
run ./scripts/capi-header-parity.sh
POWERIO_JL_OPTIONAL=1 run bash scripts/check-capi.sh
run bash scripts/check-value-types.sh
run bash scripts/check-diagnostic-parity.sh
run python3 scripts/capi-doc-integrity.py
run python3 scripts/check-doc-symbols.py
run python3 scripts/check-architecture-map.py
run ./scripts/capi-header-regen.sh

# A Windows editor has twice corrupted text in a PR: a UTF-8 BOM, and UTF-8
# re-read as cp1252. tests/data is exempt; vendored fixtures keep their bytes.
echo "=== encoding ==="
if git grep -Iln $'\xef\xbb\xbf' -- .; then
  echo "UTF-8 BOM found in the files above" >&2; exit 1
fi
if git grep -Iln $'\xc3\xa2' -- ':!tests/data'; then
  echo "mojibake found in the files above" >&2; exit 1
fi

# The build job documents the workspace under -D warnings, so a doc comment can
# fail CI while every test passes. An intra-doc link from a public item to a
# private one is the easy way to do it. --all-features, matching docs.yml: a
# doc comment behind an opt-in feature is unreachable without it.
RUSTDOCFLAGS="-D warnings" run cargo doc --workspace --no-deps --all-features

# powerio-prob sits below the matrix crate: it may reach the model crates
# (crate_graph.rs states and tests the whole layout) but never powerio-matrix.
# Spelled as if/exit because a `!`-prefixed pipeline never trips errexit,
# which left the old spelling decorative.
echo "=== dependency boundaries ==="
cargo check -q -p powerio-prob --no-default-features
if cargo tree -p powerio-prob --no-default-features --edges normal | grep -q powerio-matrix; then
  echo "error: powerio-prob reaches powerio-matrix" >&2; exit 1
fi

# The parser crates have to stay free of anything that needs an OS, so the
# readers can run in a browser. Skipped rather than failing when the target
# is not installed (rustup target add wasm32-unknown-unknown).
if rustup target list --installed 2>/dev/null | grep -qx wasm32-unknown-unknown; then
  run cargo check --target wasm32-unknown-unknown -p powerio -p powerio-tx -p powerio-dist \
      -p powerio-core -p powerio-archive -p powerio-prob -p powerio-matrix
  run cargo check --target wasm32-unknown-unknown -p powerio --features matrix
  # Without the default-on sincal feature the facade must build with no C
  # compiler, so SQLite may not appear in that dependency graph. Package names
  # are matched at the start of each `--prefix none` line, so a checkout path
  # cannot match; capturing the tree first keeps a cargo failure fatal and
  # leaves no pipe for grep to close early under pipefail.
  run cargo check --target wasm32-unknown-unknown -p powerio-tx -p powerio-dist --no-default-features
  run cargo check --target wasm32-unknown-unknown -p powerio --no-default-features
  run cargo check --target wasm32-unknown-unknown -p powerio --no-default-features --features matrix
  run cargo check --target wasm32-unknown-unknown -p powerio --no-default-features --features schema
  tree=$(cargo tree --target wasm32-unknown-unknown -p powerio --no-default-features --features matrix \
      --edges normal,build --prefix none)
  if grep -E '^(rusqlite|libsqlite3-sys|sqlite-wasm-rs) ' <<<"$tree"; then
    echo "error: powerio without the sincal feature still reaches SQLite" >&2; exit 1
  fi
else
  echo "=== skipped: wasm32-unknown-unknown target not installed ==="
fi

# semver.yml compares the C header with the latest release header. A pull
# request labeled semver-major may break it there; BREAK_ALLOWED=true stands
# in for the label here. Status 2 (no baseline tag) always fails.
run python3 scripts/check-capi-header.py --self-test
echo "=== python3 scripts/check-capi-header.py ==="
header_status=0
python3 scripts/check-capi-header.py || header_status=$?
if [ "$header_status" -ne 0 ]; then
  if [ "$header_status" -eq 1 ] && [ "${BREAK_ALLOWED:-false}" = true ]; then
    echo "the C ABI breaks above are accepted by BREAK_ALLOWED=true"
  else
    exit "$header_status"
  fi
fi

# semver.yml compares the public Rust API with the latest release. Skipped
# rather than failing when cargo-semver-checks is absent
# (cargo install cargo-semver-checks --locked).
if cargo semver-checks --version >/dev/null 2>&1; then
  run bash scripts/check-semver.sh
else
  echo "=== skipped: cargo-semver-checks not installed ==="
fi

run cargo test -p powerio -p powerio-tx -p powerio-core -p powerio-archive -p powerio-synth -p powerio-water -p powerio-matrix -p powerio-prob -p powerio-cli \
    -p powerio-capi -p powerio-dist -p powerio-tnd -p powerio-study
run cargo test -p powerio --features matrix
run cargo test -p powerio --features gridfm
run cargo test -p powerio-matrix --features gridfm
run cargo test -p powerio -p powerio-tx -p powerio-dist -p powerio-tnd --no-default-features

# The three powerio-capi combinations rust.yml builds.
run cargo test -p powerio-capi --no-default-features
run cargo test -p powerio-capi --features dist
run cargo test -p powerio-capi --features matrix,gridfm,dist,prob

# The C smoke test and the C++ header check, in the two configurations that
# exercise the most surface. `cargo test` compiles neither, so a stale
# assertion in either reaches CI intact.
smoke_dir=$(mktemp -d)
trap 'rm -rf "$smoke_dir"' EXIT
lib_path_var=DYLD_LIBRARY_PATH
[ "$(uname -s)" = "Linux" ] && lib_path_var=LD_LIBRARY_PATH

run cargo build -q -p powerio-capi --release --features dist
cc -I powerio-capi/include powerio-capi/examples/smoke.c \
   -L target/release -lpowerio_capi -o "$smoke_dir/smoke_dist"
run env "$lib_path_var=target/release" "$smoke_dir/smoke_dist" tests/data/case9.m
c++ -std=c++17 -I powerio-capi/include powerio-capi/examples/header_cpp.cpp \
   -L target/release -lpowerio_capi -o "$smoke_dir/header_cpp_dist"
run env "$lib_path_var=target/release" "$smoke_dir/header_cpp_dist"

run cargo build -q -p powerio-capi --release --features matrix,gridfm,dist,prob
cc -DPIO_GRIDFM \
   -I powerio-capi/include powerio-capi/examples/smoke.c \
   -L target/release -lpowerio_capi -o "$smoke_dir/smoke_release"
c++ -std=c++17 -DPIO_GRIDFM \
   -I powerio-capi/include powerio-capi/examples/header_cpp.cpp \
   -L target/release -lpowerio_capi -o "$smoke_dir/header_cpp_release"
run env "$lib_path_var=target/release" "$smoke_dir/header_cpp_release"
run cargo run -q -p powerio-cli -- gridfm tests/data/case9.m -o "$smoke_dir/gridfm"
run env "$lib_path_var=target/release" "$smoke_dir/smoke_release" \
    tests/data/case9.m "$smoke_dir/gridfm/case9/raw"

# The generated schema must already match what the example emits. Checked with
# `git status --porcelain`, which also sees the new directory a version bump
# creates; a diff of tracked files would report nothing while it goes
# uncommitted.
run cargo run -q -p powerio --example generate_schemas --features schema -- docs/schema
if [ -n "$(git status --porcelain -- docs/schema)" ]; then
  git status --porcelain -- docs/schema
  echo "error: docs/schema is stale; commit the regenerated files" >&2
  exit 1
fi

# Every shipped example compiles and the self-contained ones run, the BMOPF
# example document check included.
run bash scripts/check-examples.sh

# crates.yml packages every publishable crate and audits each archive for the
# license files a published crate must carry. The verify builds compile the freshly packaged siblings from cargo's overlay
# registry, whose unpacks carry fixed tarball timestamps: a stale unpack or a
# stale compiled artifact of the same name and version is fingerprint valid
# forever and shadows new API with errors that do not exist in the tree. Give
# the package check its own Cargo home and build directory. The check must not
# delete entries from a developer's shared Cargo cache.
package_cargo_home=$(mktemp -d)
rm -rf target/package-verify
run env CARGO_HOME="$package_cargo_home" CARGO_TARGET_DIR=target/package-verify \
    cargo package --workspace --exclude powerio-capi --exclude powerio-py --exclude powerio-study --allow-dirty
run python3 scripts/audit-release-archives.py target/package-verify/package/*.crate
run bash scripts/check-release-versions.sh

# fuzz.yml builds the detached fuzz workspace with cargo-fuzz on nightly; a
# plain check catches source breakage (a renamed entry point, a moved type)
# without either.
run cargo check --manifest-path fuzz/Cargo.toml

# docs.yml runs both, and neither is reachable from cargo: an unannotated code
# fence in the book is compiled as a Rust doctest, so a naming pattern or a
# shell snippet fails a job nothing else here covers. Skipped when mdbook is
# absent rather than failing a run that is otherwise complete.
if command -v mdbook >/dev/null 2>&1; then
  run mdbook build docs --dest-dir target/doc/guide
  run mdbook test docs
else
  echo "=== skipped: mdbook not installed (cargo install mdbook) ==="
fi

# python.yml's quality and test lanes: ruff and mypy over the wrapper,
# stubtest comparing the public stubs against the built extension, and the
# suite itself. One throwaway venv, the same wheel a user builds. stubtest
# runs from an empty directory so mypy sees the package once.
PYVENV=target/ci-mirror-py
# The mcp extra (and so the mypy pass over the server) needs python >= 3.10;
# a stock macOS python3 is 3.9, so take the newest interpreter present.
PYBIN=$(command -v python3.13 || command -v python3.12 || command -v python3.11 || command -v python3.10 || command -v python3)
run "$PYBIN" -m venv "$PYVENV"
run "$PYVENV/bin/pip" -q install '.[all,mcp]' ruff mypy pytest
run "$PYVENV/bin/ruff" check --no-fix .
run "$PYVENV/bin/python" -m mypy python/powerio
STUBDIR=$(mktemp -d)
echo "=== stubtest ==="
(cd "$STUBDIR" && exec "$OLDPWD/$PYVENV/bin/python" -m mypy.stubtest powerio \
    --mypy-config-file "$OLDPWD/mypy.ini" \
    --ignore-missing-stub \
    --allowlist "$OLDPWD/python/stubtest_allowlist.txt")
run "$PYVENV/bin/python" -m pytest python/tests -q

echo "=== all green ==="
