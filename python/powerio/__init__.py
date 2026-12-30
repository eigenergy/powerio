"""Parse, transform, and emit power system data.

``parse`` returns a module whose ``value`` is the typed power system object
and whose ``diagnostics`` record what the parser found::

    import powerio as pio

    module = pio.parse("case9.m")
    net = module.value
    print(net.n_buses, net.base_mva)         # 9 100.0
    matpower = pio.emit(module, "matpower")
    emitted = pio.emit(module, "psse", "case9.raw")

    B = net.calc_bprime_matrix()             # scipy.sparse, MATPOWER Bp
    Y = net.calc_admittance_matrix()         # complex csr, G + jB
    G = net.to_networkx()                    # networkx.Graph keyed by bus id

A PyPSA CSV directory parses to a network or a time series, depending on its
declared snapshots and supported series files. A time series keeps its
snapshot axis even when the values are identical. Optional ``powerio[pypsa-files]``
transports carry this electrical profile through PyPSA NetCDF and HDF5 files.

A source that defines a calculation parses to that calculation's typed value.
Use ``isinstance(module.value, ...)`` to branch on the result type.

``import powerio`` and the base parse and emit paths require no
third party Python package. Matrix methods require SciPy and NumPy. Graph
methods require NetworkX. Install them with ``powerio[matrix]``,
``powerio[graph]``, or ``powerio[all]``. Missing extras raise ``ImportError``.
"""

from __future__ import annotations

import importlib
import io as _io
import json as _json
import operator as _operator
import os as _os
from collections import namedtuple
from collections.abc import Mapping, Sequence
from dataclasses import dataclass, field
from typing import Any, Iterable, Optional, Union
from typing import Protocol as _Protocol

from . import _powerio
from ._guard import guard as _guard
from ._guard import guard_class as _guard_class
from ._powerio import (
    ActivePower,
    ApparentPower,
    CalculationUpdate,
    CimProfiles,
    ComponentId,
    Diagnostic,
    NetworkUpdate,
    OperatingPointUpdate,
    PowerIODataError,
    PowerIOError,
    PowerIOParseError,
    ReactivePower,
    Residuals,
    ScucActiveReserveZone,
    ScucBranchSwitchingCost,
    ScucContingency,
    ScucDevice,
    ScucDeviceOutputs,
    ScucDevicePeriod,
    ScucEnergyCostBlock,
    ScucEnergyRequirement,
    ScucInitialCommitment,
    ScucInputs,
    ScucNetworkOutputs,
    ScucRampLimits,
    ScucReactiveCapability,
    ScucReactiveReserveZone,
    ScucReserveCosts,
    ScucReserveLimits,
    ScucShunt,
    ScucStartupCostAdjustment,
    ScucStartupLimit,
    ScucTransformerControl,
    ScucViolationCosts,
    SourceSpan,
    UpdateChange,
    UpdateReport,
    __version__,
)
from ._sincal import SincalBalancedReadOptions, _native_selections
from .collection import Collection, CollectionResult

__all__ = [
    "AcOpfInstance",
    "AcOpfSolution",
    "AcOtsInstance",
    "AcOtsSolution",
    "AcPfInstance",
    "AcPfSolution",
    "AcScucInstance",
    "AcScucSolution",
    "ActivePower",
    "ApparentPower",
    "Artifact",
    "BalancedNetwork",
    "BusMerge",
    "CalculationUpdate",
    "CimProfiles",
    "Collection",
    "CollectionResult",
    "ComponentId",
    "ContingencySet",
    "DcOpfInstance",
    "DcOpfSolution",
    "DcPfInstance",
    "DcPfSolution",
    "Diagnostic",
    "EmitResult",
    "FormatInfo",
    "GeoLayer",
    "LinDist3FlowOpfInstance",
    "LinDist3FlowOpfSolution",
    "LinDist3FlowPfInstance",
    "LinDist3FlowPfSolution",
    "McAcOpfInstance",
    "McAcOpfSolution",
    "McAcPfInstance",
    "McAcPfSolution",
    "McSequentialSimulation",
    "MonitoredSet",
    "MulticonductorNetwork",
    "NetworkUpdate",
    "OperatingPoint",
    "OperatingPointUpdate",
    "PioModule",
    "PowerIODataError",
    "PowerIOError",
    "PowerIOParseError",
    "ReactivePower",
    "Residuals",
    "Scenario",
    "ScenarioSet",
    "ScucActiveReserveZone",
    "ScucBranchSwitchingCost",
    "ScucContingency",
    "ScucDevice",
    "ScucDeviceOutputs",
    "ScucDevicePeriod",
    "ScucEnergyCostBlock",
    "ScucEnergyRequirement",
    "ScucInitialCommitment",
    "ScucInputs",
    "ScucNetworkOutputs",
    "ScucRampLimits",
    "ScucReactiveCapability",
    "ScucReactiveReserveZone",
    "ScucReserveCosts",
    "ScucReserveLimits",
    "ScucShunt",
    "ScucStartupCostAdjustment",
    "ScucStartupLimit",
    "ScucTransformerControl",
    "ScucViolationCosts",
    "SincalBalancedReadOptions",
    "SocwrOpfSolution",
    "SourceSpan",
    "SubsystemSet",
    "TimePoint",
    "TimeSeries",
    "UpdateChange",
    "UpdateReport",
    "__version__",
    "apply_bus_load_active_power",
    "apply_updates",
    "deserialize",
    "diagnostic_record",
    "diagnostic_records",
    "dist",
    "emit",
    "features",
    "from_ppc",
    "import_dss_sequential_simulation",
    "parse",
    "parse_geo",
    "powerworld",
    "resolve_format",
    "serialize",
    "versions",
]

@dataclass(frozen=True)
class Artifact:
    """One artifact produced by :func:`emit` or :func:`serialize`.

    ``data`` is set for an in-memory result. ``path`` is set after committing
    to a filesystem destination.
    """

    name: str
    data: Optional[bytes]
    path: Optional[str]

    @property
    def text(self) -> str:
        """Decode an in-memory UTF-8 artifact."""
        if self.data is None:
            raise ValueError("this artifact was committed to a destination")
        return self.data.decode("utf-8")


@dataclass(frozen=True)
class EmitResult:
    """Artifact inventory and diagnostics from an emission or serialization.

    ``id_map`` says which written row each bus, branch, and generator became:
    a ``dict`` with ``"format"``, ``"powerio"``, and ``"bus"``, ``"branch"``,
    and ``"gen"`` sections, each mapping an element ``uid`` (in module order)
    to ``{"table", "index", "key"?, "flip"?}`` or ``None``. It is ``None``
    when the emission returned the retained source bytes (no writer ran) and
    for targets whose writer records no map.
    """

    artifacts: tuple[Artifact, ...]
    layout: str
    fidelity: str
    diagnostics: tuple[Diagnostic, ...]
    id_map: Optional[dict[str, Any]] = field(default=None, hash=False)

    @property
    def text(self) -> Optional[str]:
        """The sole UTF-8 memory artifact, or ``None`` for other inventories."""
        if len(self.artifacts) != 1 or self.artifacts[0].data is None:
            return None
        return self.artifacts[0].text

FormatInfo = namedtuple(
    "FormatInfo", ["token", "extension", "is_directory", "can_emit"]
)
FormatInfo.__doc__ = """Canonical metadata returned by :func:`resolve_format`.

``extension`` is the conventional filename suffix without a leading dot; it
can be compound and is ``None`` when a directory format has no primary case
file. ``can_emit`` reports whether a fresh universal emitter exists for the
format. It is not a promise for every concrete module value or a feature probe. A
false value neither promises nor forbids a same format retained source echo.
"""

def _require(module: str, extra: str):
    """Import ``module`` or raise a clear ImportError naming the extra to install."""
    try:
        return importlib.import_module(module)
    except ImportError as exc:
        # Only rewrite "module is absent". A present-but-broken install (e.g. a
        # failed C-extension load) raises ImportError from a sub-import; let its
        # own traceback through instead of misdirecting the user to reinstall.
        if getattr(exc, "name", None) not in (module, module.split(".")[0]):
            raise
        raise ImportError(
            f"powerio needs {module!r} for this call; install it with "
            f"`pip install 'powerio[{extra}]'`"
        ) from exc


def _to_csr(coo):
    """Assemble a ``(data, row, col, shape)`` COO tuple into a csr_matrix."""
    sparse = _require("scipy.sparse", "matrix")
    data, row, col, shape = coo
    return sparse.coo_matrix((data, (row, col)), shape=shape).tocsr()


def _dc_angles(n_buses: int, voltage_angles):
    np = _require("numpy", "matrix")
    angles = np.asarray(voltage_angles, dtype=float)
    if angles.ndim != 1 or angles.shape[0] != n_buses:
        raise ValueError(
            f"voltage_angles must be a one dimensional array of length {n_buses}"
        )
    return np, angles


_BALANCED_DELEGATED_NAMES = frozenset(
    {
        "areas",
        "base_frequency",
        "base_mva",
        "branches",
        "buses",
        "detailed_connectivity",
        "generators",
        "hvdc",
        "is_radial",
        "loads",
        "n_areas",
        "n_branches",
        "n_buses",
        "n_generators",
        "n_hvdc",
        "n_islands",
        "n_lines",
        "n_loads",
        "n_shunts",
        "n_static_var_compensators",
        "n_storage",
        "n_substations",
        "n_switches",
        "n_transformers_3w",
        "name",
        "reference_bus_index",
        "reference_bus_indices",
        "shunts",
        "static_var_compensators",
        "source_format",
        "storage",
        "switches",
        "transformers_3w",
    }
)


@_guard_class
class BusMerge:
    """The result of :meth:`BalancedNetwork.merge_buses`.

    ``network`` is the merged network. ``merged_buses`` maps every merged
    bus to the bus that now carries it, and ``groups`` lists each joined set
    as ``{"survivor", "members"}``. ``removed_branches`` and
    ``removed_switches`` describe every element the merge removed: its source
    ``row``, ``id``, ``from_id`` and ``to_id`` buses, ``survivor``, ``reason``
    (``"zero_impedance"``, ``"closed_switch"``, or ``"shorted"``), status, and
    ratings. ``branch_rows`` and ``switch_rows`` map each source row to its
    merged row, or ``None`` when removed, and ``charging_shunts`` lists the
    merged shunt rows that hold removed branches' equivalent admittances. ``diagnostics`` holds the merge's
    findings, which the merged network's module carries as well.
    """

    def __init__(self, inner: "_powerio._BusMerge"):
        self._inner = inner

    def __repr__(self) -> str:
        return repr(self._inner)

    @property
    def network(self) -> "BalancedNetwork":
        return BalancedNetwork(self._inner.network)

    @property
    def rule(self) -> str:
        return self._inner.rule

    @property
    def merged_buses(self) -> dict[int, int]:
        return self._inner.merged_buses

    @property
    def groups(self) -> list[dict[str, Any]]:
        return self._inner.groups

    @property
    def removed_branches(self) -> list[dict[str, Any]]:
        return self._inner.removed_branches

    @property
    def removed_switches(self) -> list[dict[str, Any]]:
        return self._inner.removed_switches

    @property
    def branch_rows(self) -> list[Optional[int]]:
        return self._inner.branch_rows

    @property
    def switch_rows(self) -> list[Optional[int]]:
        return self._inner.switch_rows

    @property
    def charging_shunts(self) -> list[int]:
        return self._inner.charging_shunts

    @property
    def diagnostics(self) -> list[Diagnostic]:
        return self._inner.diagnostics

    def survivor(self, bus: int) -> int:
        """The bus that carries ``bus`` in the merged network."""
        return self._inner.survivor(bus)

    def calc_removed_flows(
        self,
        branch_p_from: Any,
        branch_p_to: Any,
        *,
        generator_p: Any = None,
        transformer_3w_p: Any = None,
    ) -> dict[str, Any]:
        """Recover the active power on every removed element.

        ``branch_p_from`` and ``branch_p_to`` are the power entering each
        merged network branch at its from and to ends; ``generator_p``
        replaces the stated generator outputs, and ``transformer_3w_p`` gives
        the power entering each three winding transformer winding from its
        bus, three values per transformer. Values are in the network's units
        (MW for a parsed network). The result has ``branches`` and
        ``switches``, one ``{"p_from", "method"}`` per removed element in the
        order of :attr:`removed_branches` and :attr:`removed_switches`, and
        ``diagnostics``. ``method`` is ``"tree"`` where Kirchhoff's current
        law fixes the flow, ``"reactance"`` on a loop split by reactance,
        ``"minimum_norm"`` on a loop of zero reactance elements, and
        ``"out_of_service"`` for an element that carries none.
        """
        return self._inner.calc_removed_flows(
            [float(p) for p in branch_p_from],
            [float(p) for p in branch_p_to],
            generator_p=None
            if generator_p is None
            else [float(p) for p in generator_p],
            transformer_3w_p=None
            if transformer_3w_p is None
            else [tuple(float(p) for p in row) for row in transformer_3w_p],
        )


