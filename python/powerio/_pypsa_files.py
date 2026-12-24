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



def _static_network(module, directory: Path):
    import shutil

    import powerio as pio
    csv = pio.emit(module, "pypsa-csv")
    if directory.exists():
        shutil.rmtree(directory)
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


# A transformer's per unit impedances use its own s_nom as their base.
_TRANSFORMER_IMPEDANCE = ("r", "x", "b", "g")


def _fixed_rating_bases(series) -> dict[int, float]:
    """One s_nom for each branch whose rating varies across snapshots.

    PyPSA varies a flow bound only through s_max_pu: s_nom is static, and is a
    transformer's impedance base. The CSV writer derives each point's s_nom
    from that point's rating, so a branch whose rating varies is restated on
    one positive s_nom: its first finite positive rating, otherwise the system
    base, which is the s_nom the writer gives an unlimited branch.
    """
    import math

    ratings = []
    for point in series:
        network = getattr(point, "network", point)
        ratings.append([branch["rate_a"] for branch in network.branches])
    base = getattr(series[0], "network", series[0]).base_mva
    bases = {}
    for index, values in enumerate(zip(*ratings, strict=True)):
        if any(value != values[0] for value in values):
            bases[index] = next((value for value in values if 0.0 < value < math.inf), base)
    return bases


def _restate_ratings(static, bases: dict[int, float], prefix: str, impedance: bool) -> None:
    """Restate the varying branches in a static table on their fixed s_nom."""
    for index, s_nom in bases.items():
        # The CSV writer names a branch after its position among all branches.
        name = f"{prefix}_{index + 1}"
        if name not in static.index:
            continue
        current = float(static.at[name, "s_nom"])
        if current == s_nom:
            continue
        multiplier = float(static.at[name, "s_max_pu"])
        rating = 0.0 if current == 0.0 or multiplier == 0.0 else current * multiplier
        static.at[name, "s_nom"] = s_nom
        static.at[name, "s_max_pu"] = rating / s_nom
        if impedance:
            for column in ("r", "x"):
                static.at[name, column] = static.at[name, column] * s_nom / current
            for column in ("b", "g"):
                static.at[name, column] = static.at[name, column] * current / s_nom


def _network(module, directory: Path):
    import numpy as np
    import pandas as pd

    import powerio as pio
    if not isinstance(module.value, pio.TimeSeries):
        return _static_network(module, directory / "csv")
    series = module.value
    if not len(series):
        raise ValueError("A PyPSA time series needs at least one snapshot")
    if len(series) > MAX_FILES:
        raise ValueError("PyPSA export exceeds the bounded snapshot limit")
    labels = [point.label for point in series.time_points]
    if len(set(labels)) != len(labels):
        raise ValueError("PyPSA snapshots require unique labels")
    try:
        snapshots = pd.DatetimeIndex(pd.to_datetime(labels, format="ISO8601"))
    except ValueError:
        snapshots = pd.Index(labels, name="snapshot")
    network = None
    diagnostics = []
    dynamic: dict[tuple[str, str], list[Any]] = {}
    expanded_bytes = 0

    def collect(name, column, row):
        nonlocal expanded_bytes
        values = row.to_numpy(copy=True)
        expanded_bytes += values.nbytes
        if expanded_bytes > MAX_BYTES:
            raise ValueError("PyPSA temporal arrays exceed the 64 MiB acquisition limit")
        dynamic.setdefault((name, column), []).append(values)

    bases = _fixed_rating_bases(series)
    for index, point in enumerate(series):
        current, findings = _static_network(pio.PioModule.from_value(point), directory / "csv")
        diagnostics.extend(findings)
        _restate_ratings(current.components["lines"].static, bases, "line", impedance=False)
        _restate_ratings(current.components["transformers"].static, bases, "transformer", impedance=True)
        # A fresh CSV contains one snapshot. A retained CSV can contain
        # the entire original series, including no solved results at all.
        # Read the point before set_snapshots reindexes the first frame.
        buses = current.components["buses"]
        for column in ("v_mag_pu", "v_ang"):
            frame = buses.dynamic[column]
            if frame.empty:
                continue
            if len(frame) not in (1, len(series)):
                raise ValueError(f"Unexpected PyPSA snapshot count for buses.{column}")
            row = frame.iloc[0 if len(frame) == 1 else index]
            collect("buses", column, row.loc[buses.static.index])
        if network is None:
            network = current
            network.set_snapshots(snapshots)
        for name, component in network.components.items():
            first = component.static
            following = current.components[name].static
            if not first.index.equals(following.index) or not first.columns.equals(following.columns):
                raise ValueError(f"PyPSA temporal export requires a fixed component inventory: {name}")
            for column in first.columns:
                varying = column in component.defaults.index and bool(component.defaults.loc[column, "varying"])
                if varying:
                    collect(name, column, following[column])
                elif not first[column].equals(following[column]):
                    # Restating a transformer on its fixed s_nom rescales its
                    # impedances, which can differ from the first point's in
                    # the last digit.
                    if name == "transformers" and column in _TRANSFORMER_IMPEDANCE and np.allclose(
                        first[column].to_numpy(dtype=float),
                        following[column].to_numpy(dtype=float),
                        rtol=1e-12,
                        atol=0.0,
                    ):
                        continue
                    raise ValueError(f"PyPSA cannot vary static attribute {name}.{column} across snapshots")
    assert network is not None
    for (name, column), values in dynamic.items():
        component = network.components[name]
        # Constant dispatch can stay scalar. Bus results need a frame even
        # when the solved voltage is identical across all snapshots.
        frame = pd.DataFrame(values, index=snapshots, columns=component.static.index)
        equal = frame.eq(frame.iloc[0]) | (frame.isna() & frame.iloc[0].isna())
        if column not in component.static or not equal.all().all():
            component.dynamic[column] = frame
    for index, point in enumerate(series.time_points):
        if point.duration_seconds is not None:
            network.snapshot_weightings.iloc[index, :] = point.duration_seconds / 3600.0
    return network, diagnostics
