//! [`IndexedNetwork`]: the dense-indexed analysis view over a [`BalancedNetwork`].
//!
//! [`BalancedNetwork`] is the canonical data record: format neutral tables with no
//! analysis behavior. The matrix builders, connectivity diagnostics, and the
//! DC-OPF instance need things a plain table doesn't carry: a dense `[0, n)` bus
//! index, demand and shunts aggregated per bus, the in-service subsets, and the
//! reference bus. [`IndexCore`] derives those once from a borrowed `&BalancedNetwork`;
//! [`IndexedNetwork`] pairs that core with the network and answers the queries.
//! Keeping this off `BalancedNetwork` is what stops `BalancedNetwork` from turning into a god
//! type: data on one side, derived analysis on the other.
//!
//! The derived core is one `HashMap`, six `Vec<f64>`, and the HVDC injection
//! record. One-shot callers use
//! [`IndexedNetwork::new`], which builds and owns a throwaway core. A long-lived
//! handle (the Python and C ABI wrappers) builds an [`IndexCore`] once and
//! rebinds a borrowing view per query with
//! [`IndexedNetwork::with_core`], so repeated queries never re-fold the loads
//! and shunts.

use std::borrow::Cow;
use std::collections::HashMap;

use crate::hvdc::HvdcInjections;
use crate::network::{BalancedNetwork, Branch, BusId, BusType, Generator, Switch};
use crate::{Error, Result};

/// The owned derivation for one network snapshot behind [`IndexedNetwork`]: the
/// dense bus-id map plus the per-bus demand/shunt aggregates. Build it once with
/// [`IndexCore::build`] and reuse it across many [`IndexedNetwork::with_core`]
/// views of the same [`BalancedNetwork`].
#[derive(Debug, Clone)]
pub struct IndexCore {
    source: std::sync::Weak<crate::network::BalancedNetworkTables>,
    /// Stable bus id → dense index in `[0, n)`.
    bus_id_to_idx: HashMap<BusId, usize>,
    /// Active demand summed per bus (dense index order, MW).
    pd: Vec<f64>,
    /// Reactive demand summed per bus (MVAr).
    qd: Vec<f64>,
    /// Shunt conductance summed per bus (MW at V = 1 p.u.).
    gs: Vec<f64>,
    /// Shunt susceptance summed per bus (MVAr at V = 1 p.u.).
    bs: Vec<f64>,
    /// Fixed HVDC active injection summed per bus (MW).
    p_hvdc: Vec<f64>,
    /// Fixed HVDC reactive injection summed per bus (MVAr).
    q_hvdc: Vec<f64>,
    /// The per line record behind `p_hvdc` and `q_hvdc`.
    hvdc: HvdcInjections,
}

impl IndexCore {
    /// Index `net`: map bus ids to dense indices and fold every in-service
    /// load and shunt onto its bus. An out-of-service load or shunt draws
    /// nothing, so it is left out of `pd/qd/gs/bs` and of every matrix built
    /// from them, the same rule the power flow instances apply to loads and
    /// generators. Each in service HVDC line folds its fixed terminal
    /// injections into `p_hvdc/q_hvdc` by the rule
    /// [`BalancedNetwork::calc_hvdc_injections`] states.
    ///
    /// # Correctness
    /// Bus ids must be unique; a duplicate collapses two buses onto one dense
    /// index and silently corrupts every aggregate. Format readers run
    /// [`BalancedNetwork::validate`](crate::BalancedNetwork::validate) before
    /// this, so a parsed network satisfies it; a hand-built
    /// [`BalancedNetwork`] must call `validate` itself. Backstopped here by a
    /// `debug_assert`.
    #[must_use]
    pub fn build(net: &BalancedNetwork) -> Self {
        let n = net.buses().len();
        let bus_id_to_idx: HashMap<BusId, usize> = net
            .buses()
            .iter()
            .enumerate()
            .map(|(idx, b)| (b.id, idx))
            .collect();
        debug_assert_eq!(
            bus_id_to_idx.len(),
            n,
            "duplicate bus id in network (run BalancedNetwork::check_references first)"
        );
        let mut pd = vec![0.0; n];
        let mut qd = vec![0.0; n];
        for l in net.loads().iter().filter(|l| l.in_service) {
            if let Some(&idx) = bus_id_to_idx.get(&l.bus) {
                pd[idx] += l.p;
                qd[idx] += l.q;
            }
        }
        let mut gs = vec![0.0; n];
        let mut bs = vec![0.0; n];
        for s in net.shunts().iter().filter(|s| s.in_service) {
            if let Some(&idx) = bus_id_to_idx.get(&s.bus) {
                gs[idx] += s.g;
                bs[idx] += s.b;
            }
        }
        let hvdc = net.calc_hvdc_injections();
        let mut p_hvdc = vec![0.0; n];
        let mut q_hvdc = vec![0.0; n];
        for terminal in &hvdc.terminals {
            if let Some(&idx) = bus_id_to_idx.get(&terminal.bus) {
                p_hvdc[idx] += terminal.p;
                q_hvdc[idx] += terminal.q;
            }
        }
        Self {
            source: net.table_identity(),
            bus_id_to_idx,
            pd,
            qd,
            gs,
            bs,
            p_hvdc,
            q_hvdc,
            hvdc,
        }
    }
}

