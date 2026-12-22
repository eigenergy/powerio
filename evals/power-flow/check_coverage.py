"""Require qualified agreement and check each comparable result for regressions."""

import argparse
import json
import math
import sys
from pathlib import Path

from benchmark import (
    MEASURED,
    PAIRWISE,
    PMD_DIGESTS,
    REFERENCE_CASES,
    TOLERANCE,
    coverage,
    report_changes,
)
from native_fidelity import CASES

# Full v0.12.7 corpus plus the IIDM comparisons enabled by #1052.
MINIMUM = {"profiles": 40, "fixtures": 37, "solved": 25, "voltages": 919, "independent": 631, "admittances": 874}
YBUS = "admittance_relative_2_norm"


def finite(error):
    return type(error) in (int, float) and math.isfinite(error) and error >= 0


# Largest v0.12.7 residuals measured across Linux x86-64 and macOS arm64.
# These bound the reference solve separately from the agreement tolerances.
PMD_REFERENCE_MAX = {"voltage_V": 0.0073193393695873965, "angle_deg": 0.00013198197942249947}


def pmd_reference_failures(cell):
    pair = cell.get("pmd_release", {})
    if pair.get("sha256") != PMD_DIGESTS or not pair.get("runtime") or not cell.get("pmd_output_sha256"):
        yield "missing IEEE 13-bus PMD reference provenance"
    for name in ("comparison", "wrong_tap"):
        result = pair.get(name, {})
        for key, maximum in PMD_REFERENCE_MAX.items():
            metric = result.get("metrics", {}).get(key, {})
            value = metric.get("maximum_difference")
            if (result.get("nodes_compared") != 41 or not result.get("independent_readers")
                    or not finite(value) or metric.get("status") not in MEASURED):
                yield f"missing IEEE 13-bus PMD {name} {key}"
            elif name == "wrong_tap" and (value <= TOLERANCE[key] or metric["status"] != "different"):
                yield f"IEEE 13-bus PMD failed to detect the changed regulator tap in {key}"
            elif name == "comparison" and value > maximum:
                yield f"IEEE 13-bus PMD reference {key} exceeds v0.12.7 ({value} vs {maximum})"
    if cell.get("pmd_output_sha256") == PMD_DIGESTS and pair.get("identical_voltages") is not True:
        yield "IEEE 13-bus PMD returned different voltages for identical inputs"


def paired_pmd(old, new):
    """Only substitute a contemporaneous residual for a proven repeat of the release deck."""
    prior = old.get("same_solver_pmd", {}).get("metrics", {})
    if "pmd_output_sha256" not in old:
        # Reports before #1073 lack digests. Recognize only the two verified
        # residual pairs from main at 64b90054 and the v0.12.7 release.
        if tuple(prior.get(k, {}).get("maximum_difference") for k in ("voltage_V", "angle_deg")) not in (
            (0.007319283966353396, 0.00013197670308275067),
            (0.0073193393695873965, 0.00013197707016258595),
        ):
            return {}
    elif old["pmd_output_sha256"] != PMD_DIGESTS or list(pmd_reference_failures(old)):
        return {}
    if new.get("pmd_output_sha256") != PMD_DIGESTS or list(pmd_reference_failures(new)):
        return {}
    reference = new["pmd_release"]["comparison"]
    candidate = new.get("same_solver_pmd", {})
    if (candidate.get("nodes_compared") != 41 or not candidate.get("independent_readers")
            or candidate.get("matched_labels") != reference.get("matched_labels")):
        return {}
    return {k: reference["metrics"][k]["maximum_difference"] for k in PMD_REFERENCE_MAX
            if reference["metrics"][k] == candidate.get("metrics", {}).get(k)}