@_guard_class
class BalancedNetwork:
    """A parsed balanced power network.

    The data attributes (``buses``, ``branches``, ``generators``, ``loads``,
    ``shunts``) and reference bus queries delegate to the compiled handle; the
    matrix methods below return ``scipy.sparse`` objects. Parse and transform
    diagnostics belong to the owning :class:`PioModule`.

    Errors: a bad file path raises the standard ``OSError`` subclass
    (``FileNotFoundError``); a malformed case raises :class:`PowerIOParseError`
    and an unmet calculation precondition (no generators, no reference bus) raises
    :class:`PowerIODataError`; both subclass :class:`PowerIOError`, so
    ``except PowerIOError`` catches either; an unknown
    ``scheme``/``formula``/``units`` string raises ``ValueError``.
    """

    def __init__(self, inner: "_powerio._BalancedNetwork"):
        self._inner = inner

    def __dir__(self):
        # The data attributes arrive through __getattr__, so name them here or
        # they stay invisible to tab completion.
        return sorted(set(super().__dir__()) | _BALANCED_DELEGATED_NAMES)

    def __getattr__(self, name: str):
        # Reached only when normal lookup misses, so the matrix methods below
        # win. Guard underscore names so a lookup before _inner exists raises
        # AttributeError instead of recursing forever.
        if name not in _BALANCED_DELEGATED_NAMES:
            raise AttributeError(
                f"{type(self).__name__!r} object has no attribute {name!r}"
            )
        value = getattr(self._inner, name)
        # A native handle is immutable; scalar counts need no repeated FFI
        # call. A collection entry update replaces the handle and clears them.
        if name.startswith("n_"):
            self.__dict__[name] = value
        return value

    def __repr__(self) -> str:
        # The inner handle's __repr__ already renders the public ``BalancedNetwork(...)``
        # form, so this is a straight delegate.
        return repr(self._inner)

    def component_counts(self) -> dict[str, int]:
        """Count native lines, generators, loads, and substations.

        Lines exclude transformer branches. Loads include equivalent injections
        represented as loads. Substations count the source hierarchy, or zero
        when the format supplies no hierarchy. No Python table rows are built.
        Raises ValueError for normalized networks, whose unity taps no longer
        distinguish lines from transformers. Count the source network instead.
        """
        return self._inner.component_counts()

    def calc_connectivity_report(self) -> dict[str, Any]:
        """Calculate the in-service topology summary."""
        return self._inner.calc_connectivity_report()

    def calc_stated_state_mismatch(
        self,
        *,
        top_k: int = 20,
        hvdc: str = "fixed_injection",
        low_impedance_threshold: float = 1e-3,
        merge_zero_impedance: bool = False,
        lcc_reactive_power: str = "converter_model",
    ) -> dict[str, Any]:
        """Evaluate every bus's AC balance at the voltages the case stores.

        Each device sits at its stated output: generators at ``pg``/``qg``,
        loads through their voltage model at the stored magnitude, shunts at
        their stated admittance, and HVDC lines as fixed injections (or not,
        with ``hvdc="ignore"``). A bus mismatch is the power the network draws
        at the stored voltages minus the stated injection, MW and MVAr, so an
        injection equal to it closes the bus.

        The result holds per bus columns in analysis bus order (``bus_ids``,
        ``island``, ``p_mw``, ``q_mvar``, and ``flags``, the attached
        equipment a residual is traced to), ``islands`` totals largest first,
        ``top`` (row indices of the largest mismatches), the totals, and
        ``diagnostics`` (a warning per LCC line that kept its stated reactive
        powers because its converter record reaches no operating point).
        ``merge_zero_impedance`` first merges the buses joined by in-service
        zero-impedance branches, whose flows the stored voltages cannot
        determine; without it such a branch raises. A closed switch joining
        two buses also raises (``BUILD.SWITCH.CLOSED``); merge it first with
        ``merge_buses(closed_switches=True)``. ``lcc_reactive_power``
        selects where a PSS/E two-terminal converter's reactive demand comes
        from: its bridge equations at the stored voltages
        (``"converter_model"``) or the line's stated reactive powers
        (``"stated"``).
        """
        return self._inner.calc_stated_state_mismatch(
            top_k=top_k,
            hvdc=hvdc,
            low_impedance_threshold=low_impedance_threshold,
            merge_zero_impedance=merge_zero_impedance,
            lcc_reactive_power=lcc_reactive_power,
        )

    def calc_stated_branch_flows(self) -> dict[str, Any]:
        """Calculate the power entering every branch end at the stored voltages.

        Columns follow analysis branch order: every branch row, then the three
        windings of each in-service three-winding transformer, as ``sources``
        states. Powers are MW and MVAr; an out-of-service branch carries zero.
        """
        return self._inner.calc_stated_branch_flows()

    def to_geo_layer(self) -> dict[str, Any]:
        """Transform coordinates to a canonical GeoJSON FeatureCollection.

        A case without coordinates produces an empty feature collection.
        """
        return _json.loads(self._inner.to_geo_layer_json())

    def apply_geo_layer(
        self, text: str, name_hint: Optional[str] = None
    ) -> tuple["BalancedNetwork", dict[str, Any]]:
        """Apply a geographic sidecar and return ``(placed, report)``.

        ``text`` is any form :func:`parse_geo` accepts; this case is
        unchanged. The report carries ``matched_buses``, ``matched_branches``,
        ``unmatched_features``, ``unlocated_buses``, ``unlocated_branches``,
        and ``notes``. The two unlocated counts cover the whole case when the
        pass ends, so a layer that matched nothing reads apart from a case
        that needed nothing. The placed copy drops the retained source text,
        so a same-format emission re-serializes.
        """
        inner, report = self._inner.apply_geo_layer(text, name_hint)
        return BalancedNetwork(inner), report

    def resolve_contingencies(self, text: str) -> dict[str, Any]:
        """Read PSS/E contingency text and bind every case to this network.

        ``text`` is the content of a ``.con`` file, such as
        ``parse("cases.con").value.text``. The result carries ``cases``,
        ``resolved``, ``unresolved``, and ``unrecognized_statements`` as
        counts; ``case_results``, one entry per case in the file's order with
        its ``name``, whether it ``resolved``, the ``components`` it bound to,
        and the actions that bound to nothing as ``{"action", "reason"}``; and
        ``diagnostics``, the reader's notes on statements it kept as text.

        Each component states the ``type`` naming the table, the ``row`` it
        occupies there, the element's own ``in_service`` flag, and the ``id``
        the network states for it. ``id`` is ``None`` when the network states
        no identity for that row; ``type`` and ``row`` name the element either
        way.

        Binding reports rather than refuses, so a case naming an element this
        network does not hold is counted unresolved and listed.
        """
        return self._inner.resolve_contingencies(text)

    def expand_contingencies(
        self, con_text: str, sub_text: str
    ) -> tuple[str, list[Diagnostic]]:
        """Turn automatic contingency specifications into explicit cases.

        ``con_text`` and ``sub_text`` are the contents of a ``.con`` and a
        ``.sub`` file. A specification such as ``SINGLE BRANCH IN SUBSYSTEM
        'A1'`` states a rule, so expanding it needs both the network and the
        subsystem the ``.sub`` file names. Returns the expanded ``.con`` text,
        which states every outage explicitly, and the notes from the two
        readers followed by the expansion's own notes. Only elements this
        network states in service expand into cases.
        """
        return self._inner.expand_contingencies(con_text, sub_text)

    def select_subsystem_buses(self, sub_text: str, name: str) -> list[int]:
        """The bus numbers one named subsystem of ``sub_text`` selects.

        ``sub_text`` is the content of a ``.sub`` file. The numbers come back
        in ascending order. A name the file does not state raises
        ``ValueError``.
        """
        return self._inner.select_subsystem_buses(sub_text, name)

    # --- matrix calculations (scipy.sparse) -----------------------------

    def calc_bprime_matrix(
        self, scheme: str = "bx", *, skip_zero_impedance: bool = False
    ):
        """MATPOWER FDPF Bp matrix. ``scheme`` is ``"bx"`` or ``"xb"``.

        ``skip_zero_impedance=False`` refuses a zero impedance branch
        (``r`` and ``x`` both zero); pass ``True`` to drop it instead.
        """
        return _to_csr(
            self._inner.bprime(scheme, skip_zero_impedance=skip_zero_impedance)
        )

    def calc_incidence_matrix(
        self, formula: str = "series_susceptance", *, skip_zero_impedance: bool = False
    ):
        """Return PowerModels incidence ``A`` (branches by buses).

        Rows are the in service, non self loop branches in table order
        (three winding transformer windings follow the branches); columns
        are every bus in table order. :meth:`calc_dc_index_map` names both
        axes. ``skip_zero_impedance=False`` refuses a zero impedance branch;
        ``True`` drops it from the branch axis.
        """
        return _to_csr(
            self._inner.calc_incidence_matrix(
                formula, skip_zero_impedance=skip_zero_impedance
            )
        )

    def calc_branch_susceptances(
        self, formula: str = "series_susceptance", *, skip_zero_impedance: bool = False
    ):
        """Return per branch susceptances over the branch axis of
        :meth:`calc_dc_index_map`."""
        np = _require("numpy", "matrix")
        return np.asarray(
            self._inner.calc_branch_susceptances(
                formula, skip_zero_impedance=skip_zero_impedance
            ),
            dtype=float,
        )

    def calc_branch_flow_matrix(
        self, formula: str = "series_susceptance", *, skip_zero_impedance: bool = False
    ):
        """Return ``Bf = diag(b) A`` as a CSR matrix (branches by buses)."""
        return _to_csr(
            self._inner.calc_branch_flow_matrix(
                formula, skip_zero_impedance=skip_zero_impedance
            )
        )

    def calc_bus_susceptance_matrix(
        self, formula: str = "series_susceptance", *, skip_zero_impedance: bool = False
    ):
        """Return ``B = A.T diag(b) A`` as a CSR matrix (buses by buses)."""
        return _to_csr(
            self._inner.calc_bus_susceptance_matrix(
                formula, skip_zero_impedance=skip_zero_impedance
            )
        )

    def calc_branch_phase_shift_injection(
        self, formula: str = "series_susceptance", *, skip_zero_impedance: bool = False
    ):
        """Return ``b * shift`` over the branch axis."""
        np = _require("numpy", "matrix")
        return np.asarray(
            self._inner.calc_branch_phase_shift_injection(
                formula, skip_zero_impedance=skip_zero_impedance
            ),
            dtype=float,
        )

    def calc_bus_phase_shift_injection(
        self, formula: str = "series_susceptance", *, skip_zero_impedance: bool = False
    ):
        """Return ``A.T @ (b * shift)`` over the bus axis."""
        np = _require("numpy", "matrix")
        return np.asarray(
            self._inner.calc_bus_phase_shift_injection(
                formula, skip_zero_impedance=skip_zero_impedance
            ),
            dtype=float,
        )

    def calc_branch_flow_dc(
        self,
        voltage_angles,
        formula: str = "series_susceptance",
        *,
        skip_zero_impedance: bool = False,
    ):
        """Compute ``-Bf @ va + b * shift`` over the branch axis."""
        np, angles = _dc_angles(self.n_buses, voltage_angles)
        return np.asarray(
            self._inner.calc_branch_flow_dc(
                angles.tolist(), formula, skip_zero_impedance=skip_zero_impedance
            ),
            dtype=float,
        )

    def calc_bus_injection_dc(
        self,
        voltage_angles,
        formula: str = "series_susceptance",
        *,
        skip_zero_impedance: bool = False,
    ):
        """Compute ``-B @ va + p_shift`` over the bus axis."""
        np, angles = _dc_angles(self.n_buses, voltage_angles)
        return np.asarray(
            self._inner.calc_bus_injection_dc(
                angles.tolist(), formula, skip_zero_impedance=skip_zero_impedance
            ),
            dtype=float,
        )

    def calc_dc_index_map(
        self, formula: str = "series_susceptance", *, skip_zero_impedance: bool = False
    ) -> dict[str, Any]:
        """Return the axes every DC calculation shares.

        ``bus_ids`` maps a bus axis row to the source bus id (every bus, in
        table order). ``branch_rows`` maps a branch axis row to the position
        in the branch table (three winding transformer windings follow the
        branches) and ``branch_ids`` to the stable identity, the branch uid
        when the source states one and ``branches:<row>`` otherwise; out of
        service branches and self loops have no row. ``skipped_branch_rows``
        lists the zero impedance branches dropped under
        ``skip_zero_impedance=True`` and is empty otherwise. The same
        selection applies to :meth:`calc_ptdf` rows and :meth:`calc_lodf`.
        """
        return self._inner.calc_dc_index_map(
            formula, skip_zero_impedance=skip_zero_impedance
        )

    def calc_bdoubleprime_matrix(
        self, scheme: str = "bx", *, skip_zero_impedance: bool = False
    ):
        """MATPOWER FDPF Bpp matrix. ``scheme`` is ``"bx"`` or ``"xb"``.
        ``skip_zero_impedance`` as in :meth:`calc_bprime_matrix`.
        """
        return _to_csr(
            self._inner.bdoubleprime(scheme, skip_zero_impedance=skip_zero_impedance)
        )

    def calc_lacpf_matrix(
        self,
        *,
        include_taps: bool = True,
        include_shifts: bool = True,
        skip_zero_impedance: bool = False,
    ):
        """LACPF 2n×2n block ``[[G, -B], [-B, -G]]``. ``skip_zero_impedance``
        as in :meth:`calc_bprime_matrix`."""
        return _to_csr(
            self._inner.lacpf(
                include_taps=include_taps,
                include_shifts=include_shifts,
                skip_zero_impedance=skip_zero_impedance,
            )
        )

    def calc_adjacency_matrix(self):
        """0/1 bus adjacency matrix."""
        return _to_csr(self._inner.adjacency())

    def calc_admittance_matrix(
        self,
        *,
        include_taps: bool = True,
        include_shifts: bool = True,
        skip_zero_impedance: bool = False,
    ):
        """``Y_bus = G + jB`` as a complex csr_matrix. ``skip_zero_impedance``
        as in :meth:`calc_bprime_matrix`."""
        g, b = self._inner.ybus_parts(
            include_taps=include_taps,
            include_shifts=include_shifts,
            skip_zero_impedance=skip_zero_impedance,
        )
        g, b = _to_csr(g), _to_csr(b)
        return (g + 1j * b).tocsr()

    def calc_ptdf(self, formula: str = "series_susceptance", solver: str = "auto"):
        """DC PTDF (m×n). ``formula`` is ``"series_susceptance"``,
        ``"tap_adjusted_reactance"``, ``"reactance_only"``,
        ``"tap_adjusted_series_susceptance"``, or
        ``"series_susceptance_no_phase_shift"``.

        ``solver`` is ``"auto"``, ``"dense"``, or ``"sparse"``. ``"auto"``
        uses the dense factorization on small cases and the sparse Cholesky
        path on large ones, the same policy as the CLI.
        """
        return _to_csr(self._inner.ptdf(formula, solver))

    def calc_lodf(self, formula: str = "series_susceptance", solver: str = "auto"):
        """DC LODF (m×m). ``formula`` and ``solver`` as in :meth:`calc_ptdf`."""
        return _to_csr(self._inner.lodf(formula, solver))

    def calc_weighted_laplacian(
        self,
        formula: str = "series_susceptance",
    ):
        """Weighted Laplacian ``L = -B``. ``formula`` as in :meth:`calc_ptdf`."""
        return _to_csr(self._inner.weighted_laplacian(formula))

    def merge_buses(
        self,
        *,
        closed_switches: bool = True,
        zero_impedance: Optional[str] = None,
        threshold: Optional[float] = None,
        charging: str = "fold",
    ) -> "BusMerge":
        """Merge the buses closed switches and zero impedance branches join.

        ``closed_switches`` merges the two buses of every closed switch.
        ``zero_impedance`` selects the branches merged as well: ``None``
        merges none, ``"exact"`` merges ``r == 0`` and ``x == 0``,
        ``"psse"`` merges non-transformer branches with ``r == 0`` and
        ``|x| <= threshold`` (PSS/E zero impedance lines; the threshold
        defaults to the ``THRSHZ`` the case states), and ``"impedance"``
        merges non-transformer branches with ``|r + jx| <= threshold``.

        Each joined set keeps one bus: its reference bus, else a bus with an
        in-service generator, else a bus a generator regulates, smallest id
        first. Every element moves onto it. The merged elements and any
        branch the merge shorts are removed and listed with their source rows
        and ratings. ``charging="fold"`` turns each removed branch's line
        charging and line shunts, including tap scaling, into a fixed shunt
        at the survivor. ``"drop"`` discards only terminal charging. Both
        choices preserve the series equivalent of a bypassed transformer.
        An ideal transformer with a nonunity tap or phase shift cannot be
        bypassed and raises an error. This network is unchanged.

        Raises :class:`PowerIODataError` for a threshold that is negative or
        not finite, or for ``"psse"`` with no threshold when the case states
        none; an unknown rule name raises ``ValueError``.
        """
        return BusMerge(
            self._inner.merge_buses(
                closed_switches=closed_switches,
                zero_impedance=zero_impedance,
                threshold=threshold,
                charging=charging,
            )
        )

    def to_normalized(
        self,
        *,
        clamp_angle_bounds: bool = False,
        angle_bound_pad: Optional[float] = None,
        closed_switches: str = "merge",
        island_references: str = "stated",
    ) -> "BalancedNetwork":
        """Return a normalized copy with per unit power and radian angles.

        The result removes out of service elements, preserves source bus IDs,
        and normalizes bus types. It carries no retained source, so
        :func:`powerio.emit` produces a grid exchange representation from the
        derived module. Raises
        :class:`PowerIODataError` if the network cannot be
        normalized (no reference bus can be chosen, or a non-positive base MVA).

        ``clamp_angle_bounds=True`` applies the PowerModels angle difference
        bound repair: limits at or beyond ``+/-pi/2`` and zero/zero windows
        become ``[-angle_bound_pad, angle_bound_pad]``. A repair that would
        invert the interval widens to that same window. The default pad is
        1.0472 radians.

        The default ``closed_switches="merge"`` merges the buses closed
        switches join first, as :meth:`merge_buses` does with
        ``closed_switches=True``, since the matrix and DC calculations model
        no switches. ``"keep"`` leaves the switches as data, and ``"refuse"``
        raises :class:`PowerIODataError` with code ``BUILD.SWITCH.CLOSED``.
        ``"merge"`` also raises that error when the merge cannot complete,
        for example across two windings of one three winding transformer.
        The error names the original switch row and endpoints; no partial
        normalized network is returned.

        ``island_references="per_island"`` gives every island one reference
        bus: an island that states none takes the bus of its largest ``pmax``
        in-service generator, an island stating several keeps one, and an
        island no in-service generator supplies is left out. The default
        ``"stated"`` keeps the case's references and designates one only when
        none survives.
        """
        if (
            not clamp_angle_bounds
            and angle_bound_pad is None
            and closed_switches == "merge"
            and island_references == "stated"
        ):
            return BalancedNetwork(self._inner.to_normalized())
        return BalancedNetwork(
            self._inner.to_normalized_with_options(
                clamp_angle_bounds=clamp_angle_bounds,
                angle_bound_pad=angle_bound_pad,
                closed_switches=closed_switches,
                island_references=island_references,
            )
        )

    def to_ppc(self):
        """PYPOWER case dict (``ppc``) with MATPOWER-style numpy tables.

        Values are emitted as the model holds them, so a case read from a
        file carries MW, MVAr, and degrees. A network from
        :meth:`to_normalized` holds per unit and radians, and those are what
        its tables carry — PYPOWER reads a ppc dict as MW and degrees, so
        build this from the raw network unless the consumer expects per unit.

        Loads and shunts are summed onto their bus in the
        ``PD``/``QD``/``GS``/``BS`` columns, the same aggregation as the
        MATPOWER emitter. The bus table has no per element status
        column, so an element the model marks out of service still
        contributes its value, and a de-energized bus is carried as type 4.
        ``gencost`` is present only when every generator carries cost data,
        because MATPOWER requires cost rows for all generators or none.
        :func:`from_ppc` reads the tables back.

        Infinite branch ratings become PYPOWER's zero (no bound). A real
        zero rating raises ``ValueError`` because those tables cannot state
        a zero flow bound.
        """
        np = _require("numpy", "matrix")
        buses = self._inner.buses
        bus = np.array(
            [
                (
                    b["id"],
                    _PPC_BUS_TYPE.get(b["kind"], 1.0),
                    0.0,
                    0.0,
                    0.0,
                    0.0,
                    b["area"],
                    b["vm"],
                    b["va"],
                    b["base_kv"],
                    b["zone"],
                    b["vmax"],
                    b["vmin"],
                )
                for b in buses
            ],
            dtype=float,
        ).reshape(len(buses), 13)
        bus[:, 2], bus[:, 3], bus[:, 4], bus[:, 5] = _bus_sums(
            np, buses, self._inner.loads, self._inner.shunts
        )

        # The capability and ramp columns past PMIN are an OPF extension that a
        # source need not carry. Widen to the full 21 only when a generator
        # actually states one: a table of zeros there reads back as eleven
        # explicit zero limits, which a ramp aware solver takes as a generator
        # that cannot move.
        gens = self._inner.generators
        caps = [g["caps"] for g in gens]
        width = 21 if any(c is not None for row in caps for c in row) else 10
        gen = np.array(
            [
                [
                    g["bus"],
                    g["pg"],
                    g["qg"],
                    g["qmax"],
                    g["qmin"],
                    g["vg"],
                    g["mbase"],
                    float(g["in_service"]),
                    g["pmax"],
                    g["pmin"],
                ]
                + ([0.0 if c is None else c for c in row] if width == 21 else [])
                for g, row in zip(gens, caps, strict=True)
            ],
            dtype=float,
        ).reshape(len(gens), width)

        branches = self._inner.branches

        def ppc_rating(rating):
            if rating == 0.0:
                raise ValueError("PYPOWER's zero means no bound; it cannot represent a zero branch rating")
            return 0.0 if rating == float("inf") else rating

        branch = np.array(
            [
                (
                    br["from_id"],
                    br["to_id"],
                    br["r"],
                    br["x"],
                    br["b"],
                    ppc_rating(br["rate_a"]),
                    ppc_rating(br["rate_b"]),
                    ppc_rating(br["rate_c"]),
                    br["tap"],
                    br["shift"],
                    float(br["in_service"]),
                    br["angmin"],
                    br["angmax"],
                )
                for br in branches
            ],
            dtype=float,
        ).reshape(len(branches), 13)

        ppc = {
            "version": "2",
            "baseMVA": float(self._inner.base_mva),
            "bus": bus,
            "gen": gen,
            "branch": branch,
        }

        # Coefficients sit left-aligned after ncost, padded to the widest
        # row, which is the layout PYPOWER's own loadcase produces.
        costs = [g["cost"] for g in gens]
        if costs and all(c is not None for c in costs):
            gencost = np.zeros((len(costs), 4 + max(len(c["coeffs"]) for c in costs)))
            for i, c in enumerate(costs):
                gencost[i, :4] = (
                    c["model"],
                    c["startup"],
                    c["shutdown"],
                    c["ncost"],
                )
                gencost[i, 4 : 4 + len(c["coeffs"])] = c["coeffs"]
            ppc["gencost"] = gencost
        return ppc

    def to_networkx(self):
        """Undirected networkx graph keyed by bus id.

        In-service branches become edges carrying ``branch`` (index), ``r``,
        ``x``, and ``b``.
        """
        nx = _require("networkx", "graph")
        g = nx.Graph()
        g.add_nodes_from(bus["id"] for bus in self._inner.buses)
        for k, br in enumerate(self._inner.branches):
            if br["in_service"]:
                g.add_edge(
                    br["from_id"],
                    br["to_id"],
                    branch=k,
                    r=br["r"],
                    x=br["x"],
                    b=br["b"],
                )
        return g


