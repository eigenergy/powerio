"""Exercise each native fixture through the multiconductor IR and all three writers."""
import argparse
import json
import math
import subprocess
import tempfile
from pathlib import Path

ROOT = Path(__file__).resolve().parents[3]
TARGETS = {"dss": ".dss", "ravens-json": ".json", "bmopf-json": ".json"}


def run(cli, *args):
    result = subprocess.run(
        [str(cli), "--diagnostics-format", "json", *map(str, args)],
        capture_output=True, text=True, check=False,
    )
    return result.returncode, json.loads(result.stderr or "[]")


# The pinned RAVENS exporter lists conductor positions on these nine lines
# but writes phase records only for the terminals connected to the network.
IEEE13_LINES_MISSING_NEUTRALS = {
    "650632", "632670", "670671", "671680", "632633", "632645", "671684", "684611", "684652",
}


def verify_recovered_lines(before, after):
    def index(network):
        lines = {line["name"]: line for line in network["lines"]}
        codes = {code["name"]: code for code in network["linecodes"]}
        return lines, codes

    input_lines, input_codes = index(before)
    output_lines, output_codes = index(after)
    for name in sorted(IEEE13_LINES_MISSING_NEUTRALS):
        if name not in input_lines or name not in output_lines:
            return f"missing line {name}"
        source, target = input_lines[name], output_lines[name]
        for key in ("bus_from", "bus_to", "terminal_map_from", "terminal_map_to", "length"):
            if source[key] != target[key]:
                return f"line {name} changed {key}"
        for key in ("r_series", "x_series", "g_from", "b_from", "g_to", "b_to"):
            a, b = input_codes[source["linecode"]][key], output_codes[target["linecode"]][key]
            if len(a) != len(b) or any(
                len(row) != len(other) or
                any(not math.isclose(x, y, rel_tol=1e-10, abs_tol=1e-20)
                    for x, y in zip(row, other))
                for row, other in zip(a, b)
            ):
                return f"line {name} changed {key}"
    return None


def check(cli, source, fmt, target, directory, *, companion=None):
    ir = directory / "input.pio.json"
    emitted = directory / ("network" + TARGETS[target])
    back = directory / "reparsed.pio.json"
    options = ["--neutral-conductors-from", companion] if companion else []
    errors, parsed = run(cli, "serialize", source, "--from", fmt, *options, "-o", ir)
    row = {"input": source.name, "source": fmt, "target": target, "parse": parsed}
    if companion:
        row["neutral_conductors_from"] = companion.name
    if errors:
        return dict(row, outcome="input refused")
    input_value = json.loads(ir.read_text())["value"]
    source_type = input_value["type"]
    if source_type != "powerio.MulticonductorNetwork":
        return dict(row, outcome=f"unexpected input type {source_type}")
    errors, diagnostics = run(cli, "convert", ir, "--to", target, "-o", emitted)
    # Loading an IR document replays its input diagnostics.
    row["emit"] = [d for d in diagnostics if not d["code"].startswith("READ.")]
    if errors:
        return dict(row, outcome="emit refused")
    errors, row["reparse"] = run(cli, "serialize", emitted, "--from", target, "-o", back)
    if errors:
        return dict(row, outcome="output refused")
    output_value = json.loads(back.read_text())["value"]
    output_type = output_value["type"]
    if output_type != source_type:
        return dict(row, outcome=f"unexpected output type {output_type}")
    if companion:
        problem = verify_recovered_lines(input_value["data"], output_value["data"])
        if problem:
            return dict(row, outcome=problem)
        row["verified_lines"] = sorted(IEEE13_LINES_MISSING_NEUTRALS)
    return dict(row, outcome="reparsed")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--powerio", required=True, type=Path)
    parser.add_argument("--upstream", required=True, type=Path)
    parser.add_argument("--report", required=True, type=Path)
    args = parser.parse_args()
    examples = args.upstream / "examples"
    fixtures = [
        (examples / (name + TARGETS[fmt]), fmt)
        for name in ("case3_balanced", "IEEE13_Assets")
        for fmt in ("dss", "ravens-json")
    ]
    fixtures.extend([
        (ROOT / "tests/data/dist/ravens/GeneratorPhaseConnections.json", "ravens-json"),
        (ROOT / "tests/data/dist/bmopf/example_ieee13.json", "bmopf-json"),
    ])
    results = []
    failures = []
    for source, fmt in fixtures:
        for target in TARGETS:
            companion = None
            if source.name == "IEEE13_Assets.json" and target in ("dss", "bmopf-json"):
                companion = examples / "IEEE13_Assets.dss"
            with tempfile.TemporaryDirectory() as directory:
                row = check(args.powerio.resolve(), source.resolve(), fmt, target,
                            Path(directory), companion=companion)
            results.append(row)
            if row["outcome"] != "reparsed":
                failures.append((source.name, target, row["outcome"]))
            if companion:
                assignments = [d for d in row["parse"]
                               if d["code"] == "READ.RAVENS_DIST.NEUTRAL_FROM_OPENDSS"]
                if len(assignments) != 9:
                    failures.append((source.name, target, f"{len(assignments)} of 9 neutral assignments"))
    args.report.parent.mkdir(parents=True, exist_ok=True)
    args.report.write_text(json.dumps(results, indent=2) + "\n")
    for row in results:
        print(f"{row['input']} ({row['source']}) -> {row['target']}: {row['outcome']}")
    if failures:
        raise SystemExit(f"Unexpected results: {failures}")


if __name__ == "__main__":
    main()