/// A `BalancedNetwork` paired with its derived [`IndexCore`]. The network is borrowed for
/// the common case, but owned when it had to be star-lowered (a 3-winding
/// transformer expanded into a star bus plus three branches via
/// `BalancedNetwork::expand_transformers_3w`); the core is owned ([`IndexedNetwork::new`])
/// or borrowed from a cached [`IndexCore`] ([`IndexedNetwork::with_core`]).
#[derive(Debug)]
pub struct IndexedNetwork<'n> {
    net: Cow<'n, BalancedNetwork>,
    core: Cow<'n, IndexCore>,
}

impl<'n> IndexedNetwork<'n> {
    /// Build a one-shot view that owns a freshly derived [`IndexCore`]. For
    /// repeated queries on a long-lived handle, cache an [`IndexCore`] and use
    /// [`with_core`](Self::with_core) so the derivation isn't rebuilt per call.
    #[must_use]
    pub fn new(net: &'n BalancedNetwork) -> Self {
        let net = net.expand_transformers_3w();
        let core = IndexCore::build(&net);
        Self {
            net,
            core: Cow::Owned(core),
        }
    }

    /// Reuse the index without allocating for the original snapshot and
    /// unchanged clones of it. After an edit, or for a different network,
    /// derive fresh rows and aggregates. A network with an active three-winding
    /// transformer always gets a fresh index over its star expansion.
    #[must_use]
    pub fn with_core(net: &'n BalancedNetwork, core: &'n IndexCore) -> Self {
        if !core.source.ptr_eq(&net.table_identity()) {
            return Self::new(net);
        }
        let net = net.expand_transformers_3w();
        let core = match &net {
            Cow::Borrowed(_) => Cow::Borrowed(core),
            Cow::Owned(expanded) => Cow::Owned(IndexCore::build(expanded)),
        };
        Self { net, core }
    }

    /// The underlying network (the star-lowered form when a 3-winding transformer
    /// was expanded).
    #[inline]
    pub fn network(&self) -> &BalancedNetwork {
        &self.net
    }

    #[inline]
    pub fn n(&self) -> usize {
        self.net.buses().len()
    }

    #[inline]
    pub fn base_mva(&self) -> f64 {
        self.net.base_mva()
    }

    /// The divisor for turning a power quantity (shunt, load, generation) into
    /// per unit. `base_mva` for a raw network; `1.0` for a normalized one, whose
    /// powers are already per unit (so a second division would scale them twice).
    /// `base_mva` itself stays at the system base — for MW recovery and
    /// write-back — so use this, not `base_mva`, wherever the intent is "÷ base
    /// to get per unit". The effect is that a per-unit matrix builder yields the
    /// same matrix for a network and its [`to_normalized`](BalancedNetwork::to_normalized)
    /// form.
    #[inline]
    pub fn per_unit_base(&self) -> f64 {
        self.net.per_unit_base()
    }

    /// A branch/bus angle field (`shift`, `va`) in radians. The raw model stores
    /// angles in degrees; a normalized network already stores radians, so for it
    /// this is the identity. The angle analogue of
    /// [`per_unit_base`](Self::per_unit_base): a builder gets the same radians
    /// whether it is handed a network or its
    /// [`to_normalized`](BalancedNetwork::to_normalized) form, so the matrix comes out
    /// the same.
    #[inline]
    pub fn to_radians(&self, angle: f64) -> f64 {
        if self.net.is_normalized() {
            angle
        } else {
            angle.to_radians()
        }
    }

    #[inline]
    pub fn name(&self) -> &str {
        self.net.name()
    }

    /// All branches, in source order (column order for incidence-based builds).
    #[inline]
    pub fn branches(&self) -> &[Branch] {
        self.net.branches()
    }

    /// All generators, in source order.
    #[inline]
    pub fn generators(&self) -> &[Generator] {
        self.net.generators()
    }

