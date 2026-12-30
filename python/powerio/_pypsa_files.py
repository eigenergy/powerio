"""Optional PyPSA NetCDF/HDF5 transport for the shared CSV electrical reader.

PyPSA owns its binary container layouts. The PowerIO reader still determines
which electrical and temporal fields have a typed meaning and reports losses.
Imports are lazy so the base PowerIO package has no Python dependencies.
"""
from __future__ import annotations

import io
import json
import os
from pathlib import Path
from typing import Any

from ._hdf5 import checked_objects

FORMATS = {"pypsa-netcdf": ".nc", "pypsa-hdf5": ".h5"}
MAX_BYTES = 64 << 20
MAX_FILES = 4096


def detect(source: Any, format: str | None) -> str | None:
    if format in FORMATS:
        return format
    if format is not None:
        return None
    if isinstance(source, (str, os.PathLike)):
        suffix = Path(source).suffix.lower()
        if suffix == ".nc":
            return "pypsa-netcdf"
        if suffix in {".h5", ".hdf5"}:
            return "pypsa-hdf5"
    return None


def _dependencies():
    try:
        import pypsa
    except ImportError as exc:
        raise ImportError("Install powerio[pypsa-files] for PyPSA NetCDF/HDF5 exchange") from exc
    return pypsa


def _check_size(path: Path) -> None:
    if path.stat().st_size > MAX_BYTES:
        raise ValueError("PyPSA file exceeds the 64 MiB acquisition limit")
    # Both modern NetCDF and PyPSA HDF5 use HDF5 storage. Bound expanded arrays
    # before asking the external reader to materialize them. Classic NetCDF is
    # already bounded by its uncompressed file size.
    import h5py
    if not h5py.is_hdf5(path):
        return
    total = 0
    with h5py.File(path, "r") as store:
        for name, obj, size in checked_objects(store, minimum_width=8):
            total += size
            if total > MAX_BYTES:
                raise ValueError("PyPSA expanded arrays exceed the 64 MiB acquisition limit")
            if isinstance(obj, h5py.Dataset):
                if (obj.dtype.kind == "O" and h5py.check_string_dtype(obj.dtype) is None
                        and name not in {"meta/values", "crs/values"}):
                    raise ValueError("Object/pickled HDF5 arrays are unsupported; export tabular PyPSA HDF5")


class _GlobalRequested(Exception):
    """A pickle named a global, the only way unpickling can call code."""


class _NoGlobalsCache:
    unpickler: type | None = None


def _no_globals() -> type:
    if _NoGlobalsCache.unpickler is None:
        # pickle, like the other container helpers' imports, loads only when a
        # PyPSA binary source is read, so dispatching other formats stays cheap.
        import pickle

        class _NoGlobals(pickle.Unpickler):
            def find_class(self, module, name):
                raise _GlobalRequested(f"{module}.{name}")

        _NoGlobalsCache.unpickler = _NoGlobals
    return _NoGlobalsCache.unpickler


def _executable_pickle(value: bytes) -> bool:
    """Whether unpickling ``value`` would reach a global.

    PyTables unpickles a bytes attribute that ends in ``.``, running each
    instruction until one fails. It decodes as ASCII first, retries with
    latin-1 when ASCII decoding fails, and retries with ``bytes`` when latin-1
    raises a TypeError. Running the same unpickler with every global refused
    follows those paths exactly, which a separate parse of the opcodes does
    not: it stopped at the first byte it could not read and so never saw a call
    placed before it. Latin-1 decodes every byte, so that run reaches every
    instruction the ASCII attempt would; the ``bytes`` run covers the last
    attempt. Without globals, an instruction only builds plain data, so a
    failure leaves nothing executed.
    """
    for encoding in ("latin1", "bytes"):
        try:
            _no_globals()(io.BytesIO(value), encoding=encoding).load()
        except _GlobalRequested:
            return True
        except Exception:
            continue
    return False


