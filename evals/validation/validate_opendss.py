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


def validate_bmopf_names() -> None:
    """The native shunts and transformer coils must all survive a shared row name."""
    import powerio

    header = "clear\nnew circuit.c basekv=.4 phases=3 bus1=b\n"
    devices = [
        "new capacitor.x phases=3 bus1=b kv=.4 kvar=5",
        "new reactor.x phases=1 bus1=b.1 bus2=b.0 r=5 x=0",
        "new transformer.x phases=3 windings=2 buses=[b out] kvs=[.4 .4] kvas=[30 30] xhl=5",
        "new transformer.x_1 phases=1 windings=2 buses=[b.1.0 out2.1.0] kvs=[.23 .23] kvas=[5 5] xhl=6",
    ]

    def native_entry(name: str, other: int = 0) -> complex:
        if dss.Circuit.SetActiveElement(name) < 0:
            raise AssertionError(name)
        values = dss.CktElement.YPrim()
        return complex(values[2 * other], values[2 * other + 1])

    for order in [devices, devices[::-1]]:
        deck = header + "\n".join(order) + "\n"
        dss.Basic.ClearAll()
        dss(deck)
        dss("solve")
        if not dss.Solution.Converged():
            raise AssertionError(deck)
        module = powerio.parse(io.StringIO(deck), format="dss")
        doc = json.loads(powerio.emit(module, "bmopf-json").text)
        shunts = doc["shunt"]
        coils = doc["transformer"]["single_phase"]
        if len(shunts) != 2 or len(coils) != 4:
            raise AssertionError("BMOPF row count changed on a name collision")
        admittance = sum(complex(s["G_1_1"], s["B_1_1"]) for s in shunts.values())
        expected = native_entry("capacitor.x") + native_entry("reactor.x")
        if abs(admittance - expected) > 1e-12:
            raise AssertionError((admittance, expected))
        # Compare mutual admittance, independent of the native anti-float shunt.
        for row in coils.values():
            impedance = sum(complex(row[f"r_series_{side}"], row[f"x_series_{side}"]) for side in ("from", "to"))
            target = row["bus_to"]
            expected = {"out": native_entry("transformer.x", 4), "out2": native_entry("transformer.x_1", 2)}[target]
            if abs(-1 / impedance - expected) > 1e-10:
                raise AssertionError((row, expected))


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


def validate_device_state() -> None:
    """Compare the final device state with DSS and exercise both output paths."""
    import powerio

    feeder = (
        "clear\nnew circuit.c basekv=.4 phases=3 bus1=src\n"
        "new line.main bus1=src bus2=lb phases=3 r1=.1 x1=.1 r0=.1 x0=.1 c1=0 c0=0\n"
    )
    devices = {
        "load": "phases=1 bus1=lb.1 kv=.23 kw=6 pf=.9",
        "generator": "phases=1 bus1=lb.1 kv=.23 kw=3 kvar=1",
        "pvsystem": "phases=1 bus1=lb.1 kv=.23 kva=5 pmpp=3",
        "capacitor": "phases=1 bus1=lb.1 kv=.23 kvar=5",
        "reactor": "phases=1 bus1=lb.1 kv=.23 kvar=5",
        "transformer": "phases=3 buses=[src out] conns=[wye wye] kvs=[.4 .4] kvas=[30 30] xhl=5",
        "storage": "phases=3 bus1=lb kv=.4 kwrated=15 state=idling",
    }
    # Idling storage is a load. The three-phase transformer splits
    # into three coils, each named after the enabled device.
    targets = {"pvsystem": "ibr", "capacitor": "shunt", "reactor": "shunt", "storage": "load"}
    device_tables = ("load", "generator", "ibr", "shunt", "capacitor")
    for kind, props in devices.items():
        for tail in [
            "enabled=yes\ndisable {kind}.x",
            "\ndisable {kind}.x\nedit {kind}.x enabled=yes",
            "enabled=no\nenable {kind}.x",
            "\nenable {kind}.x\nedit {kind}.x enabled=no",
            "enabled=1",
            "\ndisable {kind}.*",
            "enabled=no\nenable {kind}.*",
            "enabled=no\nnew {kind}.y like=x",
        ]:
            copying = "like=" in tail
            if copying and kind == "storage":
                continue  # Hidden inverter state is outside the storage profile.
            deck = feeder + f"new {kind}.x {props} " + tail.format(kind=kind) + "\n"
            dss.Basic.ClearAll()
            dss(deck)
            name = "y" if copying else "x"
            if dss.Circuit.SetActiveElement(f"{kind}.{name}") < 0:
                raise AssertionError(deck)
            enabled = dss.CktElement.Enabled()
            module = powerio.parse(io.StringIO(deck), format="dss")
            if powerio.emit(module, "dss").text != deck:
                raise AssertionError(f"changed replay {deck}")
            restored = powerio.deserialize(io.StringIO(powerio.serialize(module).text))
            net = restored.value
            rows = net.loads + net.generators + net.ibrs + net.shunts + net.capacitors + net.transformers
            if len(rows) != int(enabled):
                raise AssertionError((deck, enabled, rows))
            if enabled and rows[0]["name"] != name:
                raise AssertionError((deck, rows))

            fresh = powerio.emit(restored, "bmopf-json")
            tables = json.loads(fresh.text)
            actual = {t: sorted(tables[t]) for t in device_tables if tables.get(t)}
            if tables.get("transformer"):
                actual["transformer"] = sorted(tables["transformer"]["single_phase"])
            names = [f"{name}_{i}" for i in (1, 2, 3)] if kind == "transformer" else [name]
            expected = {targets.get(kind, kind): names} if enabled else {}
            if actual != expected:
                raise AssertionError((deck, expected, actual))
            if (copying or not enabled) and not any(f"{kind}.x is disabled" in d.message for d in fresh.diagnostics):
                raise AssertionError((deck, "missing inactive-element diagnostic"))


def main() -> int:
    parser = argparse.ArgumentParser()
    parser.add_argument("--count", action="store_true", help="print the number of validated cases")
    args = parser.parse_args()

    if args.count:
        print(len(FIXTURES))
        return 0

    validate_bmopf_names()
    print("Named BMOPF shunt and winding admittances agree with OpenDSS in both orders")
    validate_cvr_conversion()
    print("The BMOPF CVR load preserves OpenDSS terminal voltage and power")
    validate_open_delta()
    print("Both two-phase delta BMOPF projections agree with OpenDSS YPrim")
    validate_edited_load_powers()
    print("Edited active and reactive powers agree with eight OpenDSS solves")
    validate_device_state()
    print("OpenDSS device states agree after replay, IR and fresh BMOPF emission")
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
