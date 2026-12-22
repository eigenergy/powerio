"""OpenDSS solve oracle for distribution fixtures."""

from __future__ import annotations

import argparse
import io
import json
import math
import os
import sys
import tempfile
from pathlib import Path

from opendssdirect import dss

FIXTURES = [
    Path("tests/data/dist/micro/fourwire_linecode.dss"),
    Path("tests/data/dist/micro/ibr_pv_control.dss"),
    Path("tests/data/dist/micro/linecode_10x10.dss"),
    Path("tests/data/dist/micro/neutral_grounding_reactor.dss"),
    Path("tests/data/dist/micro/onephase_cvr_load.dss"),
    Path("tests/data/dist/micro/onephase_zip_load.dss"),
    Path("tests/data/dist/micro/switch.dss"),
    Path("tests/data/dist/micro/xfmr_1ph_delta_wye.dss"),
    Path("tests/data/dist/micro/xfmr_center_tap.dss"),
    Path("tests/data/dist/micro/xfmr_delta_wye.dss"),
    Path("tests/data/dist/micro/xfmr_open_wye_open_delta.dss"),
    Path("tests/data/dist/micro/xfmr_single_phase.dss"),
    Path("tests/data/dist/micro/xfmr_wye_delta.dss"),
]

TOLERANCE_VOLTS = 1e-3


def dss_path(path: Path) -> str:
    return '"' + str(path.resolve()).replace('"', '""') + '"'


def solve_voltage_magnitudes(path: Path) -> dict[str, float]:
    dss.Basic.ClearAll()
    dss(f"Redirect {dss_path(path)}")
    dss("Solve")
    if not dss.Solution.Converged():
        raise RuntimeError("OpenDSS solve did not converge")
    names = list(dss.Circuit.AllNodeNames())
    volts = list(dss.Circuit.AllBusVolts())
    if len(volts) != 2 * len(names):
        raise RuntimeError(
            f"OpenDSS returned {len(volts)} voltage components for {len(names)} nodes"
        )
    return {
        name.lower(): math.hypot(re, im)
        for name, re, im in zip(names, volts[0::2], volts[1::2], strict=True)
    }


def validate_edited_load_powers() -> None:
    """Stale PF hints cannot change a typed P or Q edit on a fresh write."""
    import powerio

    for phases in (1, 3):
        for pf in (0.8, -0.8):
            deck = (
                f"New Circuit.c phases={phases} basekv=0.24 bus1=b\n"
                f"New Load.ld bus1=b phases={phases} kv=0.24 kw=12 pf={pf}\n"
            )
            module = powerio.parse(io.StringIO(deck), format="dss")
            if powerio.emit(module, "dss").text != deck:
                raise AssertionError("unchanged DSS replay lost bytes")
            for key in ("p_nom", "q_nom"):
                doc = json.loads(powerio.serialize(module).text)
                load, = doc["value"]["data"]["loads"]
                load[key] = [amount / 2 for amount in load[key]]
                edited = powerio.deserialize(io.StringIO(json.dumps(doc)))
                dss.Basic.ClearAll()
                for command in powerio.emit(edited, "dss").text.splitlines():
                    if command.strip():
                        dss(command)
                dss("Set Tolerance=1e-10 MaxIterations=1000")
                dss("Solve")
                if not dss.Solution.Converged() or dss.Circuit.SetActiveElement("Load.ld") < 0:
                    raise AssertionError(f"missing or unsolved edited load for {key}")
                powers = dss.CktElement.Powers()
                actual = complex(sum(powers[0::2]), sum(powers[1::2]))
                expected = complex(6 if key == "p_nom" else 12,
                                   math.copysign(4.5 if key == "q_nom" else 9, pf))
                if not abs(actual - expected) < 1e-7:
                    raise AssertionError(f"{phases} phases, PF {pf}, {key} edit gave {actual}, expected {expected} kVA")


def append_result(case: Path, mark: str) -> None:
    out = os.environ.get("PIO_RESULTS_TSV")
    if out:
        with open(out, "a", encoding="utf-8") as fh:
            fh.write(f"{case.as_posix()}\topendss\t{mark}\n")


def validate_case(case: Path) -> list[str]:
    import powerio

    expected = solve_voltage_magnitudes(case)
    module = powerio.parse(case, format="dss")
    generated = powerio.emit(module, "dss")
    with tempfile.TemporaryDirectory() as tmp:
        path = Path(tmp) / case.name
        assert generated.text is not None
        path.write_text(generated.text, encoding="utf-8")
        actual = solve_voltage_magnitudes(path)

    failures: list[str] = []
    expected_nodes = set(expected)
    actual_nodes = set(actual)
    if expected_nodes != actual_nodes:
        missing = sorted(expected_nodes - actual_nodes)
        extra = sorted(actual_nodes - expected_nodes)
        failures.append(f"node set changed; missing={missing} extra={extra}")

    for node in sorted(expected_nodes & actual_nodes):
        diff = abs(expected[node] - actual[node])
        if diff > TOLERANCE_VOLTS:
            failures.append(
                f"{node}: |{expected[node]:.12g} - {actual[node]:.12g}| = {diff:.6g} V"
            )
    return failures


