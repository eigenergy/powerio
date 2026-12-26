#!/usr/bin/env bash
# One checked source of truth for the release feature set: every workflow and
# script that names the set must quote .github/release-features exactly, the
# capi manifest must declare each member, and no location may still name the
# retired pkg feature.
set -euo pipefail
cd "$(dirname "$0")/.."

expected=$(tr -d '[:space:]' < .github/release-features)
if [ -z "$expected" ]; then
    echo "empty .github/release-features" >&2
    exit 1
fi

# Every literal feature list in workflows and scripts must be the expected set.
lists=$(grep -rhoE -- '--features [a-z,]+' .github/workflows scripts \
    | sed 's/--features //' | grep ',' | sort -u || true)
for found in $lists; do
    if [ "$found" != "$expected" ]; then
        echo "a workflow or script names the feature set \"$found\"; .github/release-features says \"$expected\"" >&2
        exit 1
    fi
done

# The manifest must declare each member.
for feature in ${expected//,/ }; do
    if ! grep -qE "^$feature = " powerio-capi/Cargo.toml; then
        echo "powerio-capi/Cargo.toml does not declare feature $feature" >&2
        exit 1
    fi
done

# The Linux, macOS and Windows release smoke test steps each need a properly
# prefixed preprocessor define per release feature (PIO_<FEATURE>), or the
# packaged binary is smoke tested against the wrong build.
linux_defs=$(grep -oE 'defs=\([^)]*\)' .github/workflows/release-binaries.yml | head -1)
win_defs=$(grep -oE '\$defines = @\([^)]*\)' .github/workflows/release-binaries.yml | head -1)
mac_defs=$(grep -E '^[[:space:]]+cc -arch ' scripts/check-macos-archive.sh)
if [ -z "$linux_defs" ] || [ -z "$win_defs" ] || [ -z "$mac_defs" ]; then
    echo "could not find all three release smoke test define lists" >&2
    exit 1
fi
for feature in ${expected//,/ }; do
    define="PIO_$(printf '%s' "$feature" | tr '[:lower:]' '[:upper:]')"
    case "$linux_defs" in
        *"-D$define"*) ;;
        *) echo "release-binaries.yml's Linux smoke test defines are missing -D$define" >&2; exit 1 ;;
    esac
    case " $mac_defs " in
        *" -D$define "*) ;;
        *) echo "check-macos-archive.sh is missing -D$define" >&2; exit 1 ;;
    esac
    case "$win_defs" in
        *"'/D$define'"*) ;;
        *) echo "release-binaries.yml's Windows smoke test defines are missing '/D$define'" >&2; exit 1 ;;
    esac
done

# The retired pkg feature and its define must not survive anywhere a release
# path reads.
if grep -rn 'PIO_PKG' .github/workflows scripts | grep -v 'check-release-features'; then
    echo "a release path still names the retired pkg define" >&2
    exit 1
fi

echo "release feature set OK: $expected"