@_guard
def resolve_format(name: str) -> Optional[FormatInfo]:
    """Resolve a format token or common alias to its canonical metadata."""
    resolved = _powerio.resolve_format(name)
    return None if resolved is None else FormatInfo(*resolved)


@_guard
def parse_geo(text: str, name_hint: Optional[str] = None) -> dict[str, Any]:
    """Tolerantly read a geographic sidecar and return its canonical form.

    Accepts headerless buscoords CSV, aliased CSV/JSON records, and GeoJSON
    Point/LineString features. Returns ``{"geojson": <FeatureCollection dict>,
    "diagnostics": [...]}``; ``name_hint`` (a file name) picks CSV against JSON
    when the content alone is ambiguous. Input with no usable coordinates
    raises :class:`PowerIOParseError`.
    """
    parsed = _powerio.parse_geo(text, name_hint)
    parsed["geojson"] = _json.loads(parsed["geojson"])
    return parsed


# powerio bus kind -> MATPOWER/PYPOWER BUS_TYPE code.
def _bus_sums(np, buses, loads, shunts):
    """Per bus `(pd, qd, gs, bs)` in bus order.

    :meth:`BalancedNetwork.to_ppc` folds the element
    tables onto their bus the way the Rust indexed analysis view does. This is
    that fold, once.
    """
    row_of = {b["id"]: i for i, b in enumerate(buses)}
    pd, qd, gs, bs = (np.zeros(len(buses), dtype=float) for _ in range(4))
    for load in loads:
        i = row_of.get(load["bus"])
        if i is not None:
            pd[i] += load["p"]
            qd[i] += load["q"]
    for shunt in shunts:
        i = row_of.get(shunt["bus"])
        if i is not None:
            gs[i] += shunt["g"]
            bs[i] += shunt["b"]
    return pd, qd, gs, bs