    /// Resolve a bus id to its dense `[0, n)` index.
    #[inline]
    pub fn bus_index(&self, bus_id: BusId) -> Option<usize> {
        self.core.bus_id_to_idx.get(&bus_id).copied()
    }

    /// The bus id at dense index `idx` — the inverse of
    /// [`bus_index`](Self::bus_index).
    ///
    /// # Panics
    /// Panics if `idx >= n`. Pass a dense index (e.g. from [`bus_index`](Self::bus_index) or a
    /// matrix row), not a raw bus id.
    #[inline]
    pub fn bus_id(&self, idx: usize) -> BusId {
        self.net.buses()[idx].id
    }

    /// Nodal active demand, length `n`.
    #[inline]
    pub fn pd(&self) -> &[f64] {
        &self.core.pd
    }

    /// Nodal reactive demand, length `n`.
    #[inline]
    pub fn qd(&self) -> &[f64] {
        &self.core.qd
    }

    /// Nodal shunt conductance, length `n`.
    #[inline]
    pub fn gs(&self) -> &[f64] {
        &self.core.gs
    }

    /// Nodal shunt susceptance, length `n`.
    #[inline]
    pub fn bs(&self) -> &[f64] {
        &self.core.bs
    }

    /// Nodal fixed HVDC active injection, length `n`: `-pf` at each in
    /// service line's from bus and `+pt` at its to bus, summed per bus, in
    /// the unit of [`pd`](Self::pd). A calculation under
    /// [`HvdcTreatment::FixedInjection`](crate::HvdcTreatment) adds it to the
    /// net injection beside generation minus demand.
    #[inline]
    pub fn p_hvdc(&self) -> &[f64] {
        &self.core.p_hvdc
    }

    /// Nodal fixed HVDC reactive injection, length `n`: `+qf` at each in
    /// service line's from bus and `+qt` at its to bus, summed per bus, in
    /// the unit of [`qd`](Self::qd).
    #[inline]
    pub fn q_hvdc(&self) -> &[f64] {
        &self.core.q_hvdc
    }

    /// The per line record behind [`p_hvdc`](Self::p_hvdc) and
    /// [`q_hvdc`](Self::q_hvdc), including the lines that inject nothing.
    #[inline]
    pub fn hvdc_injections(&self) -> &HvdcInjections {
        &self.core.hvdc
    }

    /// In-service branches with their index into [`branches`](Self::branches).
    pub fn in_service_branches(&self) -> impl Iterator<Item = (usize, &Branch)> {
        self.net
            .branches()
            .iter()
            .enumerate()
            .filter(|(_, b)| b.in_service)
    }

    /// Whether branch row `row` of this view's network enters the AC
    /// analysis: it is in service, joins two distinct buses that resolve and
    /// are not typed isolated, and has a series impedance the pi model can
    /// divide by ([`calc_series_admittance_of`](crate::calc_series_admittance_of)
    /// returns a finite admittance, the guard every admittance builder
    /// shares). An out of range row is not one.
    ///
    /// This is the branch set an AC preparation keeps as branch columns. A
    /// DC formula that reads only the reactance can keep a purely resistive
    /// branch as a zero weight column in addition.
    #[must_use]
    pub fn is_analysis_branch(&self, row: usize) -> bool {
        let Some(branch) = self.net.branches().get(row) else {
            return false;
        };
        if !branch.in_service || branch.from == branch.to {
            return false;
        }
        let energized = |bus| {
            self.bus_index(bus)
                .is_some_and(|index| self.net.buses()[index].kind != BusType::Isolated)
        };
        energized(branch.from)
            && energized(branch.to)
            && matches!(
                crate::calc_series_admittance_of(branch.r, branch.x, row),
                Ok(Some(_))
            )
    }

    /// In-service generators with their index into [`generators`](Self::generators).
    pub fn in_service_gens(&self) -> impl Iterator<Item = (usize, &Generator)> {
        self.net
            .generators()
            .iter()
            .enumerate()
            .filter(|(_, g)| g.in_service)
    }

    /// Dense indices of every reference (slack) bus, in ascending order. A
    /// network may carry more than one [`BusType::Ref`] (a slack per island, or
    /// several the source file marked) — the matrix layer grounds one row/column
    /// per entry. Empty when the network has no reference bus.
    pub fn reference_bus_indices(&self) -> Vec<usize> {
        self.net
            .buses()
            .iter()
            .enumerate()
            .filter(|(_, b)| b.kind == BusType::Ref)
            .map(|(i, _)| i)
            .collect()
    }