def regressions(changes, paired=None):
    """Compare one check at a time. Gaining coverage elsewhere cannot cancel a loss."""
    for item in changes["changes"]:
        name = "/".join(item[key] for key in ("input", "output_format", "comparison", "metric"))
        before, after = item["before"], item["after"]
        if item["coverage_reduced"]:
            yield f"{name} lost coverage"
        elif before == "agree" and after != "agree":
            yield f"{name} lost agreement ({after})"
        elif isinstance(before, (tuple, list)) and before[0] in MEASURED | {"partial"}:
            if not isinstance(after, (tuple, list)):
                yield f"{name} lost its measurement"
            elif before[0] == "agree" and after[0] != "agree":
                yield f"{name} lost agreement ({after[0]})"
            elif before[2] is not None and (after[2] is None or after[2] < before[2]):
                yield f"{name} lost samples"
            elif before[1] is not None:
                limit = TOLERANCE.get(item["metric"], 0)
                if not finite(after[1]):
                    yield f"{name} lost its finite residual"
                elif after[1] > limit and (before[0] == "agree" or after[1] > before[1] * (1 + 1e-6)):
                    if (paired and item["input"] == "opendss-ieee13" and item["output_format"] == "dss"
                            and item["comparison"] == "same_solver_pmd" and before[0] == after[0] == "different"
                            and before[2] == after[2] == 41 and after[1] == paired.get(item["metric"])):
                        print(f"{name} increased from {before[1]} to {after[1]}, identical to paired v0.12.7")
                        continue
                    yield f"{name} residual increased from {before[1]} to {after[1]}"


def lost_stages(name, previous, current):
    """A lost read or write can hide behind a solver that never ran."""
    for stage, success in (("input", "ok"), ("read_original", "ok"), ("original_solution", "solved")):
        if previous.get(stage, {}).get("status") == success and current.get(stage, {}).get("status") != success:
            yield f"{name} lost {stage}"
    for target, old in previous["conversions"].items():
        new = current["conversions"].get(target)
        if new is None:
            yield f"{name}/{target} disappeared"
            continue
        for stage in ("write_target", "write_source_format"):
            if old.get(stage, {}).get("status") == "ok" and new.get(stage, {}).get("status") != "ok":
                yield f"{name}/{target} lost {stage}"


IIDM_FLOWS = ("branch_active_MW", "branch_reactive_Mvar")
# Surge case14 remains exploratory. Keep its current discrepancies
# visible even if the previous main run predates the new element maps.
SURGE_MAXIMUM = {"voltage_pu": 4.365e-7, "angle_deg": 4.293e-4,
                 "branch_active_MW": 3.945e-3, "branch_reactive_Mvar": 1.591e-3}


def iidm_failures(cases):
    """Require the fourteen comparisons unlocked by the IIDM element maps."""
    for source, buses, branches in (("powermodels-case30", 30, 41), ("egret-case14", 14, 20),
                                    ("surge-case14", 14, 20), ("deepmind-opfdata", 14, 20)):
        independent = source != "deepmind-opfdata"
        directions = ("direct", "target_vs_return") if independent else ("direct",)
        if source == "surge-case14":
            directions += ("single_slack_direct", "single_slack_return")
        for target in ("xiidm", "jiidm"):
            pair = cases.get(source, {}).get("conversions", {}).get(target, {})
            for direction in directions:
                name = f"{source}/{target}/{direction}"
                result = pair.get(direction, {})
                metrics = result.get("metrics", {})
                if independent and result.get("independent_readers") is not True:
                    yield f"{name} needs independent readers"
                for field in IIDM_FLOWS:
                    if metrics.get(field, {}).get("branches_compared") != branches:
                        yield f"{name} needs all {branches} branches for {field}"
                if source != "surge-case14" or direction.startswith("single_slack_"):
                    yield from reference_failures(result, name, buses, ("voltage_pu", "angle_deg", *IIDM_FLOWS, YBUS))
                    continue
                yield from reference_failures(result, name, buses, (YBUS,))
                for field, bound in SURGE_MAXIMUM.items():
                    metric = metrics.get(field, {})
                    error = metric.get("maximum_difference")
                    if not finite(error) or error > bound:
                        yield f"{name} missing or worse {field} ({error}, maximum {bound})"
                    elif metric.get("status") != ("agree" if error <= TOLERANCE[field] else "different"):
                        yield f"{name} mislabeled {field} ({error})"


