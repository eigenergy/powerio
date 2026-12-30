"""Bounded Sienna document/HDF5 bundles with durable structured array retention.

The electrical value owns supported component fields. The module extension
keeps companion arrays and their format metadata through PowerIO IR; forecast
and planning semantics remain stated by the original Sienna associations.
"""
from __future__ import annotations

import base64
import binascii
import io
import json
import os
from pathlib import Path
from typing import Any

from ._hdf5 import checked_objects

KEY = "org.eigenergy.powerio.sienna.arrays"
MAX_BYTES = 64 << 20
MAX_ITEMS = 4096
FORMATS = {"sienna-bundle": "sienna-json", **{f"sienna-0-{i}-bundle": f"sienna-0-{i}-json" for i in range(1, 5)}}


def _name(value: str) -> str:
    if not isinstance(value, str) or not value or value in {".", ".."} or any(c in value for c in ("/", "\\", "\x00", ":")):
        raise ValueError("Sienna companion must be a single relative filename")
    return value


def _array(value):
    import numpy as np
    array = np.asarray(value)
    if array.dtype.kind not in "biufSU":
        raise ValueError(f"Unsupported HDF5 value type {array.dtype}")
    if array.nbytes > MAX_BYTES:
        raise ValueError("HDF5 array exceeds the 64 MiB limit")
    record = {"dtype": array.dtype.str, "shape": list(array.shape)}
    if array.dtype.kind in "biuf":
        # HDF5 reads into C-order arrays. Keep byte order, signed zero and
        # NaN payloads, without boxing every element in Python and Rust.
        record["encoding"] = "base64"
        record["values"] = base64.b64encode(array).decode("ascii")
        return record
    values = array.reshape(-1).tolist()
    record["values"] = values
    if array.dtype.kind == "S":
        # Fixed-width strings are bytes. UTF-8 text stays readable in IR;
        # other bytes are stated as hex so JSON carries them unchanged.
        try:
            record["values"] = [v.decode("utf-8") for v in values]
        except UnicodeDecodeError:
            record["encoding"] = "hex"
            record["values"] = [v.hex() for v in values]
    return record