_PPC_BUS_TYPE = {"PQ": 1.0, "PV": 2.0, "REF": 3.0, "ISOLATED": 4.0}

# MATPOWER case-input table widths. PYPOWER result tables append columns
# (LAM_P, MU_*) past these; from_ppc drops them.
_PPC_INPUT_WIDTH = {"bus": 13, "gen": 21, "branch": 13}

# Columns a table must carry, which is what the MATPOWER reader requires. The
# gen table's capability and ramp columns are an OPF extension, so a 10 column
# gen table is a complete case and passes through at its own width; padding it
# would hand the reader eleven explicit zero limits the source never stated. A
# bus or branch row below 13 is truncated data, and zero padding it would
# invent a bus at 0 p.u. and 0 kV, so it is refused here as the reader refuses
# it in a `.m` file.
_PPC_MIN_WIDTH = {"bus": 13, "gen": 10, "branch": 13}


def _ppc_rows(name, table):
    """The table's rows as float lists, trimmed to the MATPOWER input width."""
    width = _PPC_INPUT_WIDTH.get(name)
    minimum = _PPC_MIN_WIDTH.get(name)
    out = []
    for i, row in enumerate(table):
        try:
            vals = [float(v) for v in row]
        except TypeError as e:
            raise ValueError(
                f"ppc table {name!r} row {i} is not a sequence of numbers: "
                f"pass a 2-D array, one row per element"
            ) from e
        except ValueError as e:
            raise ValueError(
                f"ppc table {name!r} row {i} has a non-numeric value: {e}"
            ) from e
        if minimum is not None and len(vals) < minimum:
            raise ValueError(
                f"ppc table {name!r} row {i} has {len(vals)} columns; "
                f"MATPOWER requires at least {minimum}"
            )
        out.append(vals[:width] if width is not None else vals)
    return out


def _ppc_to_matpower_text(ppc) -> str:
    missing = [k for k in ("baseMVA", "bus", "gen", "branch") if k not in ppc]
    if missing:
        raise ValueError(f"ppc dict is missing required keys: {missing}")
    lines = [
        "function mpc = from_ppc",
        f"mpc.version = '{ppc.get('version', '2')}';",
        f"mpc.baseMVA = {float(ppc['baseMVA'])!r};",
    ]
    names = ["bus", "gen", "branch"] + (["gencost"] if "gencost" in ppc else [])
    for name in names:
        rows = _ppc_rows(name, ppc[name])
        lines.append(f"mpc.{name} = [")
        for vals in rows:
            lines.append("  " + "  ".join(repr(v) for v in vals) + ";")
        lines.append("];")
    return "\n".join(lines) + "\n"


@_guard
def from_ppc(ppc) -> BalancedNetwork:
    """Case from a PYPOWER dict (``ppc``); the inverse of :meth:`BalancedNetwork.to_ppc`.

    The tables route through the MATPOWER reader, so the semantics match a
    ``.m`` case exactly: bus ``PD``/``QD`` become loads, ``GS``/``BS`` become
    shunts, and ``gencost`` is read when present. Result columns past the
    MATPOWER input widths are dropped. A 10 column ``gen`` table (the layout
    without the OPF capability columns) passes through at its own width, so
    the generators come back with no capability limits rather than eleven
    zero ones. Raises :class:`ValueError` when a required table is absent,
    when a ``bus`` or ``branch`` row is below its 13 column width, when a row
    is not a sequence of numbers, or when a cell is not numeric; the message
    names the table and the row.
    """
    value = parse(
        _io.StringIO(_ppc_to_matpower_text(ppc)),
        format="matpower",
        name="from_ppc.m",
    ).value
    assert isinstance(value, BalancedNetwork)
    return value


from . import dist  # noqa: E402  (needs EmitResult defined above)

MulticonductorNetwork = dist.MulticonductorNetwork


@_guard
def versions() -> Any:
    """Return the PowerIO release, the PowerIO IR identity, and BMOPF schema.

    ``powerio_ir`` is ``{"schema": "pio-ir", "version": <release>}``: the
    release whose schema the documents this build writes follow.
    ``bmopf_schema`` is the ``$id`` of the one BMOPF schema PowerIO writes.
    """
    return _json.loads(_powerio.versions_json())


class _TypedValue:
    """Typed view rooted in its owning :class:`PioModule`."""

    __slots__ = ("module", "_collection_entry")

    def __init__(self, module: "PioModule") -> None:
        self.module = module
        self._collection_entry = None

    def __repr__(self) -> str:
        return f"{type(self).__name__}()"


@dataclass(frozen=True)
class TimePoint:
    label: str
    duration_seconds: Optional[float] = None


@dataclass(frozen=True)
class Scenario:
    id: str
    probability: Optional[float] = None


@dataclass(frozen=True)
class _CollectionEntry:
    root: "PioModule"
    time_index: Optional[int] = None
    scenario_id: Optional[str] = None


def _bind_collection_entry(
    value: Any,
    location: _CollectionEntry,
) -> Any:
    value._collection_entry = location
    return value


@_guard_class
class TimeSeries(_TypedValue, Sequence):
    """Values of one type ordered in time."""

    def __init__(
        self,
        values: Sequence[Any],
        *,
        time_points: Sequence[TimePoint],
    ) -> None:
        if isinstance(values, (str, bytes, bytearray)) or not isinstance(
            values, Sequence
        ):
            raise TypeError("TimeSeries values must be a sequence of PowerIO values")
        if not isinstance(time_points, Sequence):
            raise TypeError("time_points must be a sequence of TimePoint values")
        points = tuple(time_points)
        if not all(isinstance(point, TimePoint) for point in points):
            raise TypeError("time_points must contain only TimePoint values")
        modules = [PioModule.from_value(value)._inner for value in values]
        inner = _powerio._PioModule._from_time_series(
            modules,
            [(point.label, point.duration_seconds) for point in points],
        )
        super().__init__(PioModule(inner))

    @classmethod
    def _from_module(cls, module: "PioModule") -> "TimeSeries":
        value = object.__new__(cls)
        _TypedValue.__init__(value, module)
        return value

    @property
    def time_points(self) -> tuple[TimePoint, ...]:
        return tuple(TimePoint(*point) for point in self.module._inner._time_series_points())

    def __len__(self) -> int:
        return self.module._inner._time_series_len()

    def __getitem__(self, index):
        if isinstance(index, slice):
            return [self[position] for position in range(*index.indices(len(self)))]
        try:
            position = _operator.index(index)
        except TypeError:
            raise TypeError("time series indices must be integers") from None
        if position < 0:
            position += len(self)
        if position < 0 or position >= len(self):
            raise IndexError("time series index out of range")
        current = self._collection_entry or _CollectionEntry(self.module)
        if current.time_index is not None:
            raise TypeError("nested TimeSeries values are not supported")
        value = PioModule(self.module._inner._time_series_get(position)).value
        return _bind_collection_entry(
            value,
            _CollectionEntry(
                root=current.root,
                time_index=position,
                scenario_id=current.scenario_id,
            ),
        )

    def __iter__(self):
        return (self[position] for position in range(len(self)))


