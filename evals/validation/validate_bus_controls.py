"""Compare decoded bus roles to the active controls in native power flows."""

import io

import pandapower as pp
from pandapower.pypower.idx_bus import BUS_TYPE, PQ, PV, REF

import powerio


def pandapower_case(configuration):
    network = pp.create_empty_network(sn_mva=100)
    a, b, c = [pp.create_bus(network, vn_kv=110) for _ in range(3)]
    for i, j in [(a, b), (b, c)]:
        pp.create_line_from_parameters(network, i, j, 1, 0.1, 0.2, 0, 2)
    pp.create_load(network, c, p_mw=15, q_mvar=3)
    if configuration in ("slack-first", "slack-last"):
        first = configuration == "slack-first"
        for slack in (first, not first):
            pp.create_gen(network, a, p_mw=1, slack=slack, vm_pu=1.0, sn_mva=20)
    else:
        pp.create_ext_grid(network, a)
        if configuration == "offline-ext":
            pp.create_ext_grid(network, b, in_service=False)
        elif configuration == "live-pv":
            pp.create_gen(network, b, 1)
            pp.create_ext_grid(network, b, in_service=False)
        else:
            pp.create_gen(
                network, b, 1, slack=configuration == "offline-slack", in_service=False
            )
    return network


def compare_roles(module, expected, label):
    restored = powerio.deserialize(io.StringIO(powerio.serialize(module).text))
    for value in (module.value, restored.value):
        actual = [bus["kind"] for bus in value.buses]
        references = [i for i, kind in enumerate(expected) if kind == "REF"]
        if actual != expected or value.reference_bus_indices() != references:
            raise AssertionError(f"{label} expected {expected}, got {actual}")


def check_pandapower():
    for configuration in (
        "offline-ext",
        "offline-slack",
        "offline-pv",
        "live-pv",
        "slack-first",
        "slack-last",
    ):
        network = pandapower_case(configuration)
        # Decode the original input, independently of the solver's results.
        text = pp.to_json(network)
        pp.runpp(network, numba=False)
        if not network.converged:
            raise AssertionError(f"{configuration} did not converge")
        expected = [
            {PQ: "PQ", PV: "PV", REF: "REF"}[code]
            for code in network._ppc["bus"][:, BUS_TYPE]
        ]
        module = powerio.parse(io.StringIO(text), format="pandapower-json")
        compare_roles(module, expected, configuration)
        if powerio.emit(module, "pandapower-json").text != text:
            raise AssertionError(f"{configuration} did not preserve source bytes")
    print(f"pandapower {pp.__version__} agreed on all six reference and PV assignments")


if __name__ == "__main__":
    check_pandapower()
