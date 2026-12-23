"""Shared structural checks for optional HDF5 readers. Import h5py lazily."""

from collections.abc import Callable, Iterator
from typing import Any


def checked_objects(
    store: Any, *, minimum_width: int, check_name: Callable[[str], str] | None = None
) -> Iterator[tuple[str, Any, int]]:
    """Yield relative path, object and expanded array bytes in depth-first order."""
    import h5py

    def children(group: Any, parent: str) -> Iterator[tuple[str, Any]]:
        for name in group:
            if check_name is not None:
                check_name(name)
            if not isinstance(group.get(name, getlink=True), h5py.HardLink):
                raise ValueError("HDF5 external and soft links are unsupported")
            yield f"{parent}/{name}" if parent else name, group[name]

    seen = set()
    stack = [iter([("", store)])]
    while stack:
        try:
            path, obj = next(stack[-1])
        except StopIteration:
            stack.pop()
            continue
        address = h5py.h5o.get_info(obj.id).addr
        if address in seen:
            raise ValueError("HDF5 aliases and cycles are unsupported")
        seen.add(address)
        size = 0
        if isinstance(obj, h5py.Dataset):
            if obj.is_virtual or obj.external:
                raise ValueError("External HDF5 data is unsupported")
            if obj.size is None:
                raise ValueError("HDF5 null datasets are unsupported")
            size = int(obj.size) * max(obj.dtype.itemsize, minimum_width)
        elif isinstance(obj, h5py.Group):
            stack.append(children(obj, path))
        else:
            raise ValueError("Unsupported HDF5 object")
        yield path, obj, size
