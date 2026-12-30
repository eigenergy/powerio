"""Sienna companion strings keep their stored bytes through PowerIO IR."""
import json
from pathlib import Path

import pytest

h5py = pytest.importorskip("h5py")
import numpy as np  # noqa: E402

import powerio as pio  # noqa: E402


@pytest.mark.parametrize("raw", ["café".encode(), b"\xff\xfe"], ids=["utf8", "binary"])
def test_fixed_width_companion_strings_keep_their_bytes(tmp_path, raw):
    case = Path(__file__).resolve().parents[2] / "tests/data/case9.m"
    document = json.loads(pio.emit(pio.parse(case), "sienna-0-4-json").text)
    document["time_series_storage_file"] = "series.h5"
    names = np.array([raw, b"plain"], dtype="S8")
    path = tmp_path / "series.h5"
    with h5py.File(path, "w") as store:
        store["names"] = names
        store["names"].attrs["label"] = np.bytes_(raw)
        store["names"].attrs["count"] = np.int32(2)
    module = pio.parse(
        json.dumps(document).encode(),
        format="sienna-0-4-bundle",
        named_buffers={"series.h5": path.read_bytes()},
    )
    module = pio.deserialize(pio.serialize(module).artifacts[0].data)
    output = tmp_path / "out"
    pio.emit(module, "sienna-0-4-bundle", output)
    with h5py.File(output / "series.h5", "r") as store:
        assert store["names"].dtype == names.dtype
        assert store["names"][()].tolist() == names.tolist()
        assert store["names"].attrs["label"] == np.bytes_(raw)
        assert store["names"].attrs["count"].dtype == np.int32


def test_binary_arrays_keep_bits_and_read_legacy_lists(tmp_path):
    from powerio import _sienna_files as files

    # Include a non-default NaN payload and a negative zero.
    data = np.array([0x7ff8000000001234, 0x8000000000000000], dtype=">u8").view(">f8")
    path = tmp_path / "series.h5"
    with h5py.File(path, "w") as store:
        store["values"] = data
        store["values"].attrs["valid"] = np.bool_(True)
        store["empty"] = np.empty((0, 4), dtype="<i2")
    doc = json.loads(pio.emit(pio.parse(Path(__file__).resolve().parents[2] / "tests/data/case9.m"),
                              "sienna-json").text)
    doc["time_series_storage_file"] = path.name
    module = pio.parse(json.dumps(doc).encode(), format="sienna-bundle", named_buffers={path.name: path.read_bytes()})
    restored = pio.deserialize(pio.serialize(module).artifacts[0].data)
    records = restored.extension(files.KEY)
    array = next(r["array"] for r in records["arrays"] if r["path"] == "values")
    assert array["encoding"] == "base64"
    out = tmp_path / "out"
    pio.emit(restored, "sienna-bundle", out)
    with h5py.File(out / path.name) as store:
        assert store["values"].dtype == data.dtype
        assert store["values"][()].tobytes() == data.tobytes()
        assert store["values"].attrs["valid"]
        assert store["empty"].shape == (0, 4)

    array.pop("encoding")
    array["values"] = ["-inf", 1.25]
    legacy = restored.with_extension(files.KEY, records)
    pio.emit(pio.deserialize(pio.serialize(legacy).artifacts[0].data), "sienna-bundle", tmp_path / "legacy")
    with h5py.File(tmp_path / "legacy" / path.name) as store:
        np.testing.assert_array_equal(store["values"][()], [-np.inf, 1.25])


@pytest.mark.parametrize("values", ["!!!!", "AQ==", "AAAAAA==", ["AAAA"]])
def test_binary_arrays_validate_shape_and_bytes(values):
    from powerio._sienna_files import _decode

    with pytest.raises(ValueError, match="HDF5"):
        _decode({"dtype": "<i2", "shape": [1], "encoding": "base64", "values": values})


def test_bundle_migration_requires_owner_and_preserves_load_base(tmp_path):
    case = Path(__file__).resolve().parents[2] / "tests/data/case9.m"
    document = json.loads(pio.emit(pio.parse(case), "sienna-0-4-json").text)
    load = document["components"]["PowerLoad"][0]
    load["base_power"] = 50.0
    document["time_series_storage_file"] = "series.h5"
    row = {"owner_category": "Component", "owner_type": "PowerLoad", "owner_id": load["id"],
           "unit_system": "COMPONENT_BASE", "time_reference": "zoneless", "initial_timestamp": "2030-01-01T00:00:00"}
    document["time_series_associations"] = [row]
    path = tmp_path / "series.h5"
    with h5py.File(path, "w") as store:
        store["values"] = [1., 2.]

    def emit():
        module = pio.parse(json.dumps(document).encode(), format="sienna-bundle",
                           named_buffers={path.name: path.read_bytes()})
        return pio.emit(module, "sienna-0-2-bundle")

    out = json.loads(next(a.data for a in emit().artifacts if a.name == "system.json"))
    assert out["components"]["PowerLoad"][0]["base_power"] == 50.0
    assert out["time_series_associations"][0]["initial_timestamp"] == "2030-01-01T00:00:00Z"
    row["initial_timestamp"] += "+03:00"
    with pytest.raises(Exception, match="nonzero UTC offset"):
        emit()
    row["owner_id"] = 99999
    with pytest.raises(Exception, match="owner retained"):
        emit()