def corpus_failures(report, previous=None):
    cases = report["cases"]
    yield from iidm_failures(cases)
    counts = coverage(cases)
    for key, required in MINIMUM.items():
        if counts[key] < required:
            yield f"{key} coverage {counts[key]} below {required}"
    if report["tolerances"] != TOLERANCE:
        yield "report has different electrical tolerances"
    for name, fixture in (("matpower-case14", "case14"), ("opendss-ieee13", "ieee13")):
        expected = {Path(path).name: digest for path, digest in CASES[fixture]["digests"].items()}
        if cases.get(name, {}).get("input", {}).get("sha256") != expected:
            yield f"{name} fixture inventory or digest changed"
    if previous:
        changes = report_changes(previous, report)
        for key in ("tolerances_changed", "conversion_options_changed", "solvers_changed"):
            if changes["reason_to_review"][key]:
                yield f"review the comparison baseline before accepting {key}"
        for name, old in previous["cases"].items():
            if name not in cases:
                yield f"{name} profile disappeared"
                continue
            yield from lost_stages(name, old, cases[name])
        old = previous["cases"].get("opendss-ieee13", {}).get("conversions", {})
        new = cases.get("opendss-ieee13", {}).get("conversions", {})
        yield from regressions(changes, paired_pmd(old.get("dss", {}), new.get("dss", {})))


def fixed_tap_failures(case):
    dss = case["conversions"]["dss"]
    fixed = dss.get("fixed_taps", {})
    if fixed.get("independent_readers") is not True:
        yield "IEEE 13-bus needs native readers for both fixed-tap cases"
    branch = ("branch_active_MW", "branch_reactive_Mvar")
    yield from reference_failures(fixed, "IEEE 13-bus at written taps", 41, ("voltage_V", *branch, YBUS))
    for key in branch:
        if fixed.get("metrics", {}).get(key, {}).get("branches_compared") != 38:
            yield f"IEEE 13-bus needs all 38 branch comparisons for {key}"
    # An observed angle difference is a failed scorecard cell. Keep it visible
    # and gate deterioration separately from qualifying the other four metrics.
    angle = fixed.get("metrics", {}).get("angle_deg", {})
    delta = angle.get("maximum_difference")
    if (angle.get("status") not in MEASURED or not finite(delta) or delta > 1.58e-7
            or (angle["status"] == "agree") != (delta <= TOLERANCE["angle_deg"])):
        yield f"IEEE 13-bus fixed-tap angle is missing, mislabeled or worse than the pilot ({delta})"
    reordered = dss.get("line_order_control", {})
    if reordered.get("independent_readers") is not True:
        yield "IEEE 13-bus needs a native declaration order control"
    yield from reference_failures(reordered, "IEEE 13-bus in vendor order", 41,
                                  ("voltage_V", "angle_deg", *branch, YBUS))
    control = case.get("deliberate_error", {})
    comparison = control.get("comparison", {})
    for key in ("voltage_V", YBUS):
        value = comparison.get("metrics", {}).get(key, {})
        error = value.get("maximum_difference", value.get("relative_error"))
        if (not control.get("detected") or comparison.get("nodes_compared") != 41
                or value.get("status") != "different" or not finite(error) or error <= TOLERANCE[key]):
            yield f"IEEE 13-bus failed to detect the changed regulator tap in {key}"
    # Never hide the original active-control comparison behind the fixed-tap test.
    original = dss["direct"]
    if original.get("nodes_compared") != 41 or original.get("independent_readers") is not True:
        yield "IEEE 13-bus needs all 41 nodes with controls enabled on the source"
    for key, maximum in (("voltage_V", 137.63059), (YBUS, 1.290052e-5)):
        value = original.get("metrics", {}).get(key, {})
        error = value.get("maximum_difference", value.get("relative_error"))
        if value.get("status") not in MEASURED or not finite(error) or error > maximum:
            yield f"IEEE 13-bus controlled-source {key} exceeds v0.12.7 ({error} vs {maximum})"
    if original.get("metrics", {}).get("voltage_V", {}).get("status") == "different":
        dropped = {d["message"].split(":")[0].lower() for d in dss["write_target"]["diagnostics"]
                   if d["code"] == "EMIT.DSS.RECORD_DROPPED"}
        if not {"regcontrol reg1", "regcontrol reg2", "regcontrol reg3"} <= dropped:
            yield "IEEE 13-bus no longer reports all three omitted regulators"