@_guard_class
class ScenarioSet(_TypedValue, Mapping):
    """Named alternatives of one type, with optional probabilities."""

    def __init__(
        self,
        values: Mapping[str, Any],
        *,
        probabilities: Optional[Mapping[str, float]] = None,
    ) -> None:
        if not isinstance(values, Mapping):
            raise TypeError("ScenarioSet values must be a mapping from IDs to values")
        if probabilities is not None and not isinstance(probabilities, Mapping):
            raise TypeError("probabilities must be a mapping from scenario IDs to numbers")
        ids = list(values)
        modules = [PioModule.from_value(values[id])._inner for id in ids]
        inner = _powerio._PioModule._from_scenario_set(
            modules,
            ids,
            None if probabilities is None else dict(probabilities),
        )
        super().__init__(PioModule(inner))

    @classmethod
    def _from_module(cls, module: "PioModule") -> "ScenarioSet":
        value = object.__new__(cls)
        _TypedValue.__init__(value, module)
        return value

    @property
    def scenarios(self) -> tuple[Scenario, ...]:
        return tuple(Scenario(*entry) for entry in self.module._inner._scenario_entries())

    def __len__(self) -> int:
        return len(self.scenarios)

    def __iter__(self):
        return (scenario.id for scenario in self.scenarios)

    def __contains__(self, scenario: object) -> bool:
        return isinstance(scenario, str) and any(
            entry.id == scenario for entry in self.scenarios
        )

    def __getitem__(self, scenario: str) -> Any:
        if not isinstance(scenario, str):
            raise TypeError("scenario keys must be strings")
        if scenario not in self:
            raise KeyError(scenario)
        current = self._collection_entry or _CollectionEntry(self.module)
        if current.scenario_id is not None:
            raise TypeError("nested ScenarioSet values are not supported")
        value = PioModule(self.module._inner._scenario_get(scenario)).value
        return _bind_collection_entry(
            value,
            _CollectionEntry(
                root=current.root,
                time_index=current.time_index,
                scenario_id=scenario,
            ),
        )


@_guard_class
class OperatingPoint(_TypedValue):
    """A possibly partial assignment over fixed equipment identities."""

    @property
    def network(self) -> "BalancedNetwork":
        """The balanced network this operating point is stated over.

        The point's own values are applied to the returned copy, so it is the
        network a solver receives for this entry; the collection's shared
        base network is not changed. A multiconductor operating point raises
        :class:`PowerIOError`.

        Net bus injection quantities have no balanced network field, so they
        are dropped here and the property reports nothing. Emit the
        collection when you need that omission reported: `emit` warns
        `EMIT.OPERATING_POINT.DATA_OMITTED` for the same point.
        """
        return BalancedNetwork(self.module._inner._operating_point_network())


@_guard_class
class _BalancedCalculation(_TypedValue):
    """A calculation over one shared balanced network."""

    @property
    def network(self) -> BalancedNetwork:
        """The balanced network used by this calculation."""
        return BalancedNetwork(self.module._inner._balanced_calculation_network())


@_guard_class
class _MulticonductorCalculation(_TypedValue):
    """A calculation over one shared multiconductor network."""

    @property
    def network(self) -> MulticonductorNetwork:
        """The multiconductor network used by this calculation."""
        return MulticonductorNetwork(
            self.module._inner._multiconductor_calculation_network()
        )


@_guard_class
class _CalculationSolution(_TypedValue):
    """A solution that retains the exact typed instance it solves."""

    @property
    def instance(self) -> _TypedValue:
        """The calculation instance solved by this result."""
        return PioModule(self.module._inner._calculation_solution_instance()).value


class DcPfInstance(_BalancedCalculation):
    """A DC power flow calculation instance."""


class AcPfInstance(_BalancedCalculation):
    """An AC power flow calculation instance."""


class DcOpfInstance(_BalancedCalculation):
    """A DC optimal power flow calculation instance."""


class AcOpfInstance(_BalancedCalculation):
    """An AC optimal power flow calculation instance."""


def _branch_statuses(closed: Sequence[bool]) -> list[bool]:
    """A final branch status vector as a list of booleans, in branch order."""
    if isinstance(closed, (str, bytes)):
        raise TypeError("branch statuses are a sequence of booleans")
    return list(closed)


@_guard_class
class AcOtsInstance(_BalancedCalculation):
    """An AC optimal transmission switching calculation instance.

    Its network holds every candidate branch at its initial status.
    """

    @property
    def options(self) -> dict[str, Any]:
        """The switching options as stated, spelled as the keyword arguments of
        :meth:`PioModule.to_ac_ots_instance`: ``switchable`` (``"all"``,
        ``"none"``, or a list of branch identities), ``switching_costs``
        (``{id: (open_cost, close_cost)}``), ``islanding``, ``max_open``,
        ``max_switched``, ``current_limits``, and ``stated_current_limits``
        (``{id: (from_pu, to_pu)}``, ``None`` for an unbounded side).
        """
        return self.module._inner._ac_ots_options()

    @property
    def branches(self) -> list[dict[str, Any]]:
        """One row per physical branch, in branch table order: ``id``,
        ``initial_closed``, ``switchable``, ``switching_cost`` (``(open_cost,
        close_cost)``, or ``None`` when no cost is stated and the branch
        switches at zero cost), ``stated_current`` (the stated ``(from_pu,
        to_pu)`` limits), and ``current`` (the limits that apply under the
        current limit policy). ``None`` in a limit pair is unbounded.
        """
        return self.module._inner._ac_ots_branches()

    @property
    def branch_order(self) -> list[str]:
        """Stable branch IDs in the order used by every topology vector."""
        return self.module._inner._ac_ots_branch_order()

    @property
    def initial_closed(self) -> list[bool]:
        """Initial switch positions in branch order, including out-of-service rows."""
        return self.module._inner._ac_ots_initial_closed()

    def validate_topology(self, closed: Sequence[bool]) -> float:
        """Check a final topology and return its switching cost.

        ``closed`` holds one boolean per branch, in branch table order. The
        check covers the length, the branches that cannot switch, the
        ``max_open`` and ``max_switched`` budgets, and the islanding policy;
        it does not certify AC feasibility. A refused topology raises
        :class:`PowerIOError` with code ``BUILD.INSTANCE.TOPOLOGY_INVALID``.
        """
        return self.module._inner._ac_ots_validate_topology(_branch_statuses(closed))

    def fix_topology(
        self, closed: Sequence[bool]
    ) -> tuple["AcOpfInstance", list[Diagnostic]]:
        """The AC optimal power flow over a final topology.

        Every branch row stays in the network with its final status. The
        switching options, current limits, and switching cost term are not
        part of the AC optimal power flow; the returned diagnostics report
        each one dropped, and the instance's module carries them too. The
        topology is checked as :meth:`validate_topology` checks it.
        """
        inner, diagnostics = self.module._inner._ac_ots_fix_topology(
            _branch_statuses(closed)
        )
        return PioModule(inner).value, list(diagnostics)


class McAcPfInstance(_MulticonductorCalculation):
    """A multiconductor AC power flow calculation instance."""


@_guard_class
class LinDist3FlowPfInstance(_MulticonductorCalculation):
    """A fixed-dispatch LinDist3Flow power-flow instance."""

    @property
    def metadata(self) -> dict[str, Any]:
        """Node/conductor axes, preparation actions, and reference phasors."""
        return self.module._inner._lindist3flow_metadata()


@_guard_class
class LinDist3FlowOpfInstance(_MulticonductorCalculation):
    """A radial fixed-reference multiconductor linear OPF instance."""

    @property
    def metadata(self) -> dict[str, Any]:
        """Node and conductor axes, roots, and reference phasors in volts/radians."""
        return self.module._inner._lindist3flow_metadata()


class McAcOpfInstance(_MulticonductorCalculation):
    """A multiconductor AC optimal power flow calculation instance."""


@_guard_class
class McSequentialSimulation(_MulticonductorCalculation):
    """A controls-off multiconductor sequential simulation specification."""

    @property
    def settings(self) -> dict[str, Any]:
        """Run-wide clock, scaling, and compatibility settings."""
        return self.module._inner._mc_sequential_settings()

    @property
    def capability_report(self) -> dict[str, Any]:
        """Electrical qualification findings, inactive controls, and source equivalents."""
        return self.module._inner._mc_sequential_capability_report()

    @property
    def load_branches(self) -> list[dict[str, Any]]:
        """Pre-resolved canonical load branches in stable order."""
        return self.module._inner._mc_sequential_load_branches()

    def step_schedule(self, step_index: int) -> dict[str, Any]:
        """Sample instant, step duration, and post-step clock for zero-based ``step_index``."""
        if isinstance(step_index, bool) or not isinstance(step_index, int):
            raise TypeError("step_index must be an integer")
        if step_index < 0:
            raise ValueError("step_index must be nonnegative")
        return self.module._inner._mc_sequential_step_schedule(step_index)

    def evaluate_loads_at(self, seconds: float) -> list[dict[str, Any]]:
        """Evaluate effective per-branch active and reactive powers (W, var) at ``seconds``."""
        if isinstance(seconds, bool) or not isinstance(seconds, (int, float)):
            raise TypeError("seconds must be a real number")
        return self.module._inner._mc_sequential_evaluate_loads_at(float(seconds))


@_guard_class
class AcScucInstance(_BalancedCalculation):
    """An AC security constrained unit commitment calculation instance."""

    @property
    def inputs(self) -> ScucInputs:
        """Scheduling, reserve, and contingency inputs."""
        return self.module._inner._ac_scuc_inputs()


class DcPfSolution(_BalancedCalculation, _CalculationSolution):
    """A DC power flow solution."""


class AcPfSolution(_BalancedCalculation, _CalculationSolution):
    """An AC power flow solution."""


class DcOpfSolution(_BalancedCalculation, _CalculationSolution):
    """A DC optimal power flow solution."""


class AcOpfSolution(_BalancedCalculation, _CalculationSolution):
    """An AC optimal power flow solution."""


