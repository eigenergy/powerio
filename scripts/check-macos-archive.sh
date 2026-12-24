#!/usr/bin/env bash
# Run on a fresh Mac after downloading the final tarball, before Julia installs it.
set -euo pipefail
platform=$1
case "$platform" in
    aarch64-apple-darwin) cpu=arm64 ;;
    x86_64-apple-darwin) cpu=x86_64 ;;
    *) echo "Unexpected platform $platform" >&2; exit 1 ;;
esac

version=$(awk -F'"' '/^version = / {print $2; exit}' Cargo.toml)
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
tar -xzf "release-assets/libpowerio_capi.$platform.tar.gz" -C "$work"
lib=libpowerio_capi.dylib
id="@rpath/$lib"
codesign --verify --strict "$work/lib/$lib"
otool -D "$work/lib/$lib" | grep -Fx "$id"

# Link outside the build tree and move the whole installation before running.
link_client() {
    cc -arch "$cpu" -DPIO_MATRIX -DPIO_GRIDFM -DPIO_DIST -DPIO_PROB \
        "$@" powerio-capi/examples/release_smoke.c -Wl,-rpath,@executable_path/lib
}

link_client -I "$work/include" -L "$work/lib" -lpowerio_capi -o "$work/current"
clients=(current)
# A patch must still work for a client built with the preceding release header.
core=${version%%-*}
patch=${core##*.}
if (( patch > 0 )); then
    prior="v${core%.*}.$((patch - 1))"
    git fetch --no-tags --depth=1 origin "refs/tags/$prior"
    mkdir "$work/previous"
    git show FETCH_HEAD:powerio-capi/include/powerio.h > "$work/previous/powerio.h"
    link_client -DPIO_PREVIOUS_HEADER -I "$work/previous" -L "$work/lib" \
        -lpowerio_capi -o "$work/legacy"
    clients+=(legacy)
fi

# Reproduce the old failure on a private copy. An rpath must not rescue a
# client that recorded the absent builder's absolute install name.
mkdir "$work/builder"
absolute="$work/builder/$lib"
cp "$work/lib/$lib" "$absolute"
install_name_tool -id "$absolute" "$absolute"
codesign --force --sign - "$absolute"
link_client -I "$work/include" "$absolute" -o "$work/control"
otool -L "$work/control" | grep -F "$absolute ("
mv "$work/builder" "$work/removed"
mkdir "$work/moved"
mv "$work/lib" "$work/current" "$work/control" "$work/moved/"
if [[ -f "$work/legacy" ]]; then mv "$work/legacy" "$work/moved/"; fi
cd "$work/moved"
ulimit -c 0
if env -i /usr/bin/arch "-$cpu" ./control "$version" >control.log 2>&1; then
    echo "Absolute-path control unexpectedly loaded" >&2
    exit 1
fi
grep -F "Library not loaded: $absolute" control.log
for client in "${clients[@]}"; do
    otool -L "$client" | awk '{print $1}' | grep -Fx "$id"
    env -i /usr/bin/arch "-$cpu" "./$client" "$version"
done
