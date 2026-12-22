"""Compare the exported CGMES islands with native PowSyBl connectivity and solves."""

import subprocess
import sys
import tempfile
import xml.etree.ElementTree as ET
from pathlib import Path

from check_phase_tap_base import load_profiles
from pypowsybl import loadflow

# The tie is out of service. Each side has a separate generator and angle datum.
CASE = """function mpc = islands
mpc.version = '2';
mpc.baseMVA = 100;
mpc.bus = [
  10 3  0 0 0 0 1 1 0 110 1 1.1 0.9;
  20 1 25 5 0 0 1 1 0 110 1 1.1 0.9;
  30 3  0 0 0 0 1 1 0 110 1 1.1 0.9;
  40 1 25 5 0 0 1 1 0 110 1 1.1 0.9;
];
mpc.gen = [
  10 25 5 30 -30 1 100 1 50 0;
  30 25 5 30 -30 1 100 1 50 0;
];
mpc.branch = [
  10 20 0.01 0.1 0 50 50 50 0 0 1 -360 360;
  20 30 0.01 0.1 0 50 50 50 0 0 0 -360 360;
  30 40 0.01 0.1 0 50 50 50 0 0 1 -360 360;
];
"""
RESOURCE = "{http://www.w3.org/1999/02/22-rdf-syntax-ns#}resource"


def check(binary):
    with tempfile.TemporaryDirectory() as directory:
        source = Path(directory) / "islands.m"
        output = Path(directory) / "profiles"
        source.write_text(CASE, encoding="utf-8")
        subprocess.run(
            [binary, "convert", source, "--to", "cgmes", "-o", output],
            check=True,
            capture_output=True,
        )
        profiles = {p.name: p.read_bytes() for p in output.glob("*.xml")}

    (sv,) = [xml for path, xml in profiles.items() if path.endswith("_SV.xml")]
    islands = ET.fromstring(sv).findall(".//{*}TopologicalIsland")
    if len(islands) != 2:
        raise AssertionError(f"Expected two CGMES islands, received {len(islands)}")
    seen = set()
    for island in islands:
        members = {
            node.attrib[RESOURCE]
            for node in island.findall("{*}TopologicalIsland.TopologicalNodes")
        }
        (reference,) = island.findall("{*}TopologicalIsland.AngleRefTopologicalNode")
        if (
            len(members) != 2
            or not seen.isdisjoint(members)
            or reference.attrib[RESOURCE] not in members
        ):
            raise AssertionError(
                f"Unexpected island members or angle reference {ET.tostring(island)!r}"
            )
        seen.update(members)

    network = load_profiles(profiles)
    counts = network.get_buses().synchronous_component.value_counts()
    if sorted(counts) != [2, 2]:
        raise AssertionError(f"PowSyBl component sizes {counts.to_dict()}")
    lines = network.get_lines()
    if (lines.connected1 & lines.connected2).sum() != 2:
        raise AssertionError("Only the two internal lines should be connected")
    parameters = loadflow.Parameters(
        connected_component_mode=loadflow.ConnectedComponentMode.ALL
    )
    solves = loadflow.run_ac(network, parameters)
    if len(solves) != 2 or any(solve.status.name != "CONVERGED" for solve in solves):
        raise AssertionError(f"Expected convergence on both islands, received {solves}")
    print(
        "CGMES open tie preserved both components, both local references and two converged AC solves"
    )


if __name__ == "__main__":
    check(sys.argv[1])
