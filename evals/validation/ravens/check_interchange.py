"""Exercise each native fixture through the multiconductor IR and all three writers."""
import argparse
import json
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


def check(cli, source, fmt, target, directory):
    ir = directory / "input.pio.json"
    emitted = directory / ("network" + TARGETS[target])
    back = directory / "reparsed.pio.json"
    errors, parsed = run(cli, "serialize", source, "--from", fmt, "-o", ir)
    row = {"input": source.name, "source": fmt, "target": target, "parse": parsed}
    if errors:
        return dict(row, outcome="input refused")
    source_type = json.loads(ir.read_text())["value"]["type"]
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
    output_type = json.loads(back.read_text())["value"]["type"]
    if output_type != source_type:
        return dict(row, outcome=f"unexpected output type {output_type}")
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
            with tempfile.TemporaryDirectory() as directory:
                row = check(args.powerio.resolve(), source.resolve(), fmt, target, Path(directory))
            results.append(row)
            if row["outcome"] == "reparsed":
                continue
            # The upstream asset document omits a wire assignment for a
            # listed conductor. A future resolved conversion is also accepted.
            expected = (source.name == "IEEE13_Assets.json" and target != "ravens-json"
                        and row["outcome"] == "emit refused"
                        and any("no ACLineSegmentPhase names a wire" in d["message"]
                                for d in row["emit"] if d["severity"] == "error"))
            if not expected:
                failures.append((source.name, target, row["outcome"]))
    args.report.parent.mkdir(parents=True, exist_ok=True)
    args.report.write_text(json.dumps(results, indent=2) + "\n")
    for row in results:
        print(f"{row['input']} ({row['source']}) -> {row['target']}: {row['outcome']}")
    if failures:
        raise SystemExit(f"Unexpected results: {failures}")


if __name__ == "__main__":
    main()
