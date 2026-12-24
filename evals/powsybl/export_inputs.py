#!/usr/bin/env python3
"""Export PowSybl generated XIIDM and CGMES inputs for the external gate."""

from __future__ import annotations

import argparse
from pathlib import Path

import pypowsybl as pp

from check_outputs import (
    EUROSTAG_RELATIVE,
    IIDM_VERSIONS,
    REMOTE_CONTROL_RELATIVE,
    check_powsybl_version,
    load_checked,
)


def main() -> None:
    parser = argparse.ArgumentParser()
    parser.add_argument("powsybl_core", type=Path)
    parser.add_argument("output_dir", type=Path)
    args = parser.parse_args()

    check_powsybl_version()
    output_dir = args.output_dir.resolve()
    output_dir.mkdir(parents=True, exist_ok=True)
    network = load_checked(
        args.powsybl_core.resolve() / REMOTE_CONTROL_RELATIVE,
        "PowSybl export source",
    )

    for version in range(12, 18):
        network.save(
            output_dir / f"powsybl-xiidm-1-{version}.xiidm",
            "XIIDM",
            {"iidm.export.xml.version": f"1.{version}"},
        )

    # The eurostag tutorial network is representable in every IIDM version,
    # so PowSybl writes it in each version and in both encodings.
    eurostag = load_checked(
        args.powsybl_core.resolve() / EUROSTAG_RELATIVE,
        "PowSybl eurostag export source",
    )
    for version in IIDM_VERSIONS:
        eurostag.save(
            output_dir / f"powsybl-eurostag-xiidm-1-{version}.xiidm",
            "XIIDM",
            {"iidm.export.xml.version": f"1.{version}"},
        )
        eurostag.save(
            output_dir / f"powsybl-eurostag-jiidm-1-{version}.jiidm",
            "JIIDM",
            {"iidm.export.xml.version": f"1.{version}"},
        )

    # Core 7.4.3 cannot export a null tap regulation mode from the pinned
    # Core 7.3.0 fixture to CGMES. Let the native writer supply its defaults
    # for this export only. The PowerIO inputs above stay on XIIDM 1.12–1.17.
    network = pp.network.load_from_string(
        "remoteControl.xiidm",
        network.save_to_string("XIIDM", {"iidm.export.xml.version": "1.18"}),
    )
    for cim_version, label in (("16", "2415"), ("100", "30")):
        network.save(
            output_dir / f"powsybl-cgmes-{label}.zip",
            "CGMES",
            {
                "iidm.export.cgmes.base-name": f"powsybl-cgmes-{label}",
                "iidm.export.cgmes.cim-version": cim_version,
                "iidm.export.cgmes.profiles": "EQ,TP,SSH,SV",
            },
        )


if __name__ == "__main__":
    main()