def _string_attributes(obj):
    """Yield each string attribute on ``obj`` with its values as PyTables reads them.

    h5py's attribute reader converts a fixed-length string to a null padded
    copy, and HDF5 stops copying a null terminated string at its first NUL.
    PyTables reads the stored type and keeps every byte, so a pickle placed
    after a NUL reached ``pickle.loads`` unscanned. Reading with the stored
    type as the memory type keeps those bytes. A variable-length string
    reaches both readers as a C string, so both end it at its first NUL.
    """
    import h5py
    import numpy as np

    for index in range(h5py.h5a.get_num_attrs(obj.id)):
        attribute = h5py.h5a.open(obj.id, index=index)
        stored = attribute.get_type()
        if stored.get_class() != h5py.h5t.STRING:
            continue
        # PyTables reads a string attribute with an empty dataspace as b"".
        if attribute.get_space().get_simple_extent_type() == h5py.h5s.NULL:
            continue
        if stored.is_variable_str():
            values = np.empty(attribute.shape, dtype=h5py.special_dtype(vlen=bytes))
            attribute.read(values, mtype=h5py.h5t.py_create(values.dtype))
        else:
            values = np.empty(attribute.shape, dtype=f"S{stored.get_size()}")
            attribute.read(values, mtype=stored)
        yield attribute.get_name(), [bytes(value) for value in values.ravel()]


def _sanitized_hdf(path: Path, destination: Path) -> Path:
    """Read JSON metadata without executing the object pickle PyPSA stores.

    Tables remain in their native HDF5 layout. Pandas only sees a private copy
    with JSON metadata rewritten as tables and attributes checked for executable
    pickle instructions.
    """
    import pickletools
    import shutil

    import h5py
    import pandas as pd
    metadata = {}
    with h5py.File(path, "r") as store:
        def attributes(_name, obj):
            if _name.split("/", 1)[0] in {"meta", "crs"}:
                return
            for name, values in _string_attributes(obj):
                # PyTables 1.x stored FILTERS as a pickle. When a file declares
                # a format below 2.0, PyTables rewrites those bytes before
                # unpickling them, so checking the stored bytes does not check
                # what runs. PyTables 2.0 and later store FILTERS as an integer.
                if name == b"FILTERS":
                    raise ValueError("PyTables 1.x FILTERS attributes are unsupported")
                for raw in values:
                    if len(raw) > MAX_BYTES:
                        raise ValueError("HDF5 metadata exceeds the acquisition limit")
                    if _executable_pickle(raw):
                        raise ValueError("Executable HDF5 attribute serialization is unsupported")
        attributes("", store["/"])
        store.visititems(attributes)
        for key in ("meta", "crs"):
            node = store.get(key)
            if node is None:
                continue
            # The attribute scan skips this subtree because it is deleted below.
            # Without a `values` dataset nothing would be deleted, and its
            # attributes would reach pandas unscanned.
            dataset = node.get("values") if isinstance(node, h5py.Group) else None
            if not isinstance(dataset, h5py.Dataset) or dataset.size != 1:
                raise ValueError(f"Unexpected PyPSA {key} metadata layout")
            raw = bytes(dataset[0])
            if len(raw) > MAX_BYTES:
                raise ValueError("HDF5 metadata exceeds the acquisition limit")
            # Extract a JSON string literal only. No pickle operation is executed,
            # including its numpy reconstruction instructions.
            candidates = []
            for op, argument, _ in pickletools.genops(raw):
                if op.name in {"UNICODE", "BINUNICODE", "SHORT_BINUNICODE", "BINUNICODE8"}:
                    try:
                        value = json.loads(str(argument))
                    except (ValueError, TypeError):
                        continue
                    if isinstance(value, dict):
                        candidates.append(value)
            if len(candidates) != 1:
                raise ValueError(f"PyPSA {key} metadata must contain exactly one JSON object")
            metadata[key] = candidates[0]
    shutil.copyfile(path, destination)
    with h5py.File(destination, "r+") as store:
        for key in metadata:
            del store[key]
    with pd.HDFStore(destination, "a") as store:
        for key, value in metadata.items():
            store.put(key, pd.Series([json.dumps(value)]), format="table")
    return destination

