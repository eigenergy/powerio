"""Gate stable references on agreement. Exploratory pairs require coverage only."""

import json
import math
from pathlib import Path
import sys

from benchmark import MEASURED, PAIRWISE, REFERENCE_CASES, TOLERANCE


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


def main(path):
    cases = json.loads(path.read_text())["cases"]
    failed = []

    def require_metric(result, name, check):
        if result.get("metrics", {}).get(check, {}).get("status") not in MEASURED:
            failed.append(f"{name} did not measure {check}")

    case14 = cases["matpower-case14"]
    for name in REFERENCE_CASES:
        if cases[name]["recover_original_files"]["status"] != "agree":
            failed.append(f"{name} did not recover its original files exactly")
    for target in ("egret-json", "powermodels-json", "xiidm", "jiidm", "psse", "psse35", "psse-rawx", "cgmes"):
        for stage in PAIRWISE:
            result = case14["conversions"][target][stage]
            name = f"case14 via {target} ({stage})"
            if target in ("xiidm", "jiidm", "psse", "psse35", "psse-rawx"):
                failed.extend(reference_failures(result, name, 14,
                                                ("voltage_pu", "angle_deg", "admittance_relative_2_norm")))
            else:
                require_metric(result, name, "admittance_relative_2_norm")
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
    ieee13 = cases["opendss-ieee13"]["conversions"]["dss"]["direct"]
    require_metric(ieee13, "IEEE 13-bus in OpenDSS", "voltage_V")
    require_metric(ieee13, "IEEE 13-bus in OpenDSS", "admittance_relative_2_norm")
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
    sys.exit(main(Path(sys.argv[1])))