    /// Dense index of the single reference (slack) bus. Errors unless exactly
    /// one [`BusType::Ref`] exists; for the multi-reference case use
    /// [`reference_bus_indices`](Self::reference_bus_indices).
    pub fn reference_bus_index(&self) -> Result<usize> {
        match self.reference_bus_indices().as_slice() {
            [r] => Ok(*r),
            other => Err(Error::reference_bus_count(other.len())),
        }
    }

    /// The in-service topology as undirected edges between dense bus
    /// indices: `(branch, from, to)`, where `branch` indexes the network's
    /// branch table. Out-of-service branches are skipped and parallel
    /// branches stay separate edges, so a graph library of your choice can
    /// build its graph from this without PowerIO exposing one.
    pub fn branch_edges(&self) -> impl Iterator<Item = (usize, usize, usize)> + '_ {
        self.in_service_branches().filter_map(|(branch, br)| {
            Some((branch, self.bus_index(br.from)?, self.bus_index(br.to)?))
        })
    }

    /// In-service switches that are closed and join two distinct buses, with
    /// their index into the network's switch table. A closed switch is an
    /// ideal connection: its two buses are one electrical node.
    pub fn closed_switches(&self) -> impl Iterator<Item = (usize, &Switch)> {
        self.net
            .switches()
            .iter()
            .enumerate()
            .filter(|(_, switch)| switch.closed && switch.from != switch.to)
    }

    /// Error if a closed switch joins two buses.
    ///
    /// The matrix builders and solver preparations stamp branches only, so on
    /// a network that still carries a closed switch they leave its two buses
    /// apart. Normalization merges closed switches by default
    /// ([`ClosedSwitchPolicy::Merge`](crate::ClosedSwitchPolicy::Merge)), and
    /// [`merge_buses`](BalancedNetwork::merge_buses) merges them under a rule
    /// that selects them; call this before building to refuse a network that
    /// skipped both.
    ///
    /// # Errors
    /// [`Error::ClosedSwitch`] naming the first closed switch and the count,
    /// with the calls that merge them.
    /// Also refuses AC/DC equivalent equipment before legacy AC calculations.
    pub fn check_closed_switches(&self) -> Result<()> {
        self.network().require_no_ac_dc_equivalent()?;
        match self.closed_switches().next() {
            Some((row, switch)) => Err(Error::ClosedSwitch {
                row,
                from: switch.from,
                to: switch.to,
                closed: self.closed_switches().count(),
            }),
            None => Ok(()),
        }
    }

    /// Number of connected components in the in-service topology: buses
    /// joined by in-service branches or closed switches.
    pub fn calc_island_count(&self) -> usize {
        let labels = self.calc_island_labels();
        (0..labels.len()).filter(|&i| labels[i] == i).count()
    }

    /// Connected-component label per dense bus index (in-service topology): two
    /// buses share a label iff a path of in-service branches and closed
    /// switches joins them, and an isolated bus is its own component. Labels
    /// are representative indices in `[0, n)`, not a dense `[0, k)` range — use
    /// them for equality grouping (e.g. checking every island carries a
    /// reference bus to ground).
    pub fn calc_island_labels(&self) -> Vec<usize> {
        let edges = self
            .in_service_branches()
            .map(|(_, br)| (br.from, br.to))
            .chain(self.closed_switches().map(|(_, sw)| (sw.from, sw.to)))
            .filter_map(|(from, to)| Some((self.bus_index(from)?, self.bus_index(to)?)));
        crate::union_find::calc_component_labels(self.n(), edges)
    }

    /// Error unless every connected component of the in-service topology carries
    /// at least one reference (slack) bus. This is the grounding precondition
    /// for the DC Laplacian: an island with no reference leaves its all-ones
    /// null vector in the system, so the reference-grounded Laplacian stays
    /// singular. With one reference in a single island it reduces to the
    /// single slack requirement. Reports the count of ungrounded components.
    /// Closed switches join their buses here as they do in
    /// [`calc_island_labels`](Self::calc_island_labels).
    pub fn check_reference_coverage(&self) -> Result<()> {
        let labels = self.calc_island_labels();
        // Mark each component (by its representative index in `[0, n)`) that holds
        // a reference. A Vec<bool> keyed by label avoids hashing and uses one
        // flat allocation.
        let mut grounded = vec![false; labels.len()];
        for r in self.reference_bus_indices() {
            grounded[labels[r]] = true;
        }
        // A component shows up once at its root (`labels[i] == i`); count the
        // roots whose component was never grounded.
        let ungrounded = (0..labels.len())
            .filter(|&i| labels[i] == i && !grounded[i])
            .count();
        if ungrounded > 0 {
            return Err(Error::UngroundedComponent {
                components: ungrounded,
            });
        }
        Ok(())
    }

    /// True iff the in-service topology, branches and closed switches alike,
    /// is a forest (`|E| = |V| - components`).
    pub fn is_radial(&self) -> bool {
        let edges = self.in_service_branches().count() + self.closed_switches().count();
        edges == self.n().saturating_sub(self.calc_island_count())
    }

    /// Calculate a one-shot topological diagnostic. Closed switches join their
    /// buses as they do in [`calc_island_labels`](Self::calc_island_labels).
    pub fn calc_connectivity_report(&self) -> ConnectivityReport {
        let mut connected = vec![false; self.n()];
        let edges = self
            .in_service_branches()
            .map(|(_, br)| (br.from, br.to))
            .chain(self.closed_switches().map(|(_, sw)| (sw.from, sw.to)));
        for (from, to) in edges {
            if let (Some(i), Some(j)) = (self.bus_index(from), self.bus_index(to)) {
                connected[i] = true;
                connected[j] = true;
            }
        }
        ConnectivityReport {
            n_buses: self.n(),
            n_branches_in_service: self.net.branches().iter().filter(|b| b.in_service).count(),
            n_components: self.calc_island_count(),
            isolated_buses: (0..self.n()).filter(|&i| !connected[i]).collect(),
        }
    }
}

