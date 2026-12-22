"""Check PSS/E two-terminal DC schedules on fresh PowSyBl AC solves."""

import json
import math
import subprocess
import sys
import tempfile
from pathlib import Path

import pypowsybl as pp

CASE = Path(__file__).resolve().parents[2] / "tests/data/psse/case14.raw"
CONVERTER = "1, 15, 5, 0, 0, 0, 1, 1, 1.5, 0.51, 0.00625, 0, 0, 0, '1', 0"


def check_schedule(binary: Path, work: Path, mode: int, demand: int) -> None:
    case = CASE.read_text()
    marker = "0 / END OF TWO-TERMINAL DC DATA"
    assert case.count(marker) == 1
    line = f"'DC', {mode}, 2.5, {demand}, 500, 0, 0, 0, 'I', 0, 20, 1\n4, {CONVERTER}\n5, {CONVERTER}\n"
    source = work / f"case-{mode}-{demand}.raw"
    source.write_text(case.replace(marker, line + marker))
    ir = source.with_suffix(".pio.json")
    subprocess.run(
        [binary, "serialize", source, "-o", ir], check=True, capture_output=True
    )
    # A current schedule also exercises non-unity power factors.
    if mode == 2:
        document = json.loads(ir.read_text())
        row = document["value"]["data"]["hvdc"][0]
        row["qf"], row["qt"] = -0.1 * row["pf"], -0.2 * row["pt"]
        ir.write_text(json.dumps(document))
    # At 500 kV, a 35 MW demand and a 70 A schedule both price a
    # 2.5 ohm circuit at 0.01225 MW loss. A negative SETVL is paid
    # at the inverter, so it is the sending end that gains the drop.
    loss = 2.5 * 0.07**2
    sent = 35.0 + loss if demand < 0 else 35.0
    received = sent - loss
    for target in ("xiidm", "jiidm"):
        out = source.with_suffix("." + target)
        subprocess.run(
            [binary, "convert", ir, "--to", target, "-o", out],
            check=True,
            capture_output=True,
        )
        net = pp.network.load(str(out))
        lines = net.get_hvdc_lines(all_attributes=True)
        assert len(lines) == 1
        wire = lines.iloc[0]
        assert wire.nominal_v == 500.0
        assert bool(wire.connected1) == bool(wire.connected2) == bool(mode)
        assert net.get_vsc_converter_stations().empty
        stations = net.get_lcc_converter_stations()
        assert len(stations) == 2
        if mode != 2:
            assert (stations.power_factor == 1.0).all()
        if demand > 0:
            assert wire.r == 2.5
        if mode == 0:
            continue
        result = pp.loadflow.run_ac(net)
        assert (
            len(result) == 1
            and result[0].status == pp.loadflow.ComponentStatus.CONVERGED
        )
        p = net.get_lcc_converter_stations().p
        assert math.isclose(p.loc[wire.converter_station1_id], sent, abs_tol=1e-8)
        assert math.isclose(p.loc[wire.converter_station2_id], -received, abs_tol=1e-8)
        if mode == 2:
            # PowSyBl represents powerFactor in single precision.
            q = net.get_lcc_converter_stations().q
            assert math.isclose(
                q.loc[wire.converter_station1_id], 0.1 * sent, abs_tol=1e-5
            )
            assert math.isclose(
                q.loc[wire.converter_station2_id], 0.2 * received, abs_tol=1e-5
            )
        if mode == 1 and demand > 0:
            # A solver which simply replayed stored terminal p would miss this.
            net.update_hvdc_lines(id=lines.index[0], r=0.0)
            result = pp.loadflow.run_ac(net)
            assert result[0].status == pp.loadflow.ComponentStatus.CONVERGED
            bad = net.get_lcc_converter_stations().p.loc[wire.converter_station2_id]
            assert math.isclose(bad, -sent, abs_tol=1e-8)
            assert abs(bad + received) > 0.01


if __name__ == "__main__":
    with tempfile.TemporaryDirectory() as tmp:
        for mode, demand in ((1, 35), (2, 70), (1, -35), (0, 35)):
            check_schedule(Path(sys.argv[1]).resolve(), Path(tmp), mode, demand)
    print("PSS/E LCC passed six fresh AC solves, two offline imports and two controls")