@_guard_class
class AcOtsSolution(_BalancedCalculation, _CalculationSolution):
    """An AC optimal transmission switching result.

    Its network is the instance's network, with the initial branch statuses;
    :meth:`solved_network` gives the network with the final statuses and
    solved values.
    """

    @classmethod
    def from_ac_opf_solution(
        cls,
        instance: AcOtsInstance,
        closed: Sequence[bool],
        solution: "AcOpfSolution",
    ) -> "AcOtsSolution":
        """Attach the AC optimal power flow solution computed on
        ``instance.fix_topology(closed)``.

        The topology is checked as :meth:`AcOtsInstance.validate_topology`
        checks it, the solution must answer exactly the fixed-topology problem
        (its network, objective, and constraint selections), and open branches
        must carry no flow. Residuals and optimality are not checked. The
        result's module carries the instance module's records.
        """
        if not isinstance(instance, AcOtsInstance):
            raise TypeError("instance must be a powerio.AcOtsInstance")
        if not isinstance(solution, AcOpfSolution):
            raise TypeError("solution must be a powerio.AcOpfSolution")
        inner = instance.module._inner._ac_ots_solution(
            _branch_statuses(closed), solution.module._inner
        )
        return PioModule(inner).value

    @property
    def ac_solution(self) -> AcOpfSolution:
        """The AC OPF solution on the final topology, with its fixed instance."""
        return PioModule(self.module._inner._ac_ots_solution_ac_dispatch()).value

    @property
    def branch_closed(self) -> list[bool]:
        """The final branch statuses, in branch table order."""
        return self.module._inner._ac_ots_solution_branch_closed()

    @property
    def switching_cost(self) -> float:
        """The cost of the status changes against the initial topology."""
        return self.module._inner._ac_ots_solution_summary()[0]

    @property
    def branches_open(self) -> int:
        """The number of branches open in the final topology."""
        return self.module._inner._ac_ots_solution_summary()[1]

    @property
    def branches_switched(self) -> int:
        """The number of branches whose final status differs from the initial one."""
        return self.module._inner._ac_ots_solution_summary()[2]

    @property
    def objective(self) -> float:
        """The AC solution's objective, plus the switching cost when the
        instance's objective states the switching cost term."""
        return self.module._inner._ac_ots_solution_summary()[3]

    def solved_network(self) -> "PioModule":
        """The balanced network this result states: the final branch statuses
        with the solved bus voltages, generator dispatch, and branch flows
        applied, ready for :func:`emit`. The C ABI's
        ``pio_ac_ots_solution_materialize`` and PowerIO.jl's
        ``materialize_ac_ots_solution`` return the same network."""
        return PioModule(self.module._inner._ac_ots_solved_network())


class SocwrOpfSolution(_BalancedCalculation, _CalculationSolution):
    """A PowerModels SOCWR relaxation solution and objective lower bound."""


class McAcPfSolution(_MulticonductorCalculation, _CalculationSolution):
    """A multiconductor AC power flow solution."""


@_guard_class
class LinDist3FlowPfSolution(_MulticonductorCalculation, _CalculationSolution):
    """Fixed-dispatch LinDist3Flow values and monitored SI line limits."""

    @property
    def termination(self) -> str:
        """How the calculation ended."""
        return self.module._inner._lindist3flow_solution_termination()

    @property
    def limit_checks(self) -> list[dict[str, Any]]:
        """Monitored line ratings, values, loading ratios, and overload flags."""
        return self.module._inner._lindist3flow_limit_checks()

    def __getitem__(self, quantity: str) -> list[float]:
        """Copy one named primal column in its physical instance order."""
        return self.module._inner._lindist3flow_solution_values(quantity)


@_guard_class
class LinDist3FlowOpfSolution(_MulticonductorCalculation, _CalculationSolution):
    """LinDist3Flow primal values in squared volts, watts, and vars."""

    @property
    def termination(self) -> str:
        """How the calculation ended."""
        return self.module._inner._lindist3flow_solution_termination()

    @property
    def objective(self) -> float:
        """The reported objective value."""
        return self.module._inner._lindist3flow_solution_objective()

    def __getitem__(self, quantity: str) -> list[float]:
        """Copy one named primal column in its physical instance order."""
        return self.module._inner._lindist3flow_solution_values(quantity)


class McAcOpfSolution(_MulticonductorCalculation, _CalculationSolution):
    """A multiconductor AC optimal power flow solution."""


@_guard_class
class AcScucSolution(_BalancedCalculation, _CalculationSolution):
    """An AC security constrained unit commitment solution."""

    @property
    def termination(self) -> str:
        """How the calculation ended."""
        return self.module._inner._ac_scuc_solution_termination()

    @property
    def residuals(self) -> Residuals:
        """Reported active and reactive power balance residuals."""
        return self.module._inner._ac_scuc_solution_residuals()

    @property
    def producer(self) -> Optional[str]:
        """Producer or solver identity, when recorded."""
        return self.module._inner._ac_scuc_solution_producer()

    @property
    def network_outputs(self) -> ScucNetworkOutputs:
        """Per interval network outputs."""
        return self.module._inner._ac_scuc_solution_network_outputs()

    @property
    def device_outputs(self) -> ScucDeviceOutputs:
        """Per interval dispatchable device outputs."""
        return self.module._inner._ac_scuc_solution_device_outputs()

    @property
    def objective(self) -> Optional[float]:
        """Reported objective value, when present."""
        return self.module._inner._ac_scuc_solution_objective()


@_guard_class
class GeoLayer(_TypedValue):
    """A standalone geographic document: element points and routes keyed by
    element identity, in one coordinate space.

    :func:`parse` returns it for the canonical ``.geo.json``, GeoJSON, aliased
    CSV or JSON records, headerless buscoords CSV, and a PowerWorld ``.pwd``
    display. :func:`powerio.emit` writes the canonical document as
    ``geo-json``, and :func:`serialize` carries the layer through PowerIO IR.
    Place a layer onto a case with
    ``network.apply_geo_layer(layer.geojson)``.
    """

    @property
    def geojson(self) -> str:
        """The canonical ``.geo.json`` document for this layer."""
        result = emit(self.module, "geo-json")
        data = result.artifacts[0].data
        if data is None:
            raise ValueError("the layer emission returned no artifact bytes")
        return data.decode("utf-8")


def _emitted_text(module: "PioModule[Any]", format: str) -> str:
    """Emit ``module`` under one token and decode the single UTF-8 artifact."""
    result = emit(module, format)
    data = result.artifacts[0].data
    if data is None:
        raise ValueError(f"the {format} emission returned no artifact bytes")
    return data.decode("utf-8")


@_guard_class
class ContingencySet(_TypedValue):
    """A PSS/E contingency description file: the cases to run, the automatic
    specifications that state cases by rule, and the ``SKIP`` rules.

    :func:`parse` returns it for a ``.con`` file or for text declared as
    ``psse-con``, :func:`powerio.emit` writes it back under that token, and
    :func:`serialize` carries it through PowerIO IR. Bind a set to a case with
    ``network.resolve_contingencies(cases.text)`` and turn its automatic
    specifications into explicit cases with
    ``network.expand_contingencies(cases.text, groups.text)``.
    """

    @property
    def text(self) -> str:
        """The ``.con`` text for this set."""
        return _emitted_text(self.module, "psse-con")


@_guard_class
class SubsystemSet(_TypedValue):
    """A PSS/E subsystem description file: the named bus groups a contingency
    run and a monitored element file draw on.

    :func:`parse` returns it for a ``.sub`` file or for text declared as
    ``psse-sub``, and ``network.select_subsystem_buses(groups.text, name)``
    names the buses one subsystem selects.
    """

    @property
    def text(self) -> str:
        """The ``.sub`` text for this set."""
        return _emitted_text(self.module, "psse-sub")


@_guard_class
class MonitoredSet(_TypedValue):
    """A PSS/E monitored element file: the branches, interfaces, and voltage
    scopes a contingency run reports on.

    :func:`parse` returns it for a ``.mon`` file or for text declared as
    ``psse-mon``.
    """

    @property
    def text(self) -> str:
        """The ``.mon`` text for this set."""
        return _emitted_text(self.module, "psse-mon")


_VALUE_CLASSES: dict[str, type[_TypedValue]] = {
    "powerio.ContingencySet": ContingencySet,
    "powerio.GeoLayer": GeoLayer,
    "powerio.MonitoredSet": MonitoredSet,
    "powerio.SubsystemSet": SubsystemSet,
    "powerio.OperatingPoint<powerio.BalancedNetwork>": OperatingPoint,
    "powerio.OperatingPoint<powerio.MulticonductorNetwork>": OperatingPoint,
    "powerio.DcPfInstance": DcPfInstance,
    "powerio.AcPfInstance": AcPfInstance,
    "powerio.DcOpfInstance": DcOpfInstance,
    "powerio.AcOpfInstance": AcOpfInstance,
    "powerio.AcOtsInstance": AcOtsInstance,
    "powerio.McAcPfInstance": McAcPfInstance,
    "powerio.McAcOpfInstance": McAcOpfInstance,
    "powerio.McSequentialSimulation": McSequentialSimulation,
    "powerio.LinDist3FlowPfInstance": LinDist3FlowPfInstance,
    "powerio.LinDist3FlowOpfInstance": LinDist3FlowOpfInstance,
    "powerio.AcScucInstance": AcScucInstance,
    "powerio.DcPfSolution": DcPfSolution,
    "powerio.AcPfSolution": AcPfSolution,
    "powerio.DcOpfSolution": DcOpfSolution,
    "powerio.AcOpfSolution": AcOpfSolution,
    "powerio.AcOtsSolution": AcOtsSolution,
    "powerio.SocwrOpfSolution": SocwrOpfSolution,
    "powerio.McAcPfSolution": McAcPfSolution,
    "powerio.McAcOpfSolution": McAcOpfSolution,
    "powerio.LinDist3FlowPfSolution": LinDist3FlowPfSolution,
    "powerio.LinDist3FlowOpfSolution": LinDist3FlowOpfSolution,
    "powerio.AcScucSolution": AcScucSolution,
}