/// Topological invariants the TUI Inspect screen and downstream solvers care
/// about.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
#[non_exhaustive]
pub struct ConnectivityReport {
    pub n_buses: usize,
    pub n_branches_in_service: usize,
    pub n_components: usize,
    /// Dense bus indices with no incident in-service branch or closed switch
    /// to another bus.
    pub isolated_buses: Vec<usize>,
}

impl ConnectivityReport {
    #[inline]
    pub fn is_single_island(&self) -> bool {
        self.n_components == 1 && self.isolated_buses.is_empty()
    }
}

/// Dense island labels over `n` buses joined by the edges
/// `from_bus[e]`–`to_bus[e]`: two buses share a label iff a path of edges
/// joins them, and labels run `0..k` in order of each island's first bus.
/// Over a preparation's `branches.from_bus` and `branches.to_bus` columns
/// these are the islands of the problem it carries. The grouping is
/// [`IndexedNetwork::calc_island_labels`]'s (one union-find), renumbered
/// densely where that one labels each island by a representative bus.
///
/// # Panics
/// Panics if `from_bus` and `to_bus` differ in length or name a bus `>= n`.
#[must_use]
pub fn calc_dense_island_labels(n: usize, from_bus: &[usize], to_bus: &[usize]) -> Vec<usize> {
    assert_eq!(
        from_bus.len(),
        to_bus.len(),
        "calc_dense_island_labels: {} from buses for {} to buses",
        from_bus.len(),
        to_bus.len()
    );
    let roots = crate::union_find::calc_component_labels(
        n,
        from_bus.iter().copied().zip(to_bus.iter().copied()),
    );
    let mut label_of_root = vec![usize::MAX; n];
    let mut next = 0;
    roots
        .into_iter()
        .map(|root| {
            if label_of_root[root] == usize::MAX {
                label_of_root[root] = next;
                next += 1;
            }
            label_of_root[root]
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::{IndexCore, IndexedNetwork, calc_dense_island_labels};
    use crate::network::{
        BalancedNetwork, Branch, Bus, BusId, BusType, Extras, Hvdc, Impedance, Load, Shunt,
        Transformer3W, Winding,
    };

    #[test]
    fn analysis_branches_exclude_what_no_preparation_carries() {
        let mut buses: Vec<Bus> = (1..=4)
            .map(|id| Bus::new(BusId(id), BusType::Pq, 230.0))
            .collect();
        buses[0].kind = BusType::Ref;
        buses[3].kind = BusType::Isolated;
        let line = |from, to, r, x| Branch::new(BusId(from), BusId(to), r, x);
        let mut net = BalancedNetwork::in_memory(
            "analysis",
            100.0,
            buses,
            vec![
                line(1, 2, 0.01, 0.1),
                line(2, 3, 0.0, 0.0),
                line(2, 2, 0.01, 0.1),
                line(3, 4, 0.01, 0.1),
                line(1, 3, 0.01, 0.1),
            ],
        );
        net.branches_mut()[4].in_service = false;
        let view = IndexedNetwork::new(&net);
        let rows: Vec<bool> = (0..6).map(|row| view.is_analysis_branch(row)).collect();
        assert_eq!(rows, [true, false, false, false, false, false]);
    }

    #[test]
    fn dense_island_labels_number_islands_by_first_bus() {
        assert_eq!(
            calc_dense_island_labels(6, &[4, 1, 5], &[2, 3, 0]),
            [0, 1, 2, 1, 2, 0]
        );
        assert_eq!(calc_dense_island_labels(3, &[], &[]), [0, 1, 2]);
    }

    fn bus(id: usize, kind: BusType) -> Bus {
        Bus {
            id: BusId(id),
            kind,
            vm: 1.0,
            va: 0.0,
            base_kv: 1.0,
            vmax: 1.1,
            vmin: 0.9,
            evhi: None,
            evlo: None,
            area: 1,
            zone: 1,
            name: None,
            uid: None,
            location: None,
            extras: Extras::new(),
        }
    }

    fn agg_net() -> BalancedNetwork {
        let mut net = BalancedNetwork::in_memory(
            "agg",
            100.0,
            vec![bus(1, BusType::Ref), bus(2, BusType::Pq)],
            Vec::new(),
        );
        net.loads_mut().push(Load {
            bus: BusId(1),
            p: 10.0,
            q: 5.0,
            voltage_model: None,
            in_service: true,
            uid: None,
            extras: Extras::new(),
        });
        net.loads_mut().push(Load {
            bus: BusId(1),
            p: 3.0,
            q: 1.0,
            voltage_model: None,
            in_service: true,
            uid: None,
            extras: Extras::new(),
        });
        net.shunts_mut().push(Shunt {
            bus: BusId(1),
            g: 0.2,
            b: 0.4,
            in_service: true,
            section_count: None,
            control: None,
            uid: None,
            extras: Extras::new(),
        });
        net.shunts_mut().push(Shunt {
            bus: BusId(1),
            g: 0.1,
            b: 0.3,
            in_service: true,
            section_count: None,
            control: None,
            uid: None,
            extras: Extras::new(),
        });
        net
    }

    fn assert_aggregates(view: &IndexedNetwork) {
        let i = view.bus_index(BusId(1)).unwrap();
        assert!((view.pd()[i] - 13.0).abs() < 1e-12);
        assert!((view.qd()[i] - 6.0).abs() < 1e-12);
        assert!((view.gs()[i] - 0.3).abs() < 1e-12);
        assert!((view.bs()[i] - 0.7).abs() < 1e-12);
        let j = view.bus_index(BusId(2)).unwrap();
        assert!(view.pd()[j].abs() < 1e-12);
        assert!(view.gs()[j].abs() < 1e-12);
    }

    fn three_winding(a: usize, b: usize, c: usize) -> Transformer3W {
        let winding = |bus| Winding {
            bus: BusId(bus),
            tap: 1.0,
            shift: 0.0,
            nominal_kv: 0.0,
            rate_a: f64::INFINITY,
            rate_b: f64::INFINITY,
            rate_c: f64::INFINITY,
            control: None,
        };
        let imp = Impedance {
            r: 0.0,
            x: 0.1,
            base_mva: 100.0,
        };
        Transformer3W {
            windings: [winding(a), winding(b), winding(c)],
            z: [imp, imp, imp],
            star_vm: 1.0,
            star_va: 0.0,
            mag_g: 0.0,
            mag_b: 0.0,
            magnetizing_connection: crate::network::MagnetizingConnection::StarPoint,
            in_service: true,
            name: None,
            uid: None,
            extras: Extras::new(),
        }
    }

    #[test]
    fn three_winding_star_lowering_adds_a_grounded_star_bus_with_its_magnetizing_shunt() {
        // Three buses joined only by a 3-winding transformer; bus 1 is the
        // reference. The view star-lowers it into one grounded component plus a
        // synthetic star bus that carries the magnetizing shunt.
        let mut net = BalancedNetwork::in_memory(
            "t3w",
            100.0,
            vec![
                bus(1, BusType::Ref),
                bus(2, BusType::Pq),
                bus(3, BusType::Pq),
            ],
            Vec::new(),
        );
        let mut t = three_winding(1, 2, 3);
        t.mag_b = 0.05; // p.u. on the system base
        net.transformers_3w_mut().push(t);

        let view = IndexedNetwork::new(&net);
        assert_eq!(view.n(), 4, "three buses plus the synthetic star point");
        assert_eq!(view.calc_island_count(), 1);
        view.check_reference_coverage().unwrap();

        // The star bus is the last dense index; its susceptance is the magnetizing
        // b scaled to the system base (raw network: × base_mva).
        let star = view.n() - 1;
        assert!((view.bs()[star] - 0.05 * 100.0).abs() < 1e-9);
        for i in 0..3 {
            assert!(view.bs()[i].abs() < 1e-12, "original buses carry no shunt");
        }

        // The canonical model keeps the typed record and gains no buses/branches.
        assert_eq!(net.buses().len(), 3);
        assert_eq!(net.branches().as_slice(), []);
        assert_eq!(net.transformers_3w().len(), 1);
    }

    #[test]
    fn out_of_service_three_winding_is_not_expanded() {
        let mut net = BalancedNetwork::in_memory(
            "t3w",
            100.0,
            vec![
                bus(1, BusType::Ref),
                bus(2, BusType::Pq),
                bus(3, BusType::Pq),
            ],
            Vec::new(),
        );
        let mut t = three_winding(1, 2, 3);
        t.in_service = false;
        net.transformers_3w_mut().push(t);

        let view = IndexedNetwork::new(&net);
        // No star bus is synthesized for an out-of-service transformer, so the
        // three buses stay as three islands (no spurious star point).
        assert_eq!(view.n(), 3);
        assert_eq!(view.calc_island_count(), 3);
    }

    #[test]
    fn aggregates_sum_multiple_loads_and_shunts_per_bus() {
        // PSS/E and PowerModels admit several loads/shunts on one bus; the
        // per-bus fold must add them, not overwrite (last-writer-wins would pass
        // every MATPOWER fixture, which folds one load per bus).
        let net = agg_net();
        assert_aggregates(&IndexedNetwork::new(&net));
    }

    #[test]
    fn aggregates_leave_out_out_of_service_loads_and_shunts() {
        // A PSS/E load or fixed shunt with STATUS 0 stays in the network as a
        // record but draws nothing; folding it in would put its demand into
        // every power flow and its admittance on the Ybus diagonal.
        let mut net = agg_net();
        net.loads_mut().push(Load {
            bus: BusId(1),
            p: 50.0,
            q: 20.0,
            voltage_model: None,
            in_service: false,
            uid: None,
            extras: Extras::new(),
        });
        net.shunts_mut().push(Shunt {
            bus: BusId(1),
            g: 7.0,
            b: 9.0,
            in_service: false,
            section_count: None,
            control: None,
            uid: None,
            extras: Extras::new(),
        });
        assert_aggregates(&IndexedNetwork::new(&net));
        let core = IndexCore::build(&net);
        assert_aggregates(&IndexedNetwork::with_core(&net, &core));
    }

    #[test]
    fn branch_edges_list_the_in_service_branches_between_dense_indices() {
        // Bus ids 10, 20, 30 take dense indices 0, 1, 2. Two parallel lines
        // join 10 and 20; the 20-30 line is out of service.
        let mut out = crate::network::Branch::new(BusId(20), BusId(30), 0.0, 0.1);
        out.in_service = false;
        let net = BalancedNetwork::in_memory(
            "edges",
            100.0,
            vec![
                bus(10, BusType::Ref),
                bus(20, BusType::Pq),
                bus(30, BusType::Pq),
            ],
            vec![
                crate::network::Branch::new(BusId(10), BusId(20), 0.0, 0.1),
                crate::network::Branch::new(BusId(20), BusId(10), 0.0, 0.2),
                out,
            ],
        );
        let view = IndexedNetwork::new(&net);
        assert_eq!(
            view.branch_edges().collect::<Vec<_>>(),
            [(0, 0, 1), (1, 1, 0)]
        );
        let labels = view.calc_island_labels();
        assert_eq!(labels[0], labels[1]);
        assert_ne!(labels[0], labels[2]);
        assert_eq!(view.calc_island_count(), 2);
    }

    #[test]
    fn a_bus_reached_only_through_a_closed_switch_is_not_islanded() {
        // Bus 1 (reference) - bus 2 by a line; bus 3 hangs off bus 2 by a
        // closed switch and bus 4 by an open one.
        let mut net = BalancedNetwork::in_memory(
            "switches",
            100.0,
            vec![
                bus(1, BusType::Ref),
                bus(2, BusType::Pq),
                bus(3, BusType::Pq),
                bus(4, BusType::Pq),
            ],
            vec![crate::network::Branch::new(BusId(1), BusId(2), 0.0, 0.1)],
        );
        net.switches_mut().extend([
            crate::network::Switch::new(BusId(2), BusId(3), true),
            crate::network::Switch::new(BusId(2), BusId(4), false),
        ]);
        let view = IndexedNetwork::new(&net);
        let labels = view.calc_island_labels();
        assert_eq!(labels[0], labels[2], "the closed switch joins bus 3");
        assert_ne!(labels[0], labels[3], "the open switch does not join bus 4");
        assert_eq!(view.calc_island_count(), 2);
        let report = view.calc_connectivity_report();
        assert_eq!(report.n_components, 2);
        assert_eq!(report.isolated_buses, vec![3]);
        assert!(view.is_radial());
        let error = view.check_reference_coverage().unwrap_err();
        assert!(matches!(
            error,
            crate::Error::UngroundedComponent { components: 1 }
        ));

        // The matrix builders model no switches; the strict check refuses
        // the closed one rather than leaving bus 3 apart.
        let error = view.check_closed_switches().unwrap_err();
        assert_eq!(error.code().code, "BUILD.SWITCH.CLOSED");
        assert!(error.to_string().contains("merge_buses"));
        net.switches_mut()[0].closed = false;
        IndexedNetwork::new(&net).check_closed_switches().unwrap();
    }

    #[test]
    fn with_core_matches_one_shot_view() {
        // A view over a cached core sees the same aggregates as a fresh one.
        let net = agg_net();
        let core = IndexCore::build(&net);
        assert_aggregates(&IndexedNetwork::with_core(&net, &core));
    }

    #[test]
    fn cached_view_borrows_an_unchanged_clone_without_retaining_the_tables() {
        let net = agg_net();
        let core = IndexCore::build(&net);
        let same = net.clone();
        drop(net);
        {
            let view = IndexedNetwork::with_core(&same, &core);
            assert!(matches!(view.core, std::borrow::Cow::Borrowed(_)));
            assert_aggregates(&view);
        }
        drop(same);
        assert_eq!(core.source.strong_count(), 0);
        let replacement = agg_net();
        let fresh = IndexedNetwork::with_core(&replacement, &core);
        assert!(matches!(fresh.core, std::borrow::Cow::Owned(_)));
    }

    #[test]
    fn cached_view_follows_a_load_edit_on_the_original_handle() {
        let mut net = agg_net();
        let core = IndexCore::build(&net);
        net.loads_mut()[0].p += 17.0;
        let view = IndexedNetwork::with_core(&net, &core);
        assert_eq!(view.pd(), IndexedNetwork::new(&net).pd());
    }

    #[test]
    fn cached_view_matches_fresh_axes_and_aggregates_after_substitution() {
        let mut net = agg_net();
        let mut link = Hvdc::new(BusId(1), BusId(2));
        link.pf = 100.0;
        link.pt = 97.0;
        net.hvdc_mut().push(link);
        let core = IndexCore::build(&net);
        let mut other = net.clone();
        other.buses_mut().swap(0, 1);
        other.shunts_mut()[0].in_service = false;
        other.loads_mut()[0].bus = BusId(2);
        other.hvdc_mut()[0].in_service = false;
        let view = IndexedNetwork::with_core(&other, &core);
        let fresh = IndexedNetwork::new(&other);
        assert_eq!(view.bus_index(BusId(1)), fresh.bus_index(BusId(1)));
        assert_eq!(view.pd(), fresh.pd());
        assert_eq!(view.qd(), fresh.qd());
        assert_eq!(view.gs(), fresh.gs());
        assert_eq!(view.bs(), fresh.bs());
        assert_eq!(view.p_hvdc(), fresh.p_hvdc());
        assert_eq!(view.q_hvdc(), fresh.q_hvdc());
        assert_eq!(view.hvdc_injections().out_of_service, [0]);
        assert_aggregates(&IndexedNetwork::with_core(&net, &core));
    }

    #[test]
    fn hvdc_lines_fold_into_fixed_injections_per_bus() {
        // Two lines leave bus 1 for bus 2; the out of service one is left
        // out. The from end withdraws pf and injects qf, the to end injects
        // pt and qt.
        let mut net = agg_net();
        let mut line = Hvdc::new(BusId(1), BusId(2));
        line.pf = 100.0;
        line.pt = 97.0;
        line.qf = -40.0;
        line.qt = -35.0;
        let mut second = line.clone();
        second.pf = 20.0;
        second.pt = 19.0;
        second.qf = 0.0;
        second.qt = 0.0;
        let mut off = line.clone();
        off.in_service = false;
        net.hvdc_mut().extend([line, second, off]);
        let view = IndexedNetwork::new(&net);
        let (i, j) = (
            view.bus_index(BusId(1)).unwrap(),
            view.bus_index(BusId(2)).unwrap(),
        );
        assert!((view.p_hvdc()[i] + 120.0).abs() < 1e-12);
        assert!((view.p_hvdc()[j] - 116.0).abs() < 1e-12);
        assert!((view.q_hvdc()[i] + 40.0).abs() < 1e-12);
        assert!((view.q_hvdc()[j] + 35.0).abs() < 1e-12);
        assert_eq!(view.hvdc_injections().n_injecting(), 2);
        assert_eq!(view.hvdc_injections().out_of_service, vec![2]);
        // Loads and shunts are untouched by the HVDC fold.
        assert_aggregates(&view);
    }
}