def parse(source: Any, format: str, *, name: str | None = None):
    import tempfile

    import powerio as pio
    pypsa = _dependencies()
    with tempfile.TemporaryDirectory(prefix="powerio-pypsa-") as temporary:
        directory = Path(temporary)
        if isinstance(source, (str, os.PathLike)):
            path = Path(source)
            source_name = os.fspath(source)
        else:
            data = bytes(source) if isinstance(source, (bytes, bytearray, memoryview)) else source.read(MAX_BYTES + 1)
            if not isinstance(data, bytes):
                raise TypeError("PyPSA binary input must supply bytes")
            if len(data) > MAX_BYTES:
                raise ValueError("PyPSA file exceeds the 64 MiB acquisition limit")
            source_name = name or ("network" + FORMATS[format])
            path = directory / ("input" + FORMATS[format])
            path.write_bytes(data)
        _check_size(path)
        network = pypsa.Network()
        if format == "pypsa-netcdf":
            network.import_from_netcdf(path)
        else:
            network.import_from_hdf5(_sanitized_hdf(path, directory / "safe.h5"))
        folder = directory / "csv"
        network.export_to_csv_folder(folder)
        # PyPSA omits columns equal to the default throughout the series.
        # For a solved voltage this loses information: an absent CSV column
        # falls back to the bus setpoint, which can differ from 1 pu.
        vm = network.components["buses"].dynamic["v_mag_pu"]
        if vm.size > MAX_BYTES // 8:
            raise ValueError("PyPSA temporal arrays exceed the 64 MiB acquisition limit")
        if not vm.empty and vm.eq(1.0).all().any():
            vm.reset_index(drop=True).to_csv(folder / "buses-v_mag_pu.csv")
        files: dict[str, bytes] = {}
        total = 0
        for entry in sorted(folder.iterdir()):
            total += entry.stat().st_size
            if total > MAX_BYTES or len(files) >= MAX_FILES:
                raise ValueError("Converted PyPSA CSV exceeds the bounded collection limits")
            files[entry.name] = entry.read_bytes()
        with pio.Collection.from_files(files, name=source_name, max_bytes=MAX_BYTES, max_files=MAX_FILES) as collection:
            candidates = [c for c in collection.inspect()["candidates"] if c["selection"].get("format") == "pypsa-csv"]
            if len(candidates) != 1:
                raise ValueError("PyPSA export did not produce exactly one CSV electrical case")
            result = collection.parse(candidates[0]["selection"])
            if result.incomplete:
                raise ValueError("PyPSA CSV acquisition is incomplete")
            return result.module


def emit(module, format: str, destination: Any = None):
    import tempfile

    import powerio as pio
    _dependencies()
    with tempfile.TemporaryDirectory(prefix="powerio-pypsa-") as temporary:
        directory = Path(temporary)
        network, diagnostics = _network(module, directory)
        output = directory / ("network" + FORMATS[format])
        if format == "pypsa-netcdf":
            network.export_to_netcdf(output)
        else:
            network.export_to_hdf5(output)
        _check_size(output)
        data = output.read_bytes()
    artifact = pio.Artifact(name="network" + FORMATS[format], data=data, path=None)
    if isinstance(destination, (str, os.PathLike)):
        target = Path(destination)
        # Commit without replacing an existing destination, as native emission
        # does. The staging file is on the same filesystem as its destination.
        with tempfile.NamedTemporaryFile(dir=target.parent, prefix=".powerio-", delete=False) as staged:
            staging = Path(staged.name)
            try:
                staged.write(data)
                staged.flush()
                os.fsync(staged.fileno())
                os.link(staging, target)
            finally:
                staging.unlink(missing_ok=True)
        artifact = pio.Artifact(name=target.name, data=None, path=os.fspath(target))
    elif destination is not None:
        if isinstance(destination, io.TextIOBase):
            raise TypeError("PyPSA NetCDF/HDF5 requires a binary destination")
        destination.write(data)
    return pio.EmitResult(artifacts=(artifact,), layout="file", fidelity="canonical", diagnostics=diagnostics)