@_guard_class
class PioModule:
    """One typed value with diagnostics, producer, sources, source mappings,
    history, and extensions.
    """

    def __init__(self, inner: "_powerio._PioModule"):
        self._inner = inner

    def sever_source(self) -> "PioModule":
        """Copy this module without retained input bytes, forcing fresh emission.

        The original module is unchanged. Values, diagnostics, source
        descriptors, and history are preserved; preparing the copy has a cost
        separate from emission.
        """
        return PioModule(self._inner.sever_source())

    @classmethod
    def from_value(cls, value: Any) -> "PioModule":
        """Wrap an existing typed value without serializing it."""
        if isinstance(value, BalancedNetwork):
            return cls(_powerio._PioModule.from_balanced_network(value._inner))
        if isinstance(value, dist.MulticonductorNetwork):
            return cls(_powerio._PioModule.from_multiconductor_network(value._inner))
        if isinstance(value, _TypedValue):
            location = value._collection_entry
            inner = value.module._inner
            if location is not None:
                inner = location.root._inner
                if location.scenario_id is not None:
                    inner = inner._scenario_get(location.scenario_id)
                if location.time_index is not None:
                    inner = inner._time_series_get(location.time_index)
            return cls(inner._copy())
        raise TypeError("PioModule.from_value expects a typed PowerIO value")

    @property
    def value(self) -> Any:
        """The contained typed value."""
        type_name = self._inner._type_name
        if type_name == "powerio.BalancedNetwork":
            return BalancedNetwork(self._inner.as_balanced_network())
        if type_name == "powerio.MulticonductorNetwork":
            return dist.MulticonductorNetwork(self._inner.as_multiconductor_network())
        if type_name.startswith("powerio.TimeSeries<"):
            return TimeSeries._from_module(self)
        if type_name.startswith("powerio.ScenarioSet<"):
            return ScenarioSet._from_module(self)
        value_class = _VALUE_CLASSES.get(type_name)
        if value_class is None:
            raise RuntimeError(f"this binding has no Python class for {type_name}")
        return value_class(self)

    @property
    def type_name(self) -> str:
        """The canonical structural name of the contained value, such as
        ``powerio.OperatingPoint<powerio.BalancedNetwork>``. The C ABI and
        PowerIO IR name the same type with the same string.
        """
        return str(self._inner._type_name)

    @property
    def diagnostics(self) -> list[Diagnostic]:
        """The diagnostics stored on this module, in encounter order."""
        return list(self._inner.diagnostics)

    @property
    def extension_keys(self) -> list[str]:
        """The namespaces of the extensions this module carries, sorted."""
        return list(self._inner._extension_keys)

    def extension(self, namespace: str) -> Any:
        """The JSON value stored under ``namespace``, or ``None``.

        Only that value is decoded; the module is not serialized.
        """
        text = self._inner._extension_json(namespace)
        return None if text is None else _json.loads(text)

    def with_extension(self, namespace: str, value: Any) -> "PioModule":
        """A copy of this module carrying ``value`` under ``namespace``.

        ``value`` must be JSON serializable. The copy keeps the typed value,
        diagnostics, sources, and history without serializing them; an
        extension already stored under ``namespace`` is replaced. The original
        module is unchanged.
        """
        return PioModule(self._inner._with_extension_json(namespace, _json.dumps(value)))

    def to_balanced_report(self, base_mva: float = 100.0) -> Any:
        """Report whether a multiconductor network can become balanced."""
        return _json.loads(self._inner.lowering_readiness_json(base_mva))

    def to_balanced(self, base_mva: float = 100.0) -> "PioModule":
        """Transform a multiconductor network to a balanced module."""
        return PioModule(self._inner.lower_to_balanced(base_mva))

    def to_dc_pf_instance(self) -> "PioModule":
        """Build a DC power flow instance from a balanced network module."""
        return PioModule(self._inner._to_dc_pf_instance())

    def to_ac_pf_instance(self) -> "PioModule":
        """Build an AC power flow instance from a balanced network module."""
        return PioModule(self._inner._to_ac_pf_instance())

    def to_dc_opf_instance(self) -> "PioModule":
        """Build a DC optimal power flow instance from a balanced network module."""
        return PioModule(self._inner._to_dc_opf_instance())

    def to_ac_opf_instance(self) -> "PioModule":
        """Build an AC optimal power flow instance from a balanced network module."""
        return PioModule(self._inner._to_ac_opf_instance())

    def to_ac_ots_instance(
        self,
        *,
        switchable: Union[str, Sequence[str], None] = None,
        switching_costs: Optional[Mapping[str, tuple[float, float]]] = None,
        islanding: Optional[str] = None,
        max_open: Optional[int] = None,
        max_switched: Optional[int] = None,
        current_limits: Optional[str] = None,
        stated_current_limits: Optional[
            Mapping[str, tuple[Optional[float], Optional[float]]]
        ] = None,
    ) -> "PioModule":
        """Build an AC optimal transmission switching instance from a balanced
        network, AC optimal power flow, or AC optimal transmission switching
        module.

        With no option, this gives the default instance: every initially
        in-service branch may switch, at zero cost, islanding is forbidden,
        there is no budget and no current limit, and the objective gains the
        switching cost term. An AC optimal transmission switching module comes
        back unchanged.

        Any option makes the options explicit, as the C ABI's options struct
        and PowerIO.jl's ``AcOtsOptions`` do, and an option not given takes
        its explicit default:

        - ``switchable``: ``"all"`` (the default, which includes initially
          open branches), ``"none"``, or a list of branch identities.
        - ``switching_costs``: ``{branch_id: (open_cost, close_cost)}``; a
          branch with no entry switches at zero cost.
        - ``islanding``: ``"forbidden"`` (the default) or ``"allowed"``.
        - ``max_open``: the most branches open in the final topology,
          counting fixed open rows; ``None`` is no budget.
        - ``max_switched``: the most status changes; ``None`` is no budget.
        - ``current_limits``: ``"skip"`` (the default), ``"stated"``, or
          ``"derive_from_rate_a"``.
        - ``stated_current_limits``: ``{branch_id: (from_pu, to_pu)}``, per
          unit; ``None`` on a side is unbounded.

        The base problem and objective are kept, and the objective gains the
        switching cost term once. Refused options raise
        :class:`PowerIOError` with code
        ``BUILD.INSTANCE.SWITCHING_OPTIONS_INVALID``; an unknown policy name
        raises :class:`ValueError`.
        """
        if (
            switchable is None
            and switching_costs is None
            and islanding is None
            and max_open is None
            and max_switched is None
            and current_limits is None
            and stated_current_limits is None
        ):
            return PioModule(self._inner._to_ac_ots_instance())
        if switchable is None:
            selection, identities = "all", []
        elif isinstance(switchable, str):
            selection, identities = switchable, []
        else:
            selection, identities = "only", [str(identity) for identity in switchable]
        for name, budget in (("max_open", max_open), ("max_switched", max_switched)):
            if budget is not None and (
                isinstance(budget, bool) or not isinstance(budget, int) or budget < 0
            ):
                raise ValueError(f"{name} must be a nonnegative integer or None")
        costs = [
            (str(identity), float(open_cost), float(close_cost))
            for identity, (open_cost, close_cost) in (switching_costs or {}).items()
        ]
        limits = [
            (
                str(identity),
                None if from_pu is None else float(from_pu),
                None if to_pu is None else float(to_pu),
            )
            for identity, (from_pu, to_pu) in (stated_current_limits or {}).items()
        ]
        return PioModule(
            self._inner._to_ac_ots_instance_with_options(
                selection,
                identities,
                costs,
                "forbidden" if islanding is None else islanding,
                max_open,
                max_switched,
                "skip" if current_limits is None else current_limits,
                limits,
            )
        )

    def to_mc_ac_pf_instance(self) -> "PioModule":
        """Build a multiconductor AC power flow instance from a network module."""
        return PioModule(self._inner._to_mc_ac_pf_instance())

    def to_mc_ac_opf_instance(self) -> "PioModule":
        """Build a multiconductor AC optimal power flow instance from a network module."""
        return PioModule(self._inner._to_mc_ac_opf_instance())

    def to_lindist3flow_opf_instance(self) -> "PioModule":
        """Build a LinDist3Flow optimal power flow instance from a network module."""
        return PioModule(self._inner._to_lindist3flow_opf_instance())

    def to_lindist3flow_pf_instance(self) -> "PioModule":
        """Build a fixed-dispatch LinDist3Flow instance from a network module."""
        return PioModule(self._inner._to_lindist3flow_pf_instance())

    def __repr__(self) -> str:
        return repr(self._inner)


def _selected_collection_value(location: _CollectionEntry) -> Any:
    value = location.root.value
    time_index = location.time_index
    scenario_id = location.scenario_id
    while time_index is not None or scenario_id is not None:
        if isinstance(value, TimeSeries) and time_index is not None:
            value = value[time_index]
            time_index = None
        elif isinstance(value, ScenarioSet) and scenario_id is not None:
            value = value[scenario_id]
            scenario_id = None
        elif time_index is not None:
            raise TypeError("the selected value is not a TimeSeries")
        else:
            raise TypeError("the selected value is not a ScenarioSet")
    return value


def _refresh_collection_entry(target: Any, location: _CollectionEntry) -> None:
    refreshed = _selected_collection_value(location)
    if type(refreshed) is not type(target):
        raise RuntimeError("a collection update changed the entry type")
    if isinstance(target, BalancedNetwork):
        target._inner = refreshed._inner
        # Counts cached from the replaced handle may no longer hold, for
        # example the island count after a branch status update.
        for name in [name for name in vars(target) if name.startswith("n_")]:
            del target.__dict__[name]
    elif isinstance(target, dist.MulticonductorNetwork):
        target._inner = refreshed._inner
    elif isinstance(target, _TypedValue):
        target.module = refreshed.module
        target._collection_entry = refreshed._collection_entry
    else:
        raise TypeError("the selected value does not support typed updates")


@_guard
def apply_updates(
    target: Any,
    updates: Union[
        Iterable[OperatingPointUpdate],
        Iterable[NetworkUpdate],
        Iterable[CalculationUpdate],
    ],
) -> UpdateReport:
    """Validate and apply one batch of typed updates atomically.

    ``updates`` contains one update class: :class:`OperatingPointUpdate`,
    :class:`NetworkUpdate`, or :class:`CalculationUpdate`. Values are absolute
    replacements and power quantities carry their units in the typed value.
    ``target`` is a module or a value obtained by indexing a :class:`TimeSeries`
    or :class:`ScenarioSet`. If validation fails, the module is unchanged.
    """
    batch = list(updates)
    if isinstance(target, PioModule):
        return target._inner._apply_updates(batch)
    location = getattr(target, "_collection_entry", None)
    if not isinstance(location, _CollectionEntry):
        raise TypeError(
            "target must be a PioModule or a TimeSeries/ScenarioSet entry"
        )
    report = location.root._inner._apply_collection_updates(
        batch,
        time_index=location.time_index,
        scenario_id=location.scenario_id,
    )
    _refresh_collection_entry(target, location)
    return report


@_guard
def apply_bus_load_active_power(
    module: PioModule,
    bus_id: int,
    total: ActivePower,
    *,
    allocation: str = "proportional_to_current_active_power",
) -> UpdateReport:
    """Replace aggregate bus demand through an explicit PowerIO allocation rule.

    ``"proportional_to_current_active_power"`` preserves each participating
    load's current share. ``"equal"`` gives every participating load the same
    share, including when their current aggregate demand is zero. PowerIO
    requires stable load IDs and reports each load changed.
    """
    if not isinstance(module, PioModule):
        raise TypeError("module must be a PioModule")
    if not isinstance(total, ActivePower):
        raise TypeError("total must be an ActivePower")
    return module._inner._apply_bus_load_active_power(
        bus_id,
        total,
        allocation=allocation,
    )


def _path_from_source(source: Any) -> Optional[str]:
    if isinstance(source, str):
        return source
    if isinstance(source, (bytes, bytearray, memoryview)):
        return None
    try:
        path = _os.fspath(source)
    except TypeError:
        return None
    if isinstance(path, bytes):
        raise TypeError("a path-like source must return str, not bytes")
    return path


def _memory_from_source(source: Any, name: Optional[str]) -> tuple[bytes, str]:
    if isinstance(source, (bytes, bytearray, memoryview)):
        data = bytes(source)
    else:
        read = getattr(source, "read", None)
        if read is None:
            raise TypeError(
                "source must be a path, file object, or bytes-like object"
            )
        data = read()
        if isinstance(data, str):
            data = data.encode("utf-8")
        elif isinstance(data, (bytes, bytearray, memoryview)):
            data = bytes(data)
        else:
            raise TypeError("source.read() must return str or bytes-like data")
    if name is None:
        candidate = getattr(source, "name", None)
        try:
            candidate = _os.fspath(candidate) if candidate is not None else None
        except TypeError:
            candidate = None
        name = candidate if isinstance(candidate, str) else "<memory>"
    if not isinstance(name, str):
        raise TypeError("name must be a string")
    return data, name


class _Readable(_Protocol):
    def read(self) -> str | bytes | bytearray | memoryview:
        pass