def _decode(value):
    import numpy as np
    dtype = np.dtype(value["dtype"])
    shape = value["shape"]
    if dtype.kind not in "biufSU" or len(shape) > 8 or any(not isinstance(n, int) or n < 0 for n in shape):
        raise ValueError("Invalid HDF5 array metadata")
    if not 0 < dtype.itemsize <= MAX_BYTES:
        raise ValueError("Invalid HDF5 array width")
    count = 1
    for n in shape:
        count *= n
        if count * dtype.itemsize > MAX_BYTES:
            raise ValueError("HDF5 array exceeds the 64 MiB limit")
    values = value["values"]
    if value.get("encoding") == "base64":
        size = count * dtype.itemsize
        if dtype.kind not in "biuf" or not isinstance(values, str) or len(values) != 4 * ((size + 2) // 3):
            raise ValueError("Invalid HDF5 binary array metadata")
        try:
            data = base64.b64decode(values, validate=True)
        except (ValueError, binascii.Error) as exc:
            raise ValueError("Invalid HDF5 base64 data") from exc
        if len(data) != size:
            raise ValueError("HDF5 array shape does not match bytes")
        return np.frombuffer(data, dtype=dtype).reshape(shape)
    # Older extensions stored a list of numbers or nonfinite strings.
    if not isinstance(values, list) or (dtype.kind != "S" and "encoding" in value):
        raise ValueError("Invalid HDF5 array encoding")
    if count != len(values):
        raise ValueError("HDF5 array shape does not match values")
    if dtype.kind == "S":
        encoding = value.get("encoding", "utf-8")
        if encoding not in {"utf-8", "hex"} or not all(isinstance(v, str) for v in values):
            raise ValueError("Invalid HDF5 string values")
        values = [bytes.fromhex(v) if encoding == "hex" else v.encode("utf-8") for v in values]
    return np.asarray(values, dtype=dtype).reshape(shape)


def _read_hdf(data: bytes) -> str:
    """The companion's array records as JSON text, serialized once."""
    import h5py
    import numpy as np
    total = 0
    overhead = 0
    records: list[dict[str, Any]] = []
    with h5py.File(io.BytesIO(data), "r") as store:
        for path, group, size in checked_objects(store, minimum_width=1, check_name=_name):
            if len(records) >= MAX_ITEMS:
                raise ValueError("Sienna companion exceeds acquisition limits")
            attrs = {}
            total += size
            for key, value in group.attrs.items():
                total += np.asarray(value).nbytes
                if total > MAX_BYTES:
                    raise ValueError("Expanded HDF5 arrays exceed the 64 MiB limit")
                attrs[key] = _array(value)
            if total > MAX_BYTES:
                raise ValueError("Expanded HDF5 arrays exceed the 64 MiB limit")
            record: dict[str, Any] = {"path": path, "attributes": attrs}
            if isinstance(group, h5py.Dataset):
                record["array"] = _array(group[()])
            for item in (*attrs.values(), record.get("array")):
                if item is not None and item.get("encoding") == "base64":
                    # Charge the raw bytes to the budget, excluding only
                    # base64 expansion. Padding is at most two bytes.
                    overhead += len(item["values"]) // 4
            records.append(record)
    text = json.dumps(records)
    if len(text) - overhead > MAX_BYTES:
        raise ValueError("Structured HDF5 arrays exceed the 64 MiB limit")
    return text


def _write_hdf(records):
    import h5py
    if not isinstance(records, list) or len(records) > MAX_ITEMS:
        raise ValueError("Invalid Sienna array records")
    buffer = io.BytesIO()
    total = 0
    seen = set()
    with h5py.File(buffer, "w") as store:
        for record in records:
            path = record["path"]
            if path in seen:
                raise ValueError("Duplicate HDF5 path")
            seen.add(path)
            for part in path.split("/") if path else []:
                _name(part)
            if "array" in record:
                array = _decode(record["array"])
                total += array.nbytes
                if total > MAX_BYTES:
                    raise ValueError("Expanded HDF5 arrays exceed the 64 MiB limit")
                obj = store.create_dataset(path, data=array)
            else:
                obj = store.require_group(path) if path else store
            for key, value in record["attributes"].items():
                array = _decode(value)
                total += array.nbytes
                if total > MAX_BYTES:
                    raise ValueError("HDF5 attributes exceed the 64 MiB limit")
                # A 0-d array keeps its stored type. h5py has no numpy
                # unicode type, so text becomes a variable-length string.
                obj.attrs[key] = array.item() if array.dtype.kind == "U" else array
    data = buffer.getvalue()
    if len(data) > MAX_BYTES:
        raise ValueError("HDF5 output exceeds the 64 MiB limit")
    return data


def parse(source: Any, format: str, *, name=None, acquisition_root=None, named_buffers=None):
    import powerio as pio
    if isinstance(source, (str, os.PathLike)):
        if name is not None or named_buffers is not None:
            raise ValueError("Path input cannot also supply name or named_buffers")
        path = Path(source)
        root = Path(acquisition_root).resolve() if acquisition_root is not None else path.parent.resolve()
        if not path.resolve().is_relative_to(root):
            raise ValueError("Sienna document is outside acquisition_root")
        if path.stat().st_size > MAX_BYTES:
            raise ValueError("Sienna document exceeds the 64 MiB limit")
        data = path.read_bytes()
        source_name = path.name
    else:
        if acquisition_root is not None:
            raise ValueError("Memory input uses named_buffers for companions")
        data = bytes(source) if isinstance(source, (bytes, bytearray, memoryview)) else source.read(MAX_BYTES + 1)
        source_name = name or "system.json"
        root = None
        path = None
    if isinstance(data, str):
        data = data.encode()
    if len(data) > MAX_BYTES:
        raise ValueError("Sienna document exceeds the 64 MiB limit")
    module = pio.parse(data, format=FORMATS[format], name=source_name)
    filename = module._inner._sienna_companion()
    if filename:
        filename = _name(filename)
        if path is not None:
            assert root is not None
            companion = path.parent / filename
            if not companion.resolve().is_relative_to(root):
                raise ValueError("Sienna companion is outside acquisition_root")
            if companion.stat().st_size + len(data) > MAX_BYTES:
                raise ValueError("Sienna bundle exceeds the 64 MiB limit")
            companion_data = companion.read_bytes()
        else:
            if named_buffers is None or filename not in named_buffers:
                raise ValueError(f"Missing Sienna companion {filename}")
            companion_data = bytes(named_buffers[filename])
        if len(companion_data) + len(data) > MAX_BYTES:
            raise ValueError("Sienna bundle exceeds the 64 MiB limit")
        # The text json.dumps({"filename": ..., "arrays": records}) would
        # produce, without serializing the records a second time.
        extension = '{"filename": ' + json.dumps(filename) + ', "arrays": ' + _read_hdf(companion_data) + "}"
        module._inner._attach_sienna_arrays(extension)
    return module


def emit(module, format: str, destination=None):
    import powerio as pio
    native = module._inner._emit_sienna_bundle(FORMATS[format])
    if native is None:
        # A fresh electrical case has no companion to migrate.
        result = pio.emit(module, FORMATS[format])
        document = result.artifacts[0].data
        diagnostics = result.diagnostics
        filename = None
    else:
        document, filename, diagnostics = native
    files = {}
    if filename:
        filename = _name(filename)
        if filename == "system.json":
            raise ValueError("Companion name collides with system.json")
        extension = module.extension(KEY)
        if extension is None:
            raise ValueError("Sienna companion arrays are missing from this module")
        files[filename] = _write_hdf(extension["arrays"])
    files["system.json"] = document
    if sum(map(len, files.values())) > MAX_BYTES:
        raise ValueError("Sienna output bundle exceeds the 64 MiB limit")
    artifacts = tuple(pio.Artifact(name=k, data=v, path=None) for k, v in files.items())
    if destination is not None:
        if not isinstance(destination, (str, os.PathLike)):
            raise TypeError("Sienna bundles require a directory destination")
        target = Path(destination)
        # Reserve the destination before creating files; never overwrite it.
        target.mkdir()
        written = []
        try:
            for filename, data in files.items():
                output = target / filename
                with output.open("xb") as stream:
                    stream.write(data)
                written.append(output)
        except BaseException:
            for output in written:
                output.unlink(missing_ok=True)
            target.rmdir()
            raise
        artifacts = tuple(pio.Artifact(name=k, data=None, path=os.fspath(target / k)) for k in files)
    return pio.EmitResult(artifacts=artifacts, layout="directory", fidelity="canonical", diagnostics=tuple(diagnostics))
