from __future__ import annotations

import io
from pathlib import Path

import pytest

import powerio

DSS_SCRIPT = """\
Clear
New Circuit.pysim basekv=12.47 pu=1.0 phases=3 bus1=src
New LoadShape.s_daily npts=4 interval=1 mult=(0.5 1.0 1.5 0.75) qmult=(0.4 0.8 1.2 0.6)
New Load.wye3 bus1=b1.1.2.3.0 phases=3 conn=wye kv=12.47 kw=30 kvar=12 daily=s_daily
New Line.l1 bus1=src.1.2.3 bus2=b1.1.2.3 phases=3 r1=0.02 x1=0.05 length=1 units=km
Set mode=daily year=2 stepsize=1h number=4 loadmult=1.2 %growth=5.0 controlmode=off
Solve
"""


def test_import_dss_sequential_simulation_and_portable_ir_round_trip(tmp_path: Path) -> None:
    dss_file = tmp_path / "sim.dss"
    dss_file.write_text(DSS_SCRIPT, encoding="utf-8")

    # Ordinary static parse continues to reject non-snapshot OpenDSS modes.
    with pytest.raises(powerio.PowerIOError):
        powerio.parse(dss_file)

    mod = powerio.import_dss_sequential_simulation(dss_file)
    assert mod.type_name == "powerio.McSequentialSimulation"
    sim = mod.value
    assert isinstance(sim, powerio.McSequentialSimulation)
    assert sim.network.n_buses >= 2

    settings = sim.settings
    assert settings["mode"] == "daily"
    assert settings["shape_class"] == "daily"
    assert settings["step_seconds"] == 3600.0
    assert settings["step_count"] == 4
    assert settings["clock_after_run_seconds"] == 14400.0
    assert settings["controls_off"] is True
    assert settings["load_profile_count"] == 1

    report = sim.capability_report
    assert report["qualified"] is True
    assert len(report["source_equivalents"]) == 1

    branches = sim.load_branches
    assert len(branches) == 3

    sched0 = sim.step_schedule(0)
    assert sched0["sample_time_seconds"] == 3600.0
    assert sched0["next_clock_seconds"] == 3600.0

    # At t = 3600 s, mult=(0.5, 0.4), loadmult=1.2, growth=1.05:
    # P = 30 * 0.5 * 1.2 * 1.05 = 18.9 kW => 6300 W/branch.
    # Q = 12 * 0.4 * 1.2 * 1.05 = 6.048 kvar => 2016 var/branch.
    eval0 = sim.evaluate_loads_at(sched0["sample_time_seconds"])
    assert len(eval0) == 3
    for row in eval0:
        assert row["load"] == "wye3"
        assert pytest.approx(row["p_w"], rel=1e-12) == 6300.0
        assert pytest.approx(row["q_var"], rel=1e-12) == 2016.0

    # Serialize to PowerIO IR, delete the DSS file, and deserialize cleanly.
    ir_path = tmp_path / "sim.pio.json"
    powerio.serialize(mod, ir_path)
    dss_file.unlink()
    assert not dss_file.exists()

    restored = powerio.deserialize(ir_path)
    assert isinstance(restored.value, powerio.McSequentialSimulation)
    assert restored.value.evaluate_loads_at(3600.0) == eval0


def test_import_dss_sequential_simulation_from_memory_with_named_buffers() -> None:
    deck = (
        "Clear\n"
        "New Circuit.mem basekv=12.47 pu=1.0 phases=3 bus1=src\n"
        "New LoadShape.csv_shape npts=2 interval=1 mult=(file=p.csv)\n"
        "New Line.l1 bus1=src.1.2.3 bus2=b1.1.2.3 phases=3 r1=0.02 x1=0.05 length=1 units=km\n"
        "New Load.ld1 bus1=b1.1.2.3 phases=3 conn=wye kv=12.47 kw=15 kvar=6 daily=csv_shape\n"
        "Set mode=time loadshapeclass=daily stepsize=1h number=2 controlmode=off\n"
        "Solve\n"
    )
    mod = powerio.import_dss_sequential_simulation(
        io.StringIO(deck),
        name="mem.dss",
        named_buffers={"p.csv": b"0.8\n1.2\n"},
    )
    sim = mod.value
    assert isinstance(sim, powerio.McSequentialSimulation)
    # Time mode step 0 samples at t0 = 0.0 -> wraps to last sample (1.2) => 15 * 1.2 / 3 = 6000 W/branch.
    s0 = sim.step_schedule(0)
    assert s0["sample_time_seconds"] == 0.0
    assert s0["next_clock_seconds"] == 3600.0
    e0 = sim.evaluate_loads_at(s0["sample_time_seconds"])
    assert [row["p_w"] for row in e0] == [6000.0, 6000.0, 6000.0]


def test_daily_frequency_warning_survives_a_refused_include() -> None:
    deck = DSS_SCRIPT.replace("Set mode=daily", "Set BaseFrequency=50\nSet mode=daily")
    module = powerio.import_dss_sequential_simulation(io.StringIO(deck), name="case.dss")
    code = "READ.DSS.SOURCE_FREQUENCY_MISMATCH"
    (warning,) = (d for d in module.diagnostics if d.code == code)
    assert warning.severity == "warning"
    assert warning.details is not None
    assert warning.details["source_frequency_hz"] == 60
    assert warning.details["solution_frequency_hz"] == 50

    refused = deck.replace("Solve", "Redirect ../shared/loads.dss\nSolve")
    with pytest.raises(powerio.PowerIOError, match=r"READ\.DSS\.INCLUDE_REFUSED") as exc:
        powerio.import_dss_sequential_simulation(io.StringIO(refused), name="case.dss")
    assert "../shared/loads.dss" in str(exc.value)
    assert any(isinstance(d, powerio.Diagnostic) and d.code == code for d in exc.value.diagnostics)


def test_import_keeps_a_monitor_and_needs_no_controls_off_without_controllers(
    tmp_path: Path,
) -> None:
    dss_file = tmp_path / "monitored.dss"
    dss_file.write_text(
        DSS_SCRIPT.replace(" controlmode=off", "").replace(
            "Set mode", "New Monitor.m1 element=Line.l1 terminal=1\nSet mode"
        ),
        encoding="utf-8",
    )
    mod = powerio.import_dss_sequential_simulation(dss_file)
    assert mod.value.settings["controls_off"] is True
    codes = {finding["code"] for finding in mod.value.capability_report["findings"]}
    assert "SIM_READINESS.OBSERVATION.NATIVE_METER_RETAINED" in codes