@_guard
def parse(
    source: str | _os.PathLike[str] | bytes | bytearray | memoryview | _Readable,
    *,
    format: Optional[str] = None,
    name: Optional[str] = None,
    sincal_multiconductor: Optional[dist.SincalReadOptions] = None,
    sincal_balanced: Optional[SincalBalancedReadOptions] = None,
    acquisition_root: Optional[Any] = None,
    named_buffers: Optional[Mapping[str, bytes]] = None,
    dss_max_include_bytes: Optional[int] = None,
    dss_max_properties: Optional[int] = None,
) -> PioModule:
    """Parse a path, file object, or bytes-like source.

    For a file, use ``powerio.parse("case9.m")`` or pass a ``pathlib.Path``.
    PowerIO uses the path and contents to detect the format. Use ``format``
    to override detection. Pass bytes directly if already in memory, with
    an optional ``name`` for detection and diagnostics.

    A string is always a path. Pass raw text through ``io.StringIO`` or
    another file object. ``sincal_multiconductor`` requires explicit format
    ``sincal-multiconductor``; ``sincal_balanced`` requires ``sincal-balanced``.
    File companions stay beneath the file's parent,
    or an explicitly selected ``acquisition_root``. Memory sources use only
    ``named_buffers`` and never acquire companions from the filesystem.

    ``dss_max_include_bytes`` and ``dss_max_properties`` raise two limits of
    an OpenDSS read for a case too large for the defaults: the bytes it may
    pull in through includes (64 MiB) and the property assignments and edit
    records it may retain (4,194,304). They have no effect on other formats.
    """
    dss_limits = None
    for limit_name, limit in (("dss_max_include_bytes", dss_max_include_bytes), ("dss_max_properties", dss_max_properties)):
        if limit is None:
            continue
        if isinstance(limit, bool) or not isinstance(limit, int):
            raise TypeError(f"{limit_name} must be an integer")
        if limit < 0:
            raise ValueError(f"{limit_name} must not be negative")
        dss_limits = (dss_max_include_bytes, dss_max_properties)
    from . import _sienna_files
    if format is not None and format in _sienna_files.FORMATS:
        if sincal_balanced is not None or sincal_multiconductor is not None:
            raise ValueError("SINCAL options do not apply to Sienna bundles")
        return _sienna_files.parse(source, format, name=name, acquisition_root=acquisition_root, named_buffers=named_buffers)
    from . import _pypsa_files
    binary_format = _pypsa_files.detect(source, format)
    if binary_format is not None:
        if named_buffers is not None or acquisition_root is not None or sincal_balanced is not None or sincal_multiconductor is not None:
            raise ValueError("PyPSA binary containers are standalone sources")
        if name is not None and _path_from_source(source) is not None:
            raise ValueError("name is only valid for memory and file object sources. Use parse(path) for a file.")
        return _pypsa_files.parse(source, binary_format, name=name)
    balanced_selection, selection = _native_selections(sincal_balanced, sincal_multiconductor)
    path = _path_from_source(source)
    if path is not None:
        if name is not None:
            raise ValueError("name is only valid for memory and file object sources. Use parse(path) for a file.")
        if named_buffers is not None:
            raise ValueError("named_buffers applies only to memory and file object sources")
        root = _path_from_source(acquisition_root) if acquisition_root is not None else None
        if acquisition_root is not None and root is None:
            raise TypeError("acquisition_root must be a path")
        return PioModule(_powerio._PioModule._parse_path(path, format, selection, root, balanced_selection, dss_limits))
    if acquisition_root is not None:
        raise ValueError("acquisition_root applies only to path sources")
    buffers = None
    if named_buffers is not None:
        if not isinstance(named_buffers, Mapping):
            raise TypeError("named_buffers must map relative names to bytes-like data")
        buffers = []
        for buffer_name, buffer_data in named_buffers.items():
            if not isinstance(buffer_name, str) or not isinstance(buffer_data, (bytes, bytearray, memoryview)):
                raise TypeError("named_buffers must map relative names to bytes-like data")
            buffers.append((buffer_name, bytes(buffer_data)))
    data, source_name = _memory_from_source(source, name)
    return PioModule(_powerio._PioModule._parse_memory(data, source_name, format, selection, buffers, balanced_selection, dss_limits))


@_guard
def import_dss_sequential_simulation(
    source: Any,
    *,
    name: Optional[str] = None,
    acquisition_root: Optional[Any] = None,
    named_buffers: Optional[Mapping[str, bytes]] = None,
    override_controls_off: bool = False,
    load_law_policy: str = "qualified_dss_subset",
    dss_max_include_bytes: Optional[int] = None,
    dss_max_properties: Optional[int] = None,
) -> PioModule:
    """Import a restricted controls-off OpenDSS sequential simulation script."""
    if not isinstance(override_controls_off, bool):
        raise TypeError("override_controls_off must be a bool")
    if not isinstance(load_law_policy, str):
        raise TypeError("load_law_policy must be a string")
    dss_limits = None
    for limit_name, limit in (
        ("dss_max_include_bytes", dss_max_include_bytes),
        ("dss_max_properties", dss_max_properties),
    ):
        if limit is None:
            continue
        if isinstance(limit, bool) or not isinstance(limit, int):
            raise TypeError(f"{limit_name} must be an integer")
        if limit < 0:
            raise ValueError(f"{limit_name} must not be negative")
        dss_limits = (dss_max_include_bytes, dss_max_properties)
    path = _path_from_source(source)
    if path is not None:
        if name is not None:
            raise ValueError("name is only valid for memory and file object sources")
        if named_buffers is not None:
            raise ValueError("named_buffers applies only to memory and file object sources")
        root = _path_from_source(acquisition_root) if acquisition_root is not None else None
        if acquisition_root is not None and root is None:
            raise TypeError("acquisition_root must be a path")
        return PioModule(
            _powerio._PioModule._import_dss_simulation_path(
                path,
                override_controls_off,
                load_law_policy,
                root,
                dss_limits,
            )
        )
    if acquisition_root is not None:
        raise ValueError("acquisition_root applies only to path sources")
    buffers = None
    if named_buffers is not None:
        if not isinstance(named_buffers, Mapping):
            raise TypeError("named_buffers must map relative names to bytes-like data")
        buffers = []
        for buffer_name, buffer_data in named_buffers.items():
            if not isinstance(buffer_name, str) or not isinstance(
                buffer_data, (bytes, bytearray, memoryview)
            ):
                raise TypeError("named_buffers must map relative names to bytes-like data")
            buffers.append((buffer_name, bytes(buffer_data)))
    data, source_name = _memory_from_source(source, name)
    return PioModule(
        _powerio._PioModule._import_dss_simulation_memory(
            data,
            source_name,
            override_controls_off,
            load_law_policy,
            buffers,
            dss_limits,
        )
    )


def _result_from_native(result: dict[str, Any]) -> EmitResult:
    return EmitResult(
        artifacts=tuple(Artifact(**artifact) for artifact in result["artifacts"]),
        layout=result["layout"],
        fidelity=result["fidelity"],
        diagnostics=tuple(result["diagnostics"]),
        id_map=None if result.get("element_map") is None else _json.loads(result["element_map"]),
    )


def _emit_to_destination(
    module: PioModule,
    destination: Optional[Any],
    memory_call: Any,
    path_call: Any,
) -> EmitResult:
    if not isinstance(module, PioModule):
        raise TypeError("module must be a PioModule")
    if destination is None:
        return _result_from_native(memory_call())
    path = _path_from_source(destination)
    if path is not None:
        return _result_from_native(path_call(path))
    write = getattr(destination, "write", None)
    if write is None:
        raise TypeError("destination must be a path or writable file object")
    result = _result_from_native(memory_call())
    if result.layout != "file" or len(result.artifacts) != 1:
        raise ValueError("a directory emission requires a path destination")
    data = result.artifacts[0].data
    if data is None:
        raise ValueError("the emission returned no artifact bytes to write")
    # A text mode stream takes str and a binary one takes bytes. Ask a real
    # stream which it is rather than writing bytes and retrying on TypeError:
    # a TypeError raised inside the stream's own write would otherwise trigger
    # a second, partially duplicated write. A duck typed sink states neither,
    # so it keeps the retry.
    if isinstance(destination, _io.TextIOBase) or isinstance(
        getattr(destination, "encoding", None), str
    ):
        write(data.decode("utf-8"))
    elif isinstance(destination, (_io.RawIOBase, _io.BufferedIOBase)):
        write(data)
    else:
        try:
            write(data)
        except TypeError:
            write(data.decode("utf-8"))
    return result


@_guard
def emit(module: PioModule, format: str, destination: Optional[Any] = None) -> EmitResult:
    """Emit a module as one grid exchange format."""
    from . import _sienna_files
    if format is not None and format in _sienna_files.FORMATS:
        return _sienna_files.emit(module, format, destination)
    from . import _pypsa_files
    if format in _pypsa_files.FORMATS:
        if not isinstance(module, PioModule):
            raise TypeError("module must be a PioModule")
        return _pypsa_files.emit(module, format, destination)
    return _emit_to_destination(
        module,
        destination,
        lambda: module._inner._emit_memory(format),
        lambda path: module._inner._emit_path(format, path),
    )


@_guard
def serialize(module: PioModule, destination: Optional[Any] = None) -> EmitResult:
    """Serialize a module as PowerIO IR."""
    return _emit_to_destination(
        module,
        destination,
        module._inner._serialize_memory,
        module._inner._serialize_path,
    )


@_guard
def deserialize(source: Any) -> PioModule:
    """Deserialize PowerIO IR from a path, file object, or bytes-like source."""
    path = _path_from_source(source)
    if path is not None:
        return PioModule(_powerio._PioModule._deserialize_path(path))
    data, _ = _memory_from_source(source, None)
    return PioModule(_powerio._PioModule._deserialize_memory(data))


@_guard
def features() -> dict[str, bool]:
    """The build-time features compiled into this powerio installation.

    ``matrix``, ``dist``, and ``prob`` are unconditional dependencies of the
    extension and are always ``True``. ``gridfm`` reports whether GridFM
    Parquet parsing and emission were compiled in; the published wheel
    includes them, while a custom source build can omit them.
    """
    return {
        "matrix": True,
        "gridfm": bool(getattr(_powerio, "_has_gridfm", False)),
        "dist": True,
        "prob": True,
    }


@_guard
def diagnostic_record(diagnostic: Diagnostic) -> dict[str, Any]:
    """One diagnostic as a JSON-ready dictionary.

    ``code``, ``severity``, ``message``, and ``target`` are always present, in
    that order. ``id``, ``suggested_action``, and ``related`` follow when the
    diagnostic sets them, ``details`` when it is not ``None``, and ``spans``
    as ``source``, ``byte_start``, ``byte_end`` dictionaries when the
    diagnostic carries at least one span.
    """
    record: dict[str, Any] = {
        "code": diagnostic.code,
        "severity": diagnostic.severity,
        "message": diagnostic.message,
        "target": diagnostic.target,
    }
    if diagnostic.id:
        record["id"] = diagnostic.id
    if diagnostic.suggested_action:
        record["suggested_action"] = diagnostic.suggested_action
    if diagnostic.related:
        record["related"] = list(diagnostic.related)
    if diagnostic.details is not None:
        record["details"] = diagnostic.details
    if diagnostic.spans:
        record["spans"] = [
            {
                "source": span.source,
                "byte_start": span.byte_start,
                "byte_end": span.byte_end,
            }
            for span in diagnostic.spans
        ]
    return record


@_guard
def diagnostic_records(diagnostics: Iterable[Diagnostic]) -> list[dict[str, Any]]:
    """Every diagnostic as a JSON-ready dictionary, in the order given."""
    return [diagnostic_record(item) for item in diagnostics]


from . import powerworld  # noqa: E402  (needs emit, defined above)
