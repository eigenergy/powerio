"""Run with a release wheel, PyPSA and h5py. No external cases required.

    python evals/performance/bench_python_files.py

Wall and process CPU times are medians of three calls after one warmup. Formats
still use their native temporary files. Input construction, IR restoration
and independent output checks are outside the timed regions.
"""
import io
import json
import logging
import statistics
import tempfile
import time
from pathlib import Path

import h5py
import numpy as np
import pandas as pd
import pypsa

import powerio as pio


def measure(label, operation):
    operation()
    wall = []
    cpu = []
    for index in range(3):
        start = time.perf_counter()
        process = time.process_time()
        result = operation()
        cpu.append(time.process_time() - process)
        wall.append(time.perf_counter() - start)
        if index != 2:
            del result
    print(
        f"{label}: {statistics.median(wall) * 1000:.1f} ms wall, "
        f"{statistics.median(cpu) * 1000:.1f} ms CPU",
        flush=True,
    )
    return result


def chain(n):
    network = pypsa.Network()
    buses = [f"bus{i}" for i in range(n)]
    network.add("Bus", buses, v_nom=110.0)
    network.add("Generator", "source", bus=buses[0], control="Slack", p_nom=n * 2.0)
    network.add("Line", buses[1:], bus0=buses[:-1], bus1=buses[1:], x=0.1, r=0.01, s_nom=100.0)
    network.add("Load", buses[1:], bus=buses[1:], p_set=1.0)
    return network


def pypsa_files(directory):
    network = chain(500)
    network.set_snapshots(pd.date_range("2026-01-01", periods=48, freq="h"))
    network.loads_t.p_set["bus1"] = np.arange(48, dtype=float)
    network.lines_t.s_max_pu["bus1"] = np.linspace(0.0, 1.0, 48)
    folder = directory / "series"
    network.export_to_csv_folder(folder)
    module = pio.parse(folder).sever_source()
    for target, suffix in [("pypsa-netcdf", ".nc"), ("pypsa-hdf5", ".h5")]:
        out = measure(f"{target} 500 buses x 48", lambda target=target: pio.emit(module, target))
        path = directory / ("case" + suffix)
        path.write_bytes(out.artifacts[0].data)
        native = pypsa.Network(path)
        np.testing.assert_array_equal(native.loads_t.p_set.iloc[:, 0], np.arange(48))
        limits = native.lines_t.s_max_pu.mul(native.lines.s_nom, axis=1)
        np.testing.assert_allclose(limits.iloc[:, 0], np.linspace(0.0, 100.0, 48))


def sienna_files(directory):
    folder = directory / "static"
    chain(1000).export_to_csv_folder(folder)
    doc = json.loads(pio.emit(pio.parse(folder), "sienna-0-4-json").text)
    doc["time_series_storage_file"] = "series.h5"
    source = json.dumps(doc).encode()
    data = np.random.default_rng(848).random((512, 512))
    buffer = io.BytesIO()
    with h5py.File(buffer, "w") as store:
        store["values"] = data
    files = {"series.h5": buffer.getvalue()}
    module = measure("sienna parse 1000 buses", lambda: pio.parse(
        source, format="sienna-bundle", named_buffers=files))
    ir = measure("sienna serialize", lambda: pio.serialize(module)).artifacts[0].data
    print(f"IR bytes: {len(ir)}", flush=True)
    restored = pio.deserialize(ir)
    result = measure("sienna emit restored", lambda: pio.emit(restored, "sienna-bundle"))
    output = {a.name: a.data for a in result.artifacts}
    with h5py.File(io.BytesIO(output["series.h5"])) as store:
        np.testing.assert_array_equal(store["values"][()], data)
    assert len(json.loads(output["system.json"])["components"]["ACBus"]) == 1000


if __name__ == "__main__":
    logging.disable(logging.WARNING)
    with tempfile.TemporaryDirectory() as tmp:
        sienna_files(Path(tmp))
        pypsa_files(Path(tmp))
