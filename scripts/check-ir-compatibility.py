"""Check that this build reads the PowerIO IR documents published 0.11
releases wrote, and the documents of its own release series.

Each --legacy-package is a directory holding one published 0.11 wheel's
`powerio` package. The script runs it in a subprocess (--write), where it
refuses a document this build wrote with READ.MODULE.UNSUPPORTED rather than
misreading it, and writes one document per structural type that release
writes. The installed build then reads every document: it accepts the
integer version 2, and the value it writes back is the one the 0.11 release
wrote.

Each --series-package runs a published 0.12 wheel on shared electrical
fixtures. Both readers must preserve the complete value the other wrote.
"""

import argparse
import copy
import io
import json
import os
import re
import subprocess
import sys
import tempfile
from pathlib import Path

import powerio

ROOT = Path(__file__).resolve().parents[1]
FIXTURE = ROOT / "tests/data/dist/micro/lindist3flow-solution.pio.json"
CONTINGENCY = ROOT / "tests/data/psse/contingency"
# This build's document, beside the ones the 0.11 package writes; the
# extension keeps it out of their `*.json` glob.
CURRENT = "current.pio.txt"


def release(text: str) -> tuple:
    """MAJOR.MINOR.PATCH: three numbers without leading zeros or a suffix."""
    match = re.fullmatch(r"(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)", text)
    assert match is not None, text
    return tuple(int(part) for part in match.groups())


def write_with_legacy(directory: Path) -> None:
    """Under a 0.11 package, refuse this build's document, then write one
    document per structural type."""
    legacy = release(powerio.__version__)
    assert legacy[:2] == (0, 11), powerio.__version__
    current = (directory / CURRENT).read_text()
    try:
        powerio.deserialize(io.StringIO(current))
    except powerio.PowerIOError as error:
        assert error.code == "READ.MODULE.UNSUPPORTED", error
    else:
        version = json.loads(current)["version"]
        raise AssertionError(f"{powerio.__version__} read a version {version!r} document")
    balanced = powerio.parse(ROOT / "tests/data/case9.m")
    document = json.loads(FIXTURE.read_text())
    network = document["value"]["data"]["instance"]["base"]["network"]
    document["value"] = {"type": "powerio.MulticonductorNetwork", "data": network}
    multiconductor = powerio.deserialize(io.StringIO(json.dumps(document)))
    # Each module with the first 0.11 release that writes its type.
    builders = [
        ("0.11.0", lambda: balanced),
        ("0.11.0", lambda: balanced.to_dc_pf_instance()),
        ("0.11.0", lambda: balanced.to_ac_pf_instance()),
        ("0.11.0", lambda: balanced.to_dc_opf_instance()),
        ("0.11.0", lambda: balanced.to_ac_opf_instance()),
        ("0.11.0", lambda: multiconductor),
        ("0.11.0", lambda: multiconductor.to_mc_ac_pf_instance()),
        ("0.11.0", lambda: multiconductor.to_mc_ac_opf_instance()),
        ("0.11.1", lambda: multiconductor.to_lindist3flow_opf_instance()),
        ("0.11.1", lambda: powerio.deserialize(FIXTURE)),
        ("0.11.3", lambda: powerio.parse(CONTINGENCY / "psse35_generated.con")),
        ("0.11.3", lambda: powerio.parse(CONTINGENCY / "psse35_area.sub")),
        ("0.11.3", lambda: powerio.parse(CONTINGENCY / "generated.mon")),
        ("0.11.4", lambda: multiconductor.to_lindist3flow_pf_instance()),
        ("0.11.7", lambda: balanced.to_ac_ots_instance()),
    ]
    for index, (first, build) in enumerate(builders):
        if legacy >= release(first):
            text = powerio.serialize(build()).text
            (directory / f"{index:02}.json").write_text(text)
    for case in ("case14", "t_case9_dcline"):
        module = powerio.parse(ROOT / f"tests/data/{case}.m")
        (directory / f"{case}.json").write_text(powerio.serialize(module).text)


def numeric_ratings(value: dict) -> dict:
    """Expected 0.12 spelling of 0.11's zero-as-no-bound ratings.

    Visit only the typed balanced networks exercised below, never arbitrary
    extras or similarly named fields in distribution networks.
    """
    expected = copy.deepcopy(value)
    paths = {
        "powerio.BalancedNetwork": (),
        "powerio.DcPfInstance": ("network",),
        "powerio.AcPfInstance": ("network",),
        "powerio.DcOpfInstance": ("network",),
        "powerio.AcOpfInstance": ("network",),
        "powerio.AcOtsInstance": ("base", "network"),
    }
    if value["type"] not in paths:
        return expected
    network = expected["data"]
    for field in paths[value["type"]]:
        network = network[field]
    records = list(network["branches"])
    for transformer in network.get("transformers_3w", []):
        if transformer.get("type") == "powerio.PartialTransformer3W":
            transformer = transformer["value"]
        records.extend(transformer["windings"])
        for sets in transformer["extras"].get("winding_rating_sets", []):
            for rating in sets:
                if rating["rate_mva"] == 0:
                    rating["rate_mva"] = "Infinity"
    for row in records:
        for field in ("rate_a", "rate_b", "rate_c"):
            if row[field] == 0:
                row[field] = "Infinity"
        for rating in row.get("rating_sets", []):
            if rating["rate_mva"] == 0:
                rating["rate_mva"] = "Infinity"
    return expected


