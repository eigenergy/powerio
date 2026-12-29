"""Compare MATGAS reader projections with the pinned GasModels.jl oracle."""
import json
import math
from pathlib import Path
import subprocess
import sys
from tempfile import TemporaryDirectory

REV = "13912ebbe35399027b52bcbdc1135dcf4096d77e"
ROOT = Path(__file__).resolve().parent
source = Path(sys.argv[1]).resolve()
if (source / ".git").exists():
    assert subprocess.check_output(["git", "-C", source, "rev-parse", "HEAD"], text=True).strip() == REV
else:
    assert source.name == f"GasModels.jl-{REV}", "Supply the pinned checkout or extracted source archive"

with TemporaryDirectory() as directory:
    work = Path(directory)
    subprocess.run(["julia", f"--project={Path(sys.argv[2]).resolve()}", ROOT / "reference.jl", source, work], check=True)
    reference = json.loads((work / "reference.json").read_text(encoding="utf-8"))
    args = ["cargo", "run", "--quiet", "--manifest-path", ROOT / "Cargo.toml", "--", *sorted(work.glob("*.m"))]
    output = [json.loads(line) for line in subprocess.check_output(args, encoding="utf-8").splitlines()]

assert {row["name"] for row in output} == set(reference) and len(output) == 11
for row in output:
    name, result = row["name"], row["output"]
    source_case = reference[name]
    def active(kind):
        return {k: v for k, v in (source_case.get(kind) or {}).items() if v["status"] == 1}
    def close(actual, expected):
        assert math.isclose(actual, expected, rel_tol=1e-12, abs_tol=1e-12), (name, actual, expected)
    omitted = {f"{kind}:{key}" for kind in ("resistor", "storage", "ne_compressor", "ne_pipe") for key in active(kind)}
    if omitted:
        assert result["code"] == "READ.MATGAS.UNSUPPORTED_EQUIPMENT", result
        assert set(result["error"].split("profile: ")[1].split(", ")) == omitted
        print(name, "refused", ", ".join(sorted(omitted)))
        continue

    gas = result["case"]
    nodes = {n["id"]: n for n in gas["nodes"]}
    links = {l["id"]: l for l in gas["links"]}
    assert nodes.keys() == active("junction").keys()
    kinds = ("pipe", "compressor", "short_pipe", "valve", "regulator")
    assert links.keys() == {f"{kind}:{key}" for kind in kinds for key in active(kind)}
    errors = []
    for kind in kinds:
        for key, ref in active(kind).items():
            link = links[f"{kind}:{key}"]
            assert (link["from"], link["to"]) == (str(ref["fr_junction"]), str(ref["to_junction"]))
            equipment = link["equipment"]
            if kind == "pipe":
                expected = source_case["_bar_resistance"][key] * (source_case["base_length"] if name == "signed_pu" else 1)
                close(equipment["resistance"], expected)
                errors.append(abs(equipment["resistance"] - expected) / expected)
                if ref.get("is_bidirectional", 1) and "flow_min" not in ref:
                    assert link.get("min_flow") is None
                if "flow_max" not in ref:
                    assert link.get("max_flow") is None
            if kind == "compressor":
                for bound in ("min", "max"):
                    close(equipment[f"{bound}_ratio"], ref[f"c_ratio_{bound}"])
                close(link["max_flow"], ref["flow_max"])
                close(link["min_flow"], max(0, ref["flow_min"]) if ref.get("directionality") == 1 else ref["flow_min"])
                if "operating_cost" in ref:
                    expected = f"compressor:{key}: operating_cost "
                    costs = [float(msg[len(expected):].split()[0]) for _, msg in result["diagnostics"] if msg.startswith(expected)]
                    assert costs == [ref["operating_cost"]]
            if kind == "regulator":
                assert ref["directionality"] == 2 and equipment["reverse_bypass"]
                assert link["min_flow"] == ref["flow_min"]
                assert all(not msg.startswith(f"regulator:{key}:") for _, msg in result["diagnostics"])
    pressure_base = source_case["base_pressure"] if name == "signed_pu" else 1
    for key, junction in active("junction").items():
        lo, hi = junction["p_min"], junction["p_max"]
        limits = [(pipe, "p") for pipe in active("pipe").values() if int(key) in (pipe["fr_junction"], pipe["to_junction"])]
        limits += [(comp, side + "_p") for comp in active("compressor").values()
                   for endpoint, side in (("fr", "inlet"), ("to", "outlet")) if comp[endpoint + "_junction"] == int(key)]
        for device, prefix in limits:
            lo = max(lo, device[prefix + "_min"])
            hi = min(hi, device[prefix + "_max"] or hi)
        close(nodes[key]["min_pressure"], lo * pressure_base / 1e5)
        close(nodes[key]["max_pressure"], hi * pressure_base / 1e5)
    base = source_case["base_flow"] if name == "signed_pu" else 1
    for kind, field in (("receipt", "receipts"), ("delivery", "deliveries"), ("transfer", "transfers")):
        records = {r["id"]: r for r in gas.get(field, [])}
        assert records.keys() == {f"{kind}:{key}" for key in active(kind)}
        prefix = "injection" if kind == "receipt" else "withdrawal"
        for key, ref in active(kind).items():
            terminal = records[f"{kind}:{key}"]
            assert terminal["node"] == str(ref["junction_id"]) and terminal["dispatchable"] == bool(ref["is_dispatchable"])
            for source_field, dest in (("min", "min_flow"), ("max", "max_flow"), ("nominal", "nomination")):
                close(terminal[dest], ref[f"{prefix}_{source_field}"] * base)
            for source_field, dest in (("bid_price", "bid_per_kg"), ("offer_price", "cost_per_kg" if kind == "receipt" else "offer_per_kg")):
                if source_field in ref:
                    close(terminal[dest], ref[source_field] / base)
                else:
                    assert terminal.get(dest) is None
    print(name, len(nodes), "nodes,", len(links), "links, max relative resistance error", max(errors, default=None))