def test_replay_checks_owners_and_keeps_typed_values(tmp_path):
    case = Path(__file__).resolve().parents[2] / "tests/data/case9.m"
    doc = json.loads(pio.emit(pio.parse(case), "sienna-json").text)
    doc["time_series_storage_file"] = "series.h5"
    path = tmp_path / "series.h5"
    with h5py.File(path, "w") as store:
        store["values"] = [1., 2.]

    def parse():
        return pio.parse(json.dumps(doc).encode(), format="sienna-bundle",
                         named_buffers={path.name: path.read_bytes()})

    module = parse()
    key = "org.eigenergy.powerio.sienna"
    same = module.with_extension(key, module.extension(key))
    assert pio.emit(same, "sienna-json").artifacts[0].data == json.dumps(doc).encode()
    other = pio.parse(case).with_extension(key, doc)
    assert pio.emit(other, "matpower").artifacts[0].data == case.read_bytes()
    projected = pio.emit(module.to_dc_pf_instance(), "sienna-bundle")
    assert {a.name for a in projected.artifacts} == {"system.json", path.name}
    assert any(d.code == "EMIT.CALCULATION.DATA_OMITTED" for d in projected.diagnostics)
    doc["components"]["PowerLoad"][0]["active_power"] = 397.
    replaced = module.with_extension("org.eigenergy.powerio.sienna", doc)
    result = pio.emit(replaced, "sienna-bundle")
    system = json.loads(next(a.data for a in result.artifacts if a.name == "system.json"))
    assert system["components"]["PowerLoad"][0]["active_power"] == 90.
    doc["time_series_associations"] = [{"owner_type": "PowerLoad", "owner_id": 99999,
                                       "unit_system": "COMPONENT_BASE"}]
    with pytest.raises(Exception, match="retained component owner"):
        pio.emit(parse(), "sienna-bundle")


def test_array_budget_excludes_binary_encoding_overhead(monkeypatch, tmp_path):
    from powerio import _sienna_files as files

    monkeypatch.setattr(files, "MAX_BYTES", 65536)
    path = tmp_path / "series.h5"
    with h5py.File(path, "w") as store:
        store["values"] = np.zeros(6144, dtype=np.float64)
    records = files._read_hdf(path.read_bytes())
    assert len(records) > files.MAX_BYTES
    assert len(files._write_hdf(json.loads(records))) < files.MAX_BYTES


def test_sparse_bundle_replays_source_and_normalizes_only_timestamps(tmp_path):
    case = Path(__file__).resolve().parents[2] / "tests/data/case9.m"
    doc = json.loads(pio.emit(pio.parse(case), "sienna-0-4-json").text)
    load = doc["components"]["PowerLoad"][0]
    load["custom"] = {"operator": "north"}
    doc["time_series_storage_file"] = "series.h5"
    association = {
        "owner_category": "Component", "owner_type": "PowerLoad", "owner_id": load["id"],
        "unit_system": "COMPONENT_BASE", "time_reference": "zoneless",
        "initial_timestamp": "2030-01-01T00:00:00",
    }
    doc["time_series_associations"] = [association]
    path = tmp_path / "series.h5"
    with h5py.File(path, "w") as store:
        store["values"] = [1., 2.]

    def round_trip():
        source = b"\xef\xbb\xbf" + json.dumps(doc, separators=(",", ":")).encode()
        module = pio.parse(source, format="sienna-bundle", named_buffers={path.name: path.read_bytes()})
        retained = module.extension("org.eigenergy.powerio.sienna")
        assert "active_power" not in retained["components"]["PowerLoad"][0]
        result = pio.emit(module, "sienna-bundle")
        return source, next(a.data for a in result.artifacts if a.name == "system.json")

    source, replay = round_trip()
    assert source == replay
    association["initial_timestamp"] += "Z"
    _, normalized = round_trip()
    association["initial_timestamp"] = association["initial_timestamp"].removesuffix("Z")
    assert json.loads(normalized) == doc