def read_legacy_documents(legacy_package: Path) -> None:
    """Read with this build what one 0.11 package writes."""
    with tempfile.TemporaryDirectory(prefix="powerio-ir-0.11-") as temporary:
        directory = Path(temporary)
        current = powerio.serialize(powerio.parse(ROOT / "tests/data/case9.m")).text
        (directory / CURRENT).write_text(current)
        environment = dict(os.environ, PYTHONPATH=str(legacy_package.resolve()))
        subprocess.run(
            [sys.executable, str(Path(__file__).resolve()), "--write", str(directory)],
            env=environment,
            cwd=directory,
            check=True,
        )
        types = set()
        for path in sorted(directory.glob("*.json")):
            document = json.loads(path.read_text())
            assert document["version"] == 2, path
            module = powerio.deserialize(path)
            rewritten = json.loads(powerio.serialize(module).text)
            assert rewritten["version"] == powerio.versions()["powerio_ir"]["version"]
            assert rewritten["value"] == numeric_ratings(document["value"]), document["value"]["type"]
            types.add(document["value"]["type"])
        assert len(types) >= 8, sorted(types)
        # The parsed case comes first; its producer is the 0.11 release.
        producer = json.loads((directory / "00.json").read_text())["producer"]
    print(
        f"PowerIO IR compatibility: read {len(types)} structural types "
        f"from {legacy_package.name} ({producer['name']} {producer['version']}), "
        "which refuses this build's documents"
    )


CASES = ("case9", "case14", "t_case9_dcline")


def write_cases(directory: Path, writer: str) -> None:
    for case in CASES:
        module = powerio.parse(ROOT / f"tests/data/{case}.m")
        text = powerio.serialize(module).text
        (directory / f"{writer}-{case}.json").write_text(text)


def compare_cases(directory: Path, writer: str) -> None:
    for case in CASES:
        original = directory / f"{writer}-{case}.json"
        document = json.loads(original.read_text())
        if writer != "candidate":
            assert document["version"] == writer, case
        restored = powerio.deserialize(original)
        actual = json.loads(powerio.serialize(restored).text)["value"]
        if actual != document["value"]:
            raise AssertionError(f"{powerio.__version__} changed {case} from {writer}")


def check_published_series(version: str, package: Path) -> None:
    """Check demand, bus identities, generator costs, HVDC and numeric ratings."""
    assert release(version)[:2] == (0, 12), version
    with tempfile.TemporaryDirectory(prefix="powerio-ir-series-") as tmp:
        directory = Path(tmp)
        write_cases(directory, "candidate")
        subprocess.run(
            [sys.executable, str(Path(__file__).resolve()), "--exchange", str(directory), version],
            env=dict(os.environ, PYTHONPATH=str(package.resolve())),
            cwd=directory,
            check=True,
        )
        compare_cases(directory, version)
    print(f"IR {version} preserved all {len(CASES)} electrical cases in both directions")


def check_release_series() -> None:
    """This build writes its release and reads its own release series."""
    stated = powerio.versions()["powerio_ir"]
    current = stated["version"]
    assert stated["schema"] == "pio-ir" and isinstance(current, str), stated
    major, minor, patch = release(current)
    document = json.loads(powerio.serialize(powerio.parse(ROOT / "tests/data/case9.m")).text)
    assert document["version"] == current, document["version"]
    if major == 0:
        later, next_series = f"0.{minor}.{patch + 7}", f"0.{minor + 1}.0"
    else:
        later, next_series = f"{major}.{minor + 1}.0", f"{major + 1}.0.0"
    document["version"] = later
    module = powerio.deserialize(io.StringIO(json.dumps(document)))
    assert json.loads(powerio.serialize(module).text)["value"] == document["value"]
    document["version"] = next_series
    try:
        powerio.deserialize(io.StringIO(json.dumps(document)))
    except powerio.PowerIOError as error:
        assert error.code == "READ.MODULE.UNSUPPORTED", error
        assert "upgrade PowerIO" in str(error), error
    else:
        raise AssertionError(f"{current} read a {next_series} document")
    print(f"PowerIO IR {current}: reads {later} and refuses {next_series}")


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--legacy-package", type=Path, action="append", default=[])
    parser.add_argument(
        "--series-package", nargs=2, metavar=("VERSION", "DIRECTORY"), action="append", default=[]
    )
    modes = parser.add_mutually_exclusive_group()
    modes.add_argument("--write", type=Path, help=argparse.SUPPRESS)
    modes.add_argument("--exchange", nargs=2, help=argparse.SUPPRESS)
    arguments = parser.parse_args()
    if arguments.write is not None:
        write_with_legacy(arguments.write)
        return
    if arguments.exchange is not None:
        directory, version = arguments.exchange
        assert powerio.__version__ == version, (powerio.__version__, version)
        package = Path(os.environ["PYTHONPATH"]).resolve()
        assert Path(powerio.__file__).resolve().is_relative_to(package), powerio.__file__
        compare_cases(Path(directory), "candidate")
        write_cases(Path(directory), version)
        return
    if not (arguments.legacy_package or arguments.series_package):
        parser.error("supply a published --legacy-package or --series-package")
    check_release_series()
    for version, package in arguments.series_package:
        check_published_series(version, Path(package))
    for legacy_package in arguments.legacy_package:
        read_legacy_documents(legacy_package)


if __name__ == "__main__":
    main()
