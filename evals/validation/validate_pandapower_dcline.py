"""Check directional dcline powers against independent pandapower power flows.

Run with the installed PowerIO wheel and the validation requirements. The
native OPF equation differs from runpp and is outside this comparison.
"""

import io
import math

import pandapower as pp

import powerio


def native_grid(base, transfer):
    grid = pp.create_empty_network(sn_mva=base)
    a, b = [pp.create_bus(grid, vn_kv=110) for _ in range(2)]
    pp.create_ext_grid(grid, a, vm_pu=1.01)
    pp.create_line_from_parameters(grid, a, b, 1, 0.1, 0.2, 0, 2)
    pp.create_load(grid, b, p_mw=20, q_mvar=3)
    pp.create_dcline(
        grid,
        a,
        b,
        p_mw=transfer,
        loss_mw=1,
        loss_percent=2,
        max_p_mw=200,
        vm_from_pu=1.01,
        vm_to_pu=0.99,
        min_q_from_mvar=-70,
        max_q_from_mvar=80,
        min_q_to_mvar=-90,
        max_q_to_mvar=100,
    )
    return grid


def solve(grid):
    pp.runpp(grid, init="flat", numba=False)
    if not grid.converged:
        raise AssertionError("native runpp did not converge")
    return tuple(grid.res_dcline.loc[0, ["p_from_mw", "p_to_mw", "pl_mw"]])


def compare(actual, expected):
    for left, right in zip(actual, expected, strict=True):
        if not math.isclose(left, right, rel_tol=1e-10, abs_tol=1e-9):
            raise AssertionError(f"got {actual}, expected {expected}")


def check(base, transfer):
    native = native_grid(base, transfer)
    source = pp.to_json(native)
    truth = solve(native)
    module = powerio.parse(io.StringIO(source), format="pandapower-json")
    if powerio.emit(module, "pandapower-json").text != source:
        raise AssertionError("unchanged dcline source did not replay")
    restored = powerio.deserialize(io.StringIO(powerio.serialize(module).text))
    for value in (module.value, restored.value):
        for net, scale in ((value, 1), (value.to_normalized(), base)):
            link = net.hvdc[0]
            pf, pt = scale * link["pf"], scale * link["pt"]
            compare((pf, -pt, pf - pt), truth)
    fresh = pp.from_json_string(powerio.emit(restored, "pandapower-json").text)
    columns = [
        "from_bus",
        "to_bus",
        "p_mw",
        "loss_mw",
        "loss_percent",
        "max_p_mw",
        "vm_from_pu",
        "vm_to_pu",
        "min_q_from_mvar",
        "max_q_from_mvar",
        "min_q_to_mvar",
        "max_q_to_mvar",
    ]
    compare(tuple(fresh.dcline.loc[0, columns]), tuple(native.dcline.loc[0, columns]))
    compare(solve(fresh), truth)
    if transfer < 0:
        # The former reader applied the forward loss law to a negative setpoint.
        try:
            compare((transfer, 1 - 0.98 * transfer, 1 + 0.02 * transfer), truth)
        except AssertionError:
            return
        raise AssertionError("the incorrect signed loss law passed the oracle")


if __name__ == "__main__":
    for base_mva in (1, 100):
        for p_mw in (-100, -0.5, 0, 100):
            check(base_mva, p_mw)
    print(f"pandapower {pp.__version__} agreed on all eight dcline power flows")