def reference_failures(result, name, nodes, checks):
    if not all(result.get(key) == nodes for key in ("nodes_compared", "original_nodes", "output_nodes")):
        yield f"{name} needs all {nodes} nodes"
    for key in checks:
        metric = result.get("metrics", {}).get(key, {})
        if key == "admittance_relative_2_norm":
            error = metric.get("relative_error")
            if metric.get("order") != nodes:
                yield f"{name} needs an order-{nodes} matrix"
        else:
            error = metric.get("maximum_difference")
        if (metric.get("status") != "agree" or type(error) not in (float, int)
                or not math.isfinite(error) or not 0 <= error <= TOLERANCE[key]):
            yield f"{name} failed {key} (error {error}, limit {TOLERANCE[key]})"


def main(path, previous=None):
    report = json.loads(path.read_text())
    cases = report["cases"]
    failed = list(corpus_failures(report, json.loads(previous.read_text()) if previous else None))

    def require_metric(result, name, check):
        if result.get("metrics", {}).get(check, {}).get("status") not in MEASURED:
            failed.append(f"{name} did not measure {check}")

    case14 = cases["matpower-case14"]
    native = case14["conversions"]["matpower"]["direct"]
    failed.extend(reference_failures(native, "fresh MATPOWER case14", 14,
                                     ("voltage_pu", "angle_deg", "branch_active_MW", "branch_reactive_Mvar", YBUS)))
    if native.get("independent_readers") is not True or any(
            native["metrics"].get(key, {}).get("branches_compared") != 20
            for key in ("branch_active_MW", "branch_reactive_Mvar")):
        failed.append("MATPOWER case14 needs independent readers and all 20 branches")
    for name in REFERENCE_CASES:
        if cases[name]["recover_original_files"]["status"] != "agree":
            failed.append(f"{name} did not recover its original files exactly")
    replay = cases["pypsa-example"].get("recover_original_files", {})
    if replay.get("status") != "agree" or replay.get("file_count") != 12:
        failed.append("PyPSA needs all twelve original files unchanged")
    for target in ("egret-json", "powermodels-json", "xiidm", "jiidm", "psse", "psse35", "psse-rawx", "cgmes"):
        for stage in PAIRWISE:
            result = case14["conversions"][target][stage]
            name = f"case14 via {target} ({stage})"
            if result.get("independent_readers") is not True:
                failed.append(f"{name} lost its independent readers")
            keys = (YBUS,) if target == "cgmes" and stage != "round_trip" else ("voltage_pu", "angle_deg", YBUS)
            failed.extend(reference_failures(result, name, 14, keys))
    # The external reader does not accept RAW 34 directly.
    failed.extend(reference_failures(case14["conversions"]["psse34"]["round_trip"],
                                    "case14 via psse34 (round_trip)", 14,
                                    ("voltage_pu", "angle_deg", "admittance_relative_2_norm")))
    if not case14["deliberate_error"]["detected"]:
        failed.append("case14 admittance comparison did not detect the changed branch reactance")
    require_metric(case14["conversions"]["pandapower-json"]["in_lightsim"],
                   "case14 in LightSim2Grid", "voltage_pu")
    raw35 = cases["psse-raw35-case14"]["conversions"]["psse35"]["direct"]
    require_metric(raw35, "PSS/E RAW 35 case14 with two islands", "admittance_relative_2_norm")
    failed.extend(fixed_tap_failures(cases["opendss-ieee13"]))
    failed.extend(pmd_reference_failures(cases["opendss-ieee13"]["conversions"]["dss"]))
    ravens = cases["mg-ravens-case3"]
    require_metric(ravens["upstream_companion_comparison"], "MG-RAVENS upstream OpenDSS example", "voltage_V")
    for stage in PAIRWISE:
        result = ravens["conversions"]["bmopf-json"][stage]
        name = f"MG-RAVENS via BMOPF ({stage})"
        failed.extend(reference_failures(result, name, 12, ("voltage_V", "angle_deg")))
        samples = result.get("metrics", {}).get("schedule_samples", {})
        if samples.get("status") != "agree" or samples.get("loads") != 3 or samples.get("samples") != 30:
            failed.append(f"{name} did not preserve the three ten-point schedules")
    if cases["gridlabd-ieee4"]["original_solution"]["status"] != "solved":
        failed.append("GridLAB-D did not solve the IEEE four-node feeder")
    for detail in failed:
        print(detail, file=sys.stderr)
    return bool(failed)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("report", type=Path)
    parser.add_argument("--previous", type=Path)
    args = parser.parse_args()
    sys.exit(main(args.report, args.previous))