def validate_cvr_conversion() -> None:
    """An exponential BMOPF load follows its exponents away from rated voltage."""
    import powerio

    path = Path("tests/data/dist/micro/onephase_cvr_load.dss")
    original = path.read_text(encoding="utf-8")
    doc = json.loads(powerio.emit(powerio.parse(path, format="dss"), "bmopf-json").text)

    def fresh() -> str:
        model = powerio.parse(io.StringIO(json.dumps(doc)), format="bmopf-json")
        return powerio.emit(model, "dss").text

    def solve(deck: str) -> tuple[complex, complex]:
        dss.Basic.ClearAll()
        for command in deck.splitlines():
            if command.strip():
                dss(command)
        dss("Set Tolerance=1e-10 MaxIterations=1000")
        dss("Solve")
        if not dss.Solution.Converged() or dss.Circuit.SetActiveElement("Load.ld1") < 0:
            raise AssertionError("missing or unsolved CVR load")
        v = dss.CktElement.Voltages()
        s = dss.CktElement.Powers()
        return complex(v[0] - v[2], v[1] - v[3]), complex(s[0] + s[2], s[1] + s[3])

    voltage, power = solve(original)
    v, s = solve(fresh())
    if not (abs(v - voltage) <= 1e-6 and abs(s - power) <= 1e-7):
        raise AssertionError(f"CVR changes by {v - voltage} V, {s - power} kVA through BMOPF")

    # With zero exponents the same load draws rated power at this voltage.
    doc["load"]["ld1"].update(gamma_p=[0.0], gamma_q=[0.0])
    v, s = solve(fresh())
    if not (abs(v - voltage) > 1 and abs(s - power) > 1 and abs(s - (15 + 5j)) < 1e-7):
        raise AssertionError("the constant power control did not separate the two load laws")


def validate_open_delta() -> None:
    """Compare the actual emitted single-phase rows with OpenDSS's load YPrim."""
    import powerio

    for suffix, last in (("1.2", 0), ("1.2.3", 3)):
        deck = (
            "New Circuit.c bus1=b basekv=0.4 phases=3\n"
            f"New Load.d bus1=b.{suffix} phases=2 conn=delta kv=0.4 kw=2 kvar=0 model=2\n"
        )
        dss.Basic.ClearAll()
        for line in deck.splitlines():
            dss(line)
        dss("Solve")
        dss.Circuit.SetActiveElement("Load.d")
        order = dss.CktElement.NodeOrder()
        values = dss.CktElement.YPrim()
        expected = [complex(a, b) for a, b in zip(values[::2], values[1::2], strict=True)]
        if order != [1, 2, last] or not dss.Solution.Converged():
            raise AssertionError(f"unexpected OpenDSS solution at {suffix}, nodes {order}")

        module = powerio.parse(io.StringIO(deck), format="dss")
        restored = powerio.deserialize(io.StringIO(powerio.serialize(module).text))
        doc = json.loads(powerio.emit(restored, "bmopf-json").text)
        grounded = set(doc["bus"]["b"]["perfectly_grounded_terminals"])
        loads = doc["load"]
        if len(loads) != 2:
            raise AssertionError(f"expected two coils at {suffix}")
        actual = [0j] * 9
        for load in loads.values():
            if load["configuration"] != "SINGLE_PHASE" or load["model"] != "CONSTANT_IMPEDANCE":
                raise AssertionError(load)
            i, j = (order.index(0 if t in grounded else int(t)) for t in load["terminal_map"])
            y = complex(load["p_nom"][0], -load["q_nom"][0]) / load["v_nom"][0] ** 2
            for row, col in ((i, j), (j, i)):
                actual[3 * row + row] += y
                actual[3 * row + col] -= y

        def agrees(candidate: list[complex], reference: list[complex]) -> bool:
            return all(abs(a - b) <= 1e-12 for a, b in zip(candidate, reference, strict=True))

        if not agrees(actual, expected):
            raise AssertionError(f"BMOPF admittance differs from OpenDSS at {suffix}")
        # Inject a fictitious third 1 kW coil between the outer two nodes.
        closed = actual.copy()
        for row, col in ((0, 2), (2, 0)):
            closed[3 * row + row] += 1000 / 400**2
            closed[3 * row + col] -= 1000 / 400**2
        if agrees(closed, expected):
            raise AssertionError("a third coil passed the open-delta oracle")


def main() -> int:
    parser = argparse.ArgumentParser()
    parser.add_argument("--count", action="store_true", help="print the number of validated cases")
    args = parser.parse_args()

    if args.count:
        print(len(FIXTURES))
        return 0

    validate_cvr_conversion()
    print("The BMOPF CVR load preserves OpenDSS terminal voltage and power")
    validate_open_delta()
    print("Both two-phase delta BMOPF projections agree with OpenDSS YPrim")
    validate_edited_load_powers()
    print("Edited active and reactive powers agree with eight OpenDSS solves")
    failures: list[str] = []
    for case in FIXTURES:
        try:
            case_failures = validate_case(case)
        except Exception as err:
            case_failures = [str(err)]
        mark = "ok" if not case_failures else "FAIL"
        append_result(case, mark)
        print(f"{case}: {mark}")
        for failure in case_failures[:10]:
            print(f"  {failure}")
        if case_failures:
            failures.append(f"{case}: {len(case_failures)} mismatch(es)")

    if failures:
        print("\nOpenDSS voltage oracle failed:")
        for failure in failures:
            print(f"  {failure}")
        return 1
    return 0


if __name__ == "__main__":
    sys.exit(main())
