#!/usr/bin/env python3
"""Inventory third-party types and traits in the published Rust libraries."""

import argparse
import difflib
import json
import subprocess
import sys
import tomllib
from collections import defaultdict
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
DOCUMENT = ROOT / "docs/src/known-limits.md"
START = "<!-- public-dependencies:start -->"
END = "<!-- public-dependencies:end -->"
BUILTINS = {"alloc", "core", "proc_macro", "std", "test"}


def paths(value):
    # rustdoc gives both resolved paths and use items an item ID. An item's
    # docs, links, attributes and source text are deliberately outside inner.
    if isinstance(value, list):
        for child in value:
            yield from paths(child)
    elif isinstance(value, dict):
        if value.get("id") is not None and ("path" in value or "is_glob" in value):
            yield str(value["id"])
        for child in value.values():
            yield from paths(child)


def dependencies(document, workspace):
    if document["format_version"] != 61 or document["includes_private"]:
        raise ValueError(
            "Expected public rustdoc JSON v61. Use the documented nightly."
        )
    # rustdoc also lists auto traits and blanket implementations inherited
    # from dependencies. Their methods have separate entries in the index.
    skip = set()
    for key, item in document["index"].items():
        impl = item["inner"].get("impl")
        if impl and (
            item["crate_id"] != 0
            or impl["is_synthetic"]
            or impl["blanket_impl"] is not None
        ):
            skip.add(key)
            skip.update(map(str, impl["items"]))

    result = set()
    for key, item in document["index"].items():
        if key in skip or item["crate_id"] != 0:
            continue
        for target in paths(item["inner"]):
            entry = document["paths"].get(target)
            if not entry or not entry["crate_id"]:
                continue
            crate, *tail = entry["path"]
            if crate not in BUILTINS and crate not in workspace:
                result.add((crate, "::".join(tail)))
    return result


def versions():
    # Review a change of compatible series even if the dependency keeps
    # exactly the same crate and type names.
    series = defaultdict(set)
    for package in tomllib.loads((ROOT / "Cargo.lock").read_text())["package"]:
        major, minor, patch = (
            package["version"].partition("+")[0].partition("-")[0].split(".")
        )
        number = (
            major if major != "0" else f"0.{minor}" if minor != "0" else f"0.0.{patch}"
        )
        series[package["name"].replace("-", "_")].add(number)
    return series


def table(rows):
    lines = [
        "| Rustdoc crate | Cargo series | Public paths | Defining PowerIO libraries |",
        "| --- | --- | --- | --- |",
    ]
    series = versions()
    for (crate, owners), types in sorted(rows.items()):
        (version,) = series[crate]  # Ambiguous or missing series requires review.
        names = ", ".join(f"`{name}`" for name in sorted(types))
        crates = ", ".join(f"`{owner}`" for owner in owners)
        lines.append(f"| `{crate}` | {version} | {names} | {crates} |")
    return "\n".join(lines)


def inventory(metadata, rustdoc):
    libraries = {
        package["name"]: target["name"]
        for package in metadata["packages"]
        if package["id"] in metadata["workspace_members"] and package["publish"] != []
        for target in package["targets"]
        if "lib" in target["kind"]
    }
    if not libraries:
        raise ValueError("No published libraries found")
    exposed = defaultdict(list)
    for package, library in sorted(libraries.items()):
        if rustdoc is None:
            subprocess.run(
                [
                    "cargo",
                    "rustdoc",
                    "--locked",
                    "--lib",
                    "--all-features",
                    "-p",
                    package,
                    "--",
                    "-Z",
                    "unstable-options",
                    "--output-format",
                    "json",
                ],
                cwd=ROOT,
                check=True,
            )
        directory = rustdoc or Path(metadata["target_directory"]) / "doc"
        with (directory / f"{library}.json").open() as source:
            for path in dependencies(json.load(source), set(libraries.values())):
                exposed[path].append(package)
    rows = defaultdict(list)
    for (crate, path), owners in exposed.items():
        rows[crate, tuple(owners)].append(path)
    return table(rows)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument(
        "--write", action="store_true", help="update the guide after reviewing changes"
    )
    parser.add_argument(
        "--from-dir",
        type=Path,
        help="reuse existing all-feature rustdoc JSON for testing",
    )
    args = parser.parse_args()
    metadata = json.loads(
        subprocess.check_output(
            ["cargo", "metadata", "--no-deps", "--locked", "--format-version", "1"],
            cwd=ROOT,
        )
    )
    generated = inventory(metadata, args.from_dir)
    old = DOCUMENT.read_text()
    before, rest = old.split(START)
    _, after = rest.split(END)
    new = before + START + "\n" + generated + "\n" + END + after
    if args.write:
        DOCUMENT.write_text(new)
    elif old != new:
        sys.stderr.writelines(
            difflib.unified_diff(
                old.splitlines(True),
                new.splitlines(True),
                "reviewed inventory",
                "current signatures",
            )
        )
        raise SystemExit(
            "Review changed public dependencies before running with --write."
        )
    print("Rust public dependencies match the guide")


if __name__ == "__main__":
    main()