def _static_network(csv, directory: Path):
    directory.mkdir(parents=True)
    common = Path(csv.artifacts[0].name).parent
    for artifact in csv.artifacts:
        if artifact.data is None:
            raise ValueError("Expected in-memory CSV artifacts")
        relative = Path(artifact.name).relative_to(common)
        path = directory / relative
        if path.parent != directory or relative.is_absolute() or ".." in relative.parts:
            raise ValueError("Unexpected nested PyPSA CSV artifact")
        path.write_bytes(artifact.data)
    network = _dependencies().Network()
    network.import_from_csv_folder(directory)
    return network, list(csv.diagnostics)


def _network(module, directory: Path):
    import numpy as np
    import pandas as pd

    import powerio as pio
    if not isinstance(module.value, pio.TimeSeries):
        return _static_network(pio.emit(module, "pypsa-csv"), directory / "csv")
    series = module.value
    if not len(series):
        raise ValueError("A PyPSA time series needs at least one snapshot")
    if len(series) > MAX_FILES:
        raise ValueError("PyPSA export exceeds the bounded snapshot limit")
    points = series.time_points
    labels = [point.label for point in points]
    if len(set(labels)) != len(labels):
        raise ValueError("PyPSA snapshots require unique labels")
    try:
        snapshots = pd.DatetimeIndex(pd.to_datetime(labels, format="ISO8601"))
    except ValueError:
        snapshots = pd.Index(labels, name="snapshot")
    if not snapshots.is_unique:
        raise ValueError("PyPSA snapshots require unique labels")
    # One static inventory in writer order. Only changing attributes and
    # solved bus state cross the binding as contiguous float64 arrays.
    csv, columns = module._inner._pypsa_series(MAX_BYTES)
    inventory = pio._result_from_native(csv)
    network, diagnostics = _static_network(inventory, directory / "csv")
    if inventory.fidelity == "exact_same_format":
        if len(network.snapshots) != len(points):
            raise ValueError("Unexpected retained PyPSA snapshot count")
        if sum(frame.size * 8 for c in network.components.values()
               for frame in c.dynamic.values()) > MAX_BYTES:
            raise ValueError("PyPSA temporal arrays exceed the 64 MiB acquisition limit")
        # A retained folder may spell the label column "name", or pandas
        # may have inferred integers for labels with leading zeroes. Rename
        # in place. set_snapshots would reindex and lose retained values.
        axis = network.snapshots
        if not isinstance(axis, pd.MultiIndex) and not axis.equals(snapshots) and list(map(str, axis)) != labels:
            network.snapshot_weightings.index = snapshots.rename("snapshot")
            for component in network.components.values():
                for frame in component.dynamic.values():
                    if len(frame):
                        frame.index = network.snapshots
        return network, diagnostics
    network.set_snapshots(snapshots)
    for (name, column), data in columns.items():
        component = network.components[name]
        if column not in component.defaults.index or not component.defaults.at[column, "varying"]:
            raise ValueError(f"PyPSA cannot vary static attribute {name}.{column} across snapshots")
        values = np.frombuffer(data, dtype=np.float64).reshape(len(points), len(component.static))
        component.dynamic[column] = pd.DataFrame(values, index=snapshots, columns=component.static.index)
    for index, point in enumerate(points):
        if point.duration_seconds is not None:
            network.snapshot_weightings.iloc[index, :] = point.duration_seconds / 3600.0
    return network, diagnostics
