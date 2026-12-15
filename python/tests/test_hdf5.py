"""Exercise both optional transports on small synthetic containers."""

import pytest
from powerio._hdf5 import checked_objects

from powerio import _pypsa_files, _sienna_files

h5py = pytest.importorskip("h5py")


@pytest.mark.parametrize("kind", ["alias", "cycle", "soft", "external", "storage", "virtual", "null"])
def test_rejected_hdf5_objects(tmp_path, kind):
    path = tmp_path / "test.h5"
    with h5py.File(path, "w") as store:
        data = store.create_dataset("a", data=[1])
        if kind == "alias":
            store["b"] = data
        elif kind == "cycle":
            store["b"] = store["/"]
        elif kind == "soft":
            store["b"] = h5py.SoftLink("/a")
        elif kind == "external":
            store["b"] = h5py.ExternalLink("absent.h5", "/b")
        elif kind == "storage":
            store.create_dataset("b", (1,), dtype="i4", external=[("absent.dat", 0, 4)])
        elif kind == "virtual":
            layout = h5py.VirtualLayout(shape=(1,), dtype="i4")
            layout[:] = h5py.VirtualSource("absent.h5", "b", shape=(1,))
            store.create_virtual_dataset("b", layout)
        else:
            store.create_dataset("b", dtype="i4")
    with pytest.raises(ValueError, match="HDF5"):
        _pypsa_files._check_size(path)
    with pytest.raises(ValueError, match="HDF5"):
        _sienna_files._read_hdf(path.read_bytes())


def test_profile_widths_and_order(tmp_path):
    with h5py.File(tmp_path / "test.h5", "w") as store:
        store.create_dataset("parent/child", (3,), dtype="u1")
        store.create_dataset("z", (2,), dtype="f8")
        for width, expected in ((1, 3), (8, 24)):
            assert [(name, size) for name, _, size in checked_objects(store, minimum_width=width)] == [
                ("", 0), ("parent", 0), ("parent/child", expected), ("z", 16),
            ]
