//! Map a parsed [`AuxFile`] to the typed [`BalancedNetwork`], and write a `BalancedNetwork`
//! back out as aux text.
//!
//! Only the power flow core object types (Bus, Load, Shunt, Gen, Branch) feed
//! the typed model; every other `DATA` section stays reachable through the
//! generic layer (see [`super::aux`]) and survives the same format round trip
//! via the retained source.

use std::collections::{BTreeMap, HashMap};
use std::fmt::Write as _;

use super::auxiliary::{AuxFile, AuxObject, parse_aux};
use crate::diagnostics::codes::EMIT_POWERWORLD as F;
use crate::diagnostics::{Diagnostics, codes};
use crate::format::{TextEmission, sanitize_quoted, warn_extra_branch_rating_sets};
use crate::network::{
    BalancedNetwork, BalancedNetworkTables, Branch, Bus, BusId, BusType, Extras, GenCost,
    Generator, GeneratorEnergySource, Load, LoadVoltageModel, Shunt, SourceFormat,
};
use crate::{Error, Result};

const FMT: &str = "PowerWorld .aux";

/// The double quote would close a PowerWorld quoted value early on re-read (the
/// tokenizer toggles on `"` with no un-escaping), shifting every later column.
const NAME_FORBIDDEN: &[char] = &['"'];

/// Branch identity extras keys, shared with the `.pwb` reader. They double as
/// the aux field names (extras keep PowerWorld fields verbatim), so every
/// PowerWorld reader produces the same extras.
pub(super) const LINE_CIRCUIT: &str = "LineCircuit";
pub(super) const BRANCH_DEVICE_TYPE: &str = "BranchDeviceType";
/// The `Gen` fields a vendored PowerWorld export states a generator's fuel
/// input-output curve and fuel price in.
const GEN_COST_MODEL: &str = "GenCostModel";
const GEN_FUEL_COST: &str = "GenFuelCost";
const GEN_FIXED_COST: &str = "GenFixedCost";
const GEN_IO_B: &str = "GenIOB";
const GEN_IO_C: &str = "GenIOC";
const GEN_IO_D: &str = "GenIOD";
/// Coefficients a cubic input-output curve holds: the constant plus three
/// powers of MW.
const GEN_IO_COEFFICIENTS: usize = 4;
/// The `Gen` field naming the bus whose voltage the machine regulates, in
/// the field name vocabulary (`GenRegNum`, which the writer states) and the
/// concise one (`RegBusNum`).
const GEN_REG_NUM: &[&str] = &["GenRegNum", "RegBusNum"];
/// Simulator's default zero impedance branch threshold, per unit. It
/// regulates the voltage of buses joined by a branch whose resistance and
/// reactance are at or below it as one group, overriding all but one
/// generator set point; MATPOWER regulates each bus on its own.
const ZBR_THRESHOLD_DEFAULT: f64 = 0.0002;
/// The lowest `ZBRThreshold` Simulator 24 accepts; it clamps a lower value.
const ZBR_THRESHOLD_FLOOR: f64 = 0.000_05;

// ---- Reader -----------------------------------------------------------------

/// Owned-source entry used by the format hub: parse by borrowing `source`, then
/// move the buffer into the retained source (no copy). `name_hint` (e.g. a file
/// stem) names the network when the `.aux` carries no export marker.
#[expect(clippy::too_many_lines)]
pub(in crate::format) fn parse_powerworld_source(
    source: &str,
    name_hint: Option<&str>,
    warnings: &mut Diagnostics,
) -> Result<BalancedNetwork> {
    let content: &str = source;
    // Simulator keeps the system base as the SBase solution option. The writer
    // states it in a `Sim_Solution_Options` block, read below, and in the
    // `// baseMVA` marker that PowerIO 0.12.0 and earlier wrote alone. A case
    // export usually states neither, so the default is 100 MVA (the de-facto
    // standard). Reading a real base from PowerWorld's project files is tracked
    // separately; defaulting here is deliberate, not a silent guess — erroring
    // would reject every base-less third-party `.aux`.
    let mut base_mva = 100.0;
    let mut name = name_hint.unwrap_or("case").to_string();
    for line in content.lines() {
        let t = line.trim();
        if let Some(rest) = t.strip_prefix("// baseMVA ") {
            if let Ok(v) = rest.trim().parse::<f64>() {
                base_mva = v;
            }
        } else if let Some((_, n)) = t.split_once("powerio export: ") {
            name = n.trim().to_string();
        }
    }

    let aux = parse_aux(content)?;
    if aux.data().next().is_none() {
        return Err(Error::FormatRead {
            format: FMT,
            message: "no DATA blocks found".into(),
        });
    }

    // A complete case export spreads one object type over several DATA
    // sections, each declaring a different field group for the same objects
    // (Simulator 19 era exports write Bus twice, Gen three times, and put the
    // transformer regulation fields in a separate `Transformer` object).
    // Merge sections by the type's key fields before mapping; a later section
    // updates the fields it declares, exactly like loading the aux into
    // Simulator would.
    let mut merged_buses = Merge::new(&[&["BusNum", "Number"]]);
    let mut merged_loads = Merge::new(&[&["BusNum", "BusName_NomVolt"], &["LoadID", "ID"]]);
    let mut merged_shunts = Merge::new(&[&["BusNum", "BusName_NomVolt"], &["ShuntID", "ID"]]);
    let mut merged_gens = Merge::new(&[&["BusNum", "BusName_NomVolt"], &["GenID", "ID"]]);
    let mut merged_branches = Merge::new(&[
        &["BusNum", "BusNumFrom", "BusName_NomVolt"],
        &["BusNum:1", "BusNumTo", "BusName_NomVolt:1"],
        &[LINE_CIRCUIT, "Circuit"],
    ]);
    let mut unmodeled: BTreeMap<&str, usize> = BTreeMap::new();
    for blk in aux.data() {
        // Simulator resolves object names case insensitively, and real
        // exports use that: the UIUC 150 bus case spells every section
        // `BUS`/`GEN`/`LOAD`. An exact match read such a file as a case with
        // no buses.
        match blk.object_type.to_ascii_lowercase().as_str() {
            "bus" => merged_buses.absorb(
                blk,
                blk.field_index("BusNum").is_some() || blk.field_index("Number").is_some(),
            ),
            "load" => merged_loads.absorb(blk, true),
            "shunt" => merged_shunts.absorb(blk, true),
            "gen" => merged_gens.absorb(blk, true),
            "branch" => merged_branches.absorb(blk, true),
            // Transformer sections augment existing branches with regulation
            // fields; a transformer with no Branch record carries no impedance
            // and cannot stand alone, so unmatched rows are not created.
            "transformer" => merged_branches.absorb(blk, false),
            // The system base, where the writer states it. A zero impedance
            // threshold at Simulator's floor states what the typed model
            // assumes, every branch an impedance, so it is modeled too. Any
            // other option, or threshold, is not modeled and warns like an
            // unmodeled block.
            "sim_solution_options" => {
                if let Some(at) = blk.field_index("SBase") {
                    for row in &blk.rows {
                        if let Some(v) = read_sbase(row.values.get(at).map(AsRef::as_ref))? {
                            base_mva = v;
                        }
                    }
                }
                let modeled = |field: &str, at: usize| {
                    field.eq_ignore_ascii_case("SBase")
                        || (field.eq_ignore_ascii_case("ZBRThreshold")
                            && blk.rows.iter().all(|row| {
                                row.values
                                    .get(at)
                                    .and_then(|v| v.trim().parse::<f64>().ok())
                                    .is_some_and(|v| v <= ZBR_THRESHOLD_FLOOR)
                            }))
                };
                if !blk.rows.is_empty()
                    && blk.fields.iter().enumerate().any(|(at, f)| !modeled(f, at))
                {
                    *unmodeled.entry(&blk.object_type).or_default() += blk.rows.len();
                }
            }
            _ => {
                if !blk.rows.is_empty() {
                    *unmodeled.entry(&blk.object_type).or_default() += blk.rows.len();
                }
            }
        }
    }
    for (object, rows) in unmodeled {
        warnings.push(
            &codes::READ_POWERWORLD_RETAINED_SOURCE_ONLY,
            format!(
                "PowerWorld .aux DATA {object} has {rows} row(s) not modeled in BalancedNetwork; \
                 retained only in source text for same-format writeback"
            ),
        );
    }

    let mut buses = Vec::new();
    let mut bus_labels = HashMap::new();
    for r in merged_buses.rows() {
        let bus = read_bus(r)?;
        if let Some(label) = first(r, &["BusName_NomVolt"]) {
            bus_labels.insert(label, bus.id);
        }
        buses.push(bus);
    }
    let mut loads = Vec::new();
    for r in merged_loads.rows() {
        loads.push(read_load(r, &bus_labels)?);
    }
    let mut shunts = Vec::new();
    for r in merged_shunts.rows() {
        shunts.push(read_shunt(r, &bus_labels)?);
    }
    // An id equal to its per bus position restates what the writer's
    // allocator re-derives; the binary reader applies the same rule.
    super::drop_positional_ids(&mut loads, &["LoadID", "ID"], |l| (l.bus, &mut l.extras));
    super::drop_positional_ids(&mut shunts, &["ShuntID", "ID"], |s| (s.bus, &mut s.extras));
    let mut generators = Vec::new();
    for r in merged_gens.rows() {
        generators.push(read_gen(r, &bus_labels)?);
    }
    drop_unknown_regulated_buses(&buses, &mut generators, warnings);
    let mut branches = Vec::new();
    let mut parallel: HashMap<(BusId, BusId), u32> = HashMap::new();
    for r in merged_branches.rows() {
        branches.push(read_branch(r, &bus_labels, &mut parallel)?);
    }
    derive_bus_kinds(&mut buses, &generators);

    let net = BalancedNetwork::from_tables(BalancedNetworkTables {
        name,
        base_mva,
        base_frequency: crate::network::DEFAULT_BASE_FREQUENCY,
        geo: super::super::geographic_meta(&buses),
        case_metadata: crate::network::CaseMetadata::default(),
        ac_dc_equivalent: None,
        detailed_connectivity: None,
        generated_uids: std::sync::Arc::default(),
        buses: buses.into(),
        loads: loads.into(),
        shunts: shunts.into(),
        static_var_compensators: Vec::new().into(),
        branches: branches.into(),
        switches: Vec::new().into(),
        generators: generators.into(),
        storage: Vec::new().into(),
        hvdc: Vec::new().into(),
        transformers_3w: Vec::new().into(),
        areas: Vec::new().into(),
        solver: None,
        source_format: SourceFormat::PowerWorld,
    });
    net.check_references(FMT)?;
    Ok(net)
}

/// Parse the auxiliary sections of a PowerWorld-sourced [`BalancedNetwork`]'s retained
/// source. The typed model carries the power flow core; everything else in the
/// original file (contingencies, limit sets, substations, ...) is reachable
/// here.
///
/// Returns `None` when the network was not read from a `.aux` source.
///
/// # Errors
/// As [`parse_aux`], on retained source text that no longer parses.
pub fn aux_sections(source_text: &str) -> Result<AuxFile<'_>> {
    parse_aux(source_text)
}

type Row<'a> = HashMap<&'a str, &'a str>;

/// Merges the rows of one object type across its DATA sections, keyed by the
/// type's key fields. Insertion order is kept, so the first section fixes the
/// element order and later sections update fields in place.
#[derive(PartialEq, Eq, Hash)]
enum MergeKey<'a> {
    Fields(Vec<&'a str>),
    /// A section with none of the type's key columns identifies its rows by
    /// position (our own writer's output identifies devices by order).
    Ordinal(usize),
}

struct Merge<'a> {
    /// Key columns as alias groups: each group lists the same key under its
    /// naming generations (`BusNum`/`Number`, `LineCircuit`/`Circuit`, ...);
    /// a section keys on whichever name it declares.
    key_fields: &'static [&'static [&'static str]],
    index: HashMap<MergeKey<'a>, usize>,
    merged: Vec<Row<'a>>,
}

impl<'a> Merge<'a> {
    fn new(key_fields: &'static [&'static [&'static str]]) -> Self {
        Merge {
            key_fields,
            index: HashMap::new(),
            merged: Vec::new(),
        }
    }

    /// Fold a DATA section in. With `create`, rows whose key is unseen become
    /// new elements; otherwise they are dropped (augmentation only sections,
    /// like `Transformer`).
    fn absorb(&mut self, blk: &'a AuxObject, create: bool) {
        let positions: Vec<Vec<usize>> = self
            .key_fields
            .iter()
            .map(|group| group.iter().filter_map(|k| blk.field_index(k)).collect())
            .collect();
        let keyless = positions.iter().all(Vec::is_empty);
        for (at, row) in blk.rows.iter().enumerate() {
            let key = if keyless {
                MergeKey::Ordinal(at)
            } else {
                MergeKey::Fields(
                    positions
                        .iter()
                        .map(|aliases| {
                            aliases
                                .iter()
                                .filter_map(|i| row.values.get(*i).map(|v| v.as_ref().trim()))
                                .find(|v| !v.is_empty())
                                .unwrap_or("")
                        })
                        .collect(),
                )
            };
            let slot = match self.index.get(&key) {
                Some(&i) => i,
                None if create => {
                    self.index.insert(key, self.merged.len());
                    self.merged.push(HashMap::with_capacity(blk.fields.len()));
                    self.merged.len() - 1
                }
                None => continue,
            };
            let entry = &mut self.merged[slot];
            for (f, v) in blk.fields.iter().zip(&row.values) {
                entry.insert(f.as_str(), v.as_ref());
            }
        }
    }

    fn rows(&self) -> impl Iterator<Item = &Row<'a>> {
        self.merged.iter()
    }
}

fn bad_field(key: &str, tok: &str) -> Error {
    Error::FormatRead {
        format: FMT,
        message: format!("field {key} {tok:?} is not a number"),
    }
}

/// Field `key` as f64, defaulting to 0.0 when absent. Present but unparseable is
/// a hard error: a malformed number must not silently become a plausible default
/// and corrupt the matrices downstream.
fn f(r: &Row, key: &str) -> Result<f64> {
    f_or(r, key, 0.0)
}
/// Field `key` as f64, absent → `default`, present-but-unparseable → error.
fn f_or(r: &Row, key: &str, default: f64) -> Result<f64> {
    match r.get(key).copied() {
        None | Some("") => Ok(default),
        Some(s) => s.trim().parse().map_err(|_| bad_field(key, s)),
    }
}
/// Field `key` as a bus id (parsed as f64 then truncated). Absent → 0;
/// present-but-unparseable → error.
fn uid(r: &Row, key: &str) -> Result<usize> {
    match r.get(key).copied() {
        None | Some("") => Ok(0),
        Some(s) => bus_id_from_field(key, s.trim()),
    }
}

/// A bus id string validated the way [`uid`] validates every bus reference:
/// parse through f64 (some exports print ids with a decimal point) but reject
/// anything a float to integer cast would silently bend — NaN and negatives
/// would saturate to 0 and rewire the network, huge values to usize::MAX, and
/// fractions would truncate.
#[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
fn bus_id_from_field(key: &str, s: &str) -> Result<usize> {
    match s.parse::<f64>() {
        Ok(v) if v.is_finite() && v.fract() == 0.0 && (0.0..=4_294_967_295.0).contains(&v) => {
            Ok(v as usize)
        }
        // A fractional, non-finite, or out-of-range value is a number, so
        // `bad_field`'s "is not a number" would misdescribe it: name the bus
        // id constraint instead.
        Ok(_) => Err(Error::FormatRead {
            format: FMT,
            message: format!(
                "field {key} {s:?} is not a valid bus id \
                 (a whole number in 0..=4294967295)"
            ),
        }),
        Err(_) => Err(bad_field(key, s)),
    }
}
fn on(r: &Row, key: &str) -> Result<bool> {
    // A closed vocabulary: an unrecognized status token must not silently
    // mean energized (the same rule applies to numbers in f_or). Absent
    // or empty keeps the documented in service default.
    match r.get(key).copied().map(str::trim) {
        None | Some("") => Ok(true),
        Some(tok) if tok.eq_ignore_ascii_case("Closed") || tok == "1" => Ok(true),
        Some(tok) if tok.eq_ignore_ascii_case("Open") || tok == "0" => Ok(false),
        Some(tok) => Err(bad_field(key, tok)),
    }
}
/// [`on`] over the first present field among `keys` (naming generations).
fn on_alias(r: &Row, keys: &[&str]) -> Result<bool> {
    match keys.iter().find(|k| r.contains_key(*k)) {
        Some(k) => on(r, k),
        None => Ok(true),
    }
}
/// [`uid`] over the first present, non-empty field among `keys`.
fn uid_alias(r: &Row, keys: &[&str]) -> Result<usize> {
    match keys
        .iter()
        .find(|k| matches!(r.get(*k), Some(v) if !v.trim().is_empty()))
    {
        Some(k) => uid(r, k),
        None => Ok(0),
    }
}

fn bus_ref(
    r: &Row,
    num_keys: &[&str],
    label_keys: &[&str],
    bus_labels: &HashMap<&str, BusId>,
) -> Result<BusId> {
    let id = uid_alias(r, num_keys)?;
    if id != 0 {
        return Ok(BusId(id));
    }
    if let Some(label) = first(r, label_keys) {
        return bus_labels
            .get(label)
            .copied()
            .ok_or_else(|| Error::FormatRead {
                format: FMT,
                message: format!("unknown BusName_NomVolt label {label:?}"),
            });
    }
    Err(Error::FormatRead {
        format: FMT,
        message: format!(
            "row missing a bus key (expected one of {} or {})",
            num_keys.join("/"),
            label_keys.join("/")
        ),
    })
}

/// One `SBase` value: blank is unstated, and anything else must be a positive
/// finite MVA, since every per unit impedance in the case is on it.
fn read_sbase(value: Option<&str>) -> Result<Option<f64>> {
    let Some(text) = value.map(str::trim).filter(|v| !v.is_empty()) else {
        return Ok(None);
    };
    match text.parse::<f64>() {
        Ok(v) if v.is_finite() && v > 0.0 => Ok(Some(v)),
        _ => Err(Error::FormatRead {
            format: FMT,
            message: format!("Sim_Solution_Options SBase {text:?} is not a positive MVA base"),
        }),
    }
}

/// First present, non-empty field among `keys`, trimmed.
fn first<'a>(r: &Row<'a>, keys: &[&str]) -> Option<&'a str> {
    keys.iter()
        .find_map(|k| r.get(k).copied())
        .map(str::trim)
        .filter(|v| !v.is_empty())
}

/// First present, non-empty field among `keys` as f64; absent → `default`.
fn f_alias(r: &Row, keys: &[&str], default: f64) -> Result<f64> {
    match keys
        .iter()
        .find(|k| matches!(r.get(*k), Some(v) if !v.trim().is_empty()))
    {
        Some(k) => f_or(r, k, default),
        None => Ok(default),
    }
}

/// Copy `keys` into `extras` verbatim (trimmed of the padding PowerWorld pads
/// quoted values with), skipping absent or empty fields. The PowerWorld field
/// name is the extras key, so the provenance is self describing and the writer
/// can put the value back in the same field.
fn keep_extras(r: &Row, keys: &[&str], extras: &mut Extras) {
    for k in keys {
        if let Some(v) = r.get(k) {
            let v = v.trim();
            if !v.is_empty() {
                extras.insert((*k).to_string(), serde_json::Value::String(v.to_string()));
            }
        }
    }
}

/// `BusCat` (our writer's vocabulary) when present; real exports carry
/// `BusSlack` instead and the PV/PQ split is derived from the generators in
/// [`derive_bus_kinds`].
fn bus_kind(r: &Row) -> BusType {
    match r.get("BusCat").copied().map(str::trim) {
        Some("PV") => BusType::Pv,
        Some("Slack") => BusType::Ref,
        Some("Disconnected") => BusType::Isolated,
        _ => {
            if first(r, &["BusSlack", "Slack"]).is_some_and(|v| v.eq_ignore_ascii_case("YES")) {
                BusType::Ref
            } else {
                BusType::Pq
            }
        }
    }
}

/// A regulated bus the case does not declare is a dangling pointer, not a
/// reason to reject the case: the machine reads as regulating its own bus
/// and the drop is reported (the PSS/E reader treats a missing `IREG` bus
/// the same way).
fn drop_unknown_regulated_buses(
    buses: &[Bus],
    generators: &mut [Generator],
    warnings: &mut Diagnostics,
) {
    if !generators.iter().any(|g| g.regulated_bus.is_some()) {
        return;
    }
    let known: std::collections::HashSet<BusId> = buses.iter().map(|b| b.id).collect();
    for (index, g) in generators.iter_mut().enumerate() {
        let Some(regulated) = g.regulated_bus.filter(|b| !known.contains(b)) else {
            continue;
        };
        warnings.push(
            &codes::READ_POWERWORLD_REFERENCE_DROPPED,
            format!(
                "PowerWorld .aux Gen record {} at bus {}: GenRegNum names bus {regulated}, \
                 which the case does not declare. The voltage target defaults to its terminal bus",
                index + 1,
                g.bus
            ),
        );
        g.regulated_bus = None;
    }
}

/// PowerWorld stores no PV/PQ bus type; it follows from the machines. A bus
/// with an in-service generator on AVR is PV unless it is the slack.
/// Only buses left at the PQ default are promoted, so an explicit `BusCat`
/// from our own writer is never overridden.
pub(super) fn derive_bus_kinds(buses: &mut [Bus], generators: &[Generator]) {
    use std::collections::HashSet;
    let gen_buses: HashSet<BusId> = generators
        .iter()
        .filter(|g| g.in_service && g.voltage_regulation_on)
        .map(|g| g.bus)
        .collect();
    for b in buses {
        if b.kind == BusType::Pq && gen_buses.contains(&b.id) {
            b.kind = BusType::Pv;
        }
    }
}

fn read_bus(r: &Row) -> Result<Bus> {
    // The bus's own identity goes through the same validation as every bus
    // reference (`uid`): a fractional or out-of-range id is a read error, not
    // a silently truncated or saturated id. Report whichever key carried the
    // value so an error names the column the file actually used.
    let (id_key, id_field) = ["BusNum", "Number"]
        .into_iter()
        .find_map(|k| first(r, &[k]).map(|v| (k, v)))
        .ok_or_else(|| Error::FormatRead {
            format: FMT,
            message: "Bus block row missing a numeric BusNum/Number".into(),
        })?;
    let id = bus_id_from_field(id_key, id_field)?;
    let name = first(r, &["BusName", "Name"]).and_then(|v| super::bus_name(v, BusId(id)));
    let mut extras = Extras::new();
    // `SubNum` stays in extras: it is identity rather than geometry, and the
    // substation join reads it back.
    let promoted = bus_location(r);
    let location = promoted.map(|(location, _)| location);
    keep_extras(
        r,
        &["SubNum", "SubNumber", "OwnerNum", "OwnerNumber", "BANumber"],
        &mut extras,
    );
    // Only the pair that promoted leaves extras. A complete case export
    // carries both pairs, and the one the location did not come from is
    // unmodeled data like any other column.
    let used = promoted.map_or([""; 2], |(_, pair)| pair);
    for key in ["Latitude:1", "Longitude:1", "Latitude", "Longitude"] {
        if !used.contains(&key) {
            keep_extras(r, &[key], &mut extras);
        }
    }
    Ok(Bus {
        id: BusId(id),
        kind: bus_kind(r),
        vm: f_alias(r, &["BusPUVolt", "Vpu"], 1.0)?,
        va: f_alias(r, &["BusAngle", "Vangle"], 0.0)?,
        base_kv: f_alias(r, &["BusNomVolt", "NomkV"], 0.0)?,
        // Real exports carry per rating set voltage limits; set 1 (set A in
        // the 2022 vocabulary) is the default set, and what the writer states.
        // BusVMax/BusVMin, which PowerIO 0.12.0 and earlier wrote, are the
        // fallback aliases.
        vmax: f_alias(r, &["BusVoltLimHigh:1", "LimitHighA", "BusVMax"], 1.1)?,
        vmin: f_alias(r, &["BusVoltLimLow:1", "LimitLowA", "BusVMin"], 0.9)?,
        evhi: None,
        evlo: None,
        area: uid_alias(r, &["AreaNum", "AreaNumber"])?,
        zone: uid_alias(r, &["ZoneNum", "ZoneNumber"])?,
        name,
        uid: None,
        location,
        extras,
    })
}

/// The promoted geographic location and the column pair it came from: the
/// substation `Latitude:1`/`Longitude:1` pair, else the bus's own bare
/// `Latitude`/`Longitude` pair (older complete case exports). A pair promotes
/// only when both of its own columns parse finite, so a half filled pair never
/// pairs a latitude with the other pair's longitude.
fn bus_location(r: &Row) -> Option<(crate::geo::Location, [&'static str; 2])> {
    for pair in [["Latitude:1", "Longitude:1"], ["Latitude", "Longitude"]] {
        let (Some(lat), Some(lon)) = (
            first(r, &pair[..1]).and_then(|v| v.parse::<f64>().ok()),
            first(r, &pair[1..]).and_then(|v| v.parse::<f64>().ok()),
        ) else {
            continue;
        };
        if lat.is_finite() && lon.is_finite() {
            return Some((
                crate::geo::Location {
                    x: lon,
                    y: lat,
                    kind: None,
                },
                pair,
            ));
        }
    }
    None
}

fn read_load(r: &Row, bus_labels: &HashMap<&str, BusId>) -> Result<Load> {
    // Complete case exports write ZIP components (constant power S, constant
    // current I, constant impedance Z, each MW/MVAr at nominal voltage), and
    // the writer states the S pair. The LoadMW/LoadMVR total pair is the form
    // PowerIO 0.12.0 and earlier wrote. The typed model
    // carries the total at nominal voltage; nonzero I/Z components are kept in
    // extras so nothing about the voltage dependence is lost.
    let (p, q);
    let mut extras = Extras::new();
    if r.contains_key("LoadMW") || r.contains_key("LoadMVR") {
        p = f(r, "LoadMW")?;
        q = f(r, "LoadMVR")?;
    } else {
        let smw = f_alias(r, &["LoadSMW", "SMW"], 0.0)?;
        let imw = f_alias(r, &["LoadIMW", "IMW"], 0.0)?;
        let zmw = f_alias(r, &["LoadZMW", "ZMW"], 0.0)?;
        let smvr = f_alias(r, &["LoadSMVR", "SMvar"], 0.0)?;
        let imvr = f_alias(r, &["LoadIMVR", "IMvar"], 0.0)?;
        let zmvr = f_alias(r, &["LoadZMVR", "ZMvar"], 0.0)?;
        p = smw + imw + zmw;
        q = smvr + imvr + zmvr;
        if imw != 0.0 || zmw != 0.0 || imvr != 0.0 || zmvr != 0.0 {
            keep_extras(
                r,
                &[
                    "LoadSMW", "LoadSMVR", "LoadIMW", "LoadIMVR", "LoadZMW", "LoadZMVR",
                ],
                &mut extras,
            );
        }
    }
    keep_extras(r, &["LoadID", "ID"], &mut extras);
    Ok(Load {
        bus: bus_ref(r, &["BusNum"], &["BusName_NomVolt"], bus_labels)?,
        p,
        q,
        voltage_model: None,
        in_service: on_alias(r, &["LoadStatus", "Status"])?,
        uid: None,
        extras,
    })
}

fn read_shunt(r: &Row, bus_labels: &HashMap<&str, BusId>) -> Result<Shunt> {
    let mut extras = Extras::new();
    keep_extras(r, &["ShuntID", "ID", "SSCMode", "ShuntMode"], &mut extras);
    // Fixed is the control mode the writer states for every shunt, so it
    // restates nothing; any other mode is kept, and a writer that cannot state
    // it reports the loss.
    for key in ["SSCMode", "ShuntMode"] {
        if extras
            .get(key)
            .and_then(serde_json::Value::as_str)
            .is_some_and(|v| v.trim() == "Fixed")
        {
            extras.remove(key);
        }
    }
    Ok(Shunt {
        bus: bus_ref(r, &["BusNum"], &["BusName_NomVolt"], bus_labels)?,
        // Switched shunt nominal MW/MVAr in real exports (MWNom/MvarNom in
        // the 2022 vocabulary); ShuntMW/ShuntMVR from PowerIO 0.12.0 and
        // earlier.
        g: f_alias(r, &["ShuntMW", "SSNMW", "MWNom"], 0.0)?,
        b: f_alias(r, &["ShuntMVR", "SSNMVR", "MvarNom"], 0.0)?,
        in_service: on_alias(r, &["ShuntStatus", "SSStatus", "Status"])?,
        section_count: None,
        control: None,
        uid: None,
        extras,
    })
}

// `Generator` has no extras map (a deliberate parse-performance decision; see
// the GenCaps doc). GenID and additional controls such as GenRMPCT stay
// reachable through the generic layer and survive via the retained source.
fn read_gen(r: &Row, bus_labels: &HashMap<&str, BusId>) -> Result<Generator> {
    let bus = bus_ref(r, &["BusNum"], &["BusName_NomVolt"], bus_labels)?;
    // The regulated bus equals the terminal bus unless the machine regulates
    // a remote bus, and the model states only the remote case. Absent, empty,
    // and zero (no PowerWorld bus is numbered zero) regulate the terminal bus.
    let regulated = uid_alias(r, GEN_REG_NUM)?;
    // The configured target survives even with automatic regulation off.
    // Missing AVR fields retain the balanced generator's enabled default.
    let voltage_regulation_on = match first(r, &["GenAVRAble", "AVRAble"]) {
        None => true,
        Some(value) if value.eq_ignore_ascii_case("YES") || value == "1" => true,
        Some(value) if value.eq_ignore_ascii_case("NO") || value == "0" => false,
        Some(value) => {
            return Err(Error::FormatRead {
                format: FMT,
                message: format!("invalid GenAVRAble value {value:?}, expected YES or NO"),
            });
        }
    };
    Ok(Generator {
        bus,
        energy_source: GeneratorEnergySource::default(),
        // GenMW is the solved output; complete case exports write the
        // dispatch setpoint instead.
        pg: f_alias(r, &["GenMW", "GenMWSetPoint", "MWSetPoint"], 0.0)?,
        qg: f_alias(r, &["GenMVR", "GenMvrSetPoint", "MvarSetPoint"], 0.0)?,
        pmax: f_alias(r, &["GenMWMax", "MWMax"], 0.0)?,
        pmin: f_alias(r, &["GenMWMin", "MWMin"], 0.0)?,
        qmax: f_alias(r, &["GenMVRMax", "MvarMax"], 0.0)?,
        qmin: f_alias(r, &["GenMVRMin", "MvarMin"], 0.0)?,
        vg: f_alias(r, &["GenVoltSet", "VoltSet"], 1.0)?,
        mbase: f_alias(r, &["GenMVABase", "MVABase"], 100.0)?,
        in_service: on_alias(r, &["GenStatus", "Status"])?,
        cost: read_gen_cost(r)?,
        caps: Default::default(),
        voltage_regulation_on,
        regulating_terminal: None,
        regulated_bus: (regulated != 0 && regulated != bus.0).then_some(BusId(regulated)),
        active_power_control: None,
        uid: None,
    })
}

/// The generator input-output curve as a polynomial cost in currency per hour.
///
/// A PowerWorld `Gen` row states the curve as a cubic in MBtu/hr
/// (`GenFixedCost` plus `GenIOB`, `GenIOC`, and `GenIOD` on the first three
/// powers of MW) together with the fuel cost per MBtu, so the product is the
/// cost curve. The four slots are read as four coefficients, highest order
/// first, which is the polynomial shape the row states.
fn read_gen_cost(r: &Row) -> Result<Option<GenCost>> {
    let Some(model) = first(r, &[GEN_COST_MODEL]) else {
        return Ok(None);
    };
    if !model.trim_matches('"').trim().eq_ignore_ascii_case("cubic") {
        return Ok(None);
    }
    let fuel = f_or(r, GEN_FUEL_COST, 1.0)?;
    let coefficients = [GEN_IO_D, GEN_IO_C, GEN_IO_B, GEN_FIXED_COST]
        .iter()
        .map(|key| f_or(r, key, 0.0).map(|value| value * fuel))
        .collect::<Result<Vec<f64>>>()?;
    if coefficients.iter().all(|value| *value == 0.0) {
        return Ok(None);
    }
    Ok(Some(GenCost::new(2, 0.0, 0.0, coefficients)))
}

fn read_branch(
    r: &Row,
    bus_labels: &HashMap<&str, BusId>,
    parallel: &mut HashMap<(BusId, BusId), u32>,
) -> Result<Branch> {
    let is_xf = first(r, &[BRANCH_DEVICE_TYPE]).is_some_and(|v| v == "Transformer");
    let from = bus_ref(
        r,
        &["BusNum", "BusNumFrom"],
        &["BusName_NomVolt"],
        bus_labels,
    )?;
    let to = bus_ref(
        r,
        &["BusNum:1", "BusNumTo"],
        &["BusName_NomVolt:1"],
        bus_labels,
    )?;
    let nth = parallel.entry(super::branch_pair(from, to)).or_insert(0);
    *nth += 1;
    let mut extras = Extras::new();
    // Branch identity beyond the bus pair: circuit ID and device type. Kept
    // verbatim (PowerWorld pads circuit IDs) so aux → aux through the typed
    // model reproduces them exactly — except when a value states exactly what
    // the writer derives on its own: the positional circuit for this bus pair,
    // or the Line/Transformer kind the tap already encodes. Exotic device
    // types (Breaker, Series Cap, ...) are always kept.
    if let Some(v) = r.get(LINE_CIRCUIT).or_else(|| r.get("Circuit")) {
        extras.insert(
            LINE_CIRCUIT.to_string(),
            serde_json::Value::String((*v).to_string()),
        );
    }
    keep_extras(r, &[BRANCH_DEVICE_TYPE, "LineLength"], &mut extras);
    // The circuit counter is per unordered bus pair, so the second parallel
    // branch's "2" is as much a positional default as the first's "1".
    // Dropped through the shared rule rather than by a filter on the insert,
    // so the aux and pwb readers cannot disagree about what a default is.
    super::drop_positional_id(&mut extras, &[LINE_CIRCUIT], *nth as usize - 1);
    // Transformer records in complete case exports carry their impedance and
    // tap under `:1` locations (values on the system base after correction);
    // line records use the bare names, and so does the writer. LineXFRatio,
    // which PowerIO 0.12.0 and earlier wrote, is a fallback.
    // 2016 era exports use the bare name here like everywhere else.
    let tap = f_alias(
        r,
        &["LineTap:1", "Tapxfbase", "LineXFRatio", "LineTap"],
        1.0,
    )?;
    let stored_tap = if is_xf { tap } else { 0.0 };
    let shift = f_alias(r, &["LinePhase", "Phase"], 0.0)?;
    // Drop the device type only when the writer would derive this exact value
    // back. It derives from `tap != 0 || shift != 0`, so a record that states
    // `Line` while stating a phase shift does not round trip: dropping it here
    // rewrites the branch as a `Transformer`. Comparing against the rule
    // rather than against the pair of names is what keeps the two in step.
    let derived = if stored_tap != 0.0 || shift != 0.0 {
        "Transformer"
    } else {
        "Line"
    };
    if extras.get(BRANCH_DEVICE_TYPE).and_then(|v| v.as_str()) == Some(derived) {
        extras.remove(BRANCH_DEVICE_TYPE);
    }
    Ok(Branch {
        name: None,
        from,
        to,
        r: f_alias(r, &["LineR", "LineR:1", "R", "Rxfbase"], 0.0)?,
        x: f_alias(r, &["LineX", "LineX:1", "X", "Xxfbase"], 0.0)?,
        b: f_alias(r, &["LineC", "LineC:1", "B", "Bxfbase"], 0.0)?,
        charging: None,
        rate_a: crate::thermal_limit::from_zero_unlimited(f_alias(
            r,
            &["LineAMVA", "LimitMVAA"],
            0.0,
        )?)?,
        rate_b: crate::thermal_limit::from_zero_unlimited(f_alias(
            r,
            &["LineAMVA:1", "LineBMVA", "LimitMVAB"],
            0.0,
        )?)?,
        rate_c: crate::thermal_limit::from_zero_unlimited(f_alias(
            r,
            &["LineAMVA:2", "LineCMVA", "LimitMVAC"],
            0.0,
        )?)?,
        rating_sets: Vec::new(),
        current_ratings: None,
        tap: stored_tap,
        shift,
        in_service: on_alias(r, &["LineStatus", "Status"])?,
        angmin: -360.0,
        angmax: 360.0,
        control: None,
        solution: None,
        uid: None,
        route: None,
        extras,
    })
}

// ---- Writer -----------------------------------------------------------------

#[must_use]
// A flat serializer: one section per PowerWorld object type; splitting it would
// add indirection without clarity.
#[expect(clippy::too_many_lines)]
pub(crate) fn write_powerworld(net: &BalancedNetwork) -> TextEmission {
    let mut warnings = Diagnostics::new();
    let mut nonfinite = false;
    let mut sanitized_names = 0usize;
    let mut n = |x: f64| -> String {
        if x.is_finite() {
            format!("{x}")
        } else {
            nonfinite = true;
            format!(
                "{}",
                if x > 0.0 {
                    1.0e10
                } else if x < 0.0 {
                    -1.0e10
                } else {
                    0.0
                }
            )
        }
    };
    let mut s = String::new();
    // A `//` comment ends at the line break, so a terminator in the name
    // would leave the rest of it uncommented as an aux DATA block.
    let _ = writeln!(
        s,
        "// PowerWorld auxiliary file — powerio export: {}",
        sanitize_quoted(net.name(), NAME_FORBIDDEN, ' ')
    );
    let _ = writeln!(s, "// baseMVA {}", net.base_mva());
    let _ = writeln!(s);

    // The field names below are the ones Simulator itself defines (its
    // GetFieldList) and its own exports write. Simulator skips a field it
    // does not define, and refuses to create an object whose required fields
    // are missing or blank, so an invented name loses the data in Simulator
    // even though PowerIO's reader would accept it.
    //
    // Branch impedances are per unit on the case's system base, which
    // Simulator keeps as SBase. Stating it before the Branch rows makes
    // Simulator read them on this network's base rather than its 100 MVA
    // default. PowerIO's reader reads it too; the `// baseMVA` comment above
    // is what PowerIO 0.12.0 and earlier read.
    //
    // Simulator also regulates buses joined by a branch at or below its zero
    // impedance threshold as one group, overriding all but one generator set
    // point. When a branch is that small, the threshold drops to Simulator's
    // floor so the case keeps each set point; a branch at or below the floor
    // is reported below.
    let near_zero = |limit: f64| {
        net.branches()
            .iter()
            .filter(|b| b.in_service && b.r.abs() <= limit && b.x.abs() <= limit)
            .count()
    };
    let lower_zbr_threshold = near_zero(ZBR_THRESHOLD_DEFAULT) > 0;
    block(
        &mut s,
        "Sim_Solution_Options",
        if lower_zbr_threshold {
            "[SBase, ZBRThreshold]"
        } else {
            "[SBase]"
        },
        |rows| {
            let mut row = n(net.base_mva());
            if lower_zbr_threshold {
                let _ = write!(row, " {}", n(ZBR_THRESHOLD_FLOOR));
            }
            rows.push(row);
        },
    );
    let below_floor = near_zero(ZBR_THRESHOLD_FLOOR);
    if below_floor > 0 {
        warnings.push(&F.value_collapsed, format!(
            "{below_floor} branch(es) at or below Simulator's lowest zero impedance threshold ({ZBR_THRESHOLD_FLOOR} pu): Simulator regulates the voltage of the buses each joins as one group, keeping one generator set point"
        ));
    }

    // The coordinate columns appear only when the case carries locations, so
    // a case without geometry writes exactly as before. A located case still
    // writes `""` for the odd bus without a point; the reader leaves those
    // unpromoted.
    let write_locations = net.buses().iter().any(|b| b.location.is_some());
    // The input-output curve columns appear only when a generator states a
    // polynomial cost; a case with no cost data writes the plain Gen row.
    let write_gen_cost = net
        .generators()
        .iter()
        .any(|g| g.cost.as_ref().is_some_and(|cost| cost.model == 2));
    // The regulated bus column appears only when a machine regulates a
    // remote bus; then every row states its regulated bus, its own terminal
    // bus included.
    let write_gen_reg = net
        .generators()
        .iter()
        .any(|g| g.regulated_bus.is_some_and(|bus| bus != g.bus));
    let mut gen_fields = String::from(
        "[BusNum, GenID, GenStatus, GenAGCAble, GenAVRAble, GenMW, GenMVR, GenMWMax, GenMWMin, GenMVRMax, GenMVRMin, GenVoltSet",
    );
    if write_gen_reg {
        let _ = write!(gen_fields, ", {}", GEN_REG_NUM[0]);
    }
    gen_fields.push_str(", GenMVABase");
    if write_gen_cost {
        let _ = write!(
            gen_fields,
            ", {GEN_COST_MODEL}, {GEN_FUEL_COST}, {GEN_FIXED_COST}, {GEN_IO_B}, {GEN_IO_C}, {GEN_IO_D}"
        );
    }
    gen_fields.push(']');
    // Simulator has no writable bus type: it derives PV and PQ from the
    // generators' AVR flags and takes the slack from BusSlack. BusCat stays
    // for PowerIO's reader, which reads the PV/PQ split from it; Simulator
    // computes that field and ignores the written value.
    block(
        &mut s,
        "Bus",
        if write_locations {
            "[BusNum, BusName, BusNomVolt, BusPUVolt, BusAngle, AreaNum, ZoneNum, BusSlack, BusVoltLim, BusVoltLimHigh:1, BusVoltLimLow:1, BusCat, Latitude:1, Longitude:1]"
        } else {
            "[BusNum, BusName, BusNomVolt, BusPUVolt, BusAngle, AreaNum, ZoneNum, BusSlack, BusVoltLim, BusVoltLimHigh:1, BusVoltLimLow:1, BusCat]"
        },
        |rows| {
            for b in net.buses() {
                let raw_name = b.name.as_deref().unwrap_or("");
                let sanitized = sanitize_quoted(raw_name, NAME_FORBIDDEN, ' ');
                if matches!(sanitized, std::borrow::Cow::Owned(_)) {
                    sanitized_names += 1;
                }
                // Simulator refuses to create a bus with a blank BusName, so
                // an unnamed bus is named by its number. The readers read a
                // name equal to the bus number back as no name.
                let name = if sanitized.trim().is_empty() {
                    std::borrow::Cow::Owned(b.id.to_string())
                } else {
                    sanitized
                };
                // BusVoltLim YES makes the bus use its own limits; with NO,
                // Simulator ignores the written limits in favor of the limit
                // group's.
                let mut row = format!(
                    "{} \"{}\" {} {} {} {} {} \"{}\" \"YES\" {} {} \"{}\"",
                    b.id,
                    name,
                    n(b.base_kv),
                    n(b.vm),
                    n(b.va),
                    b.area,
                    b.zone,
                    yes_no(b.kind == BusType::Ref),
                    n(b.vmax),
                    n(b.vmin),
                    bus_cat(b.kind)
                );
                if write_locations {
                    match b.location {
                        Some(location) => {
                            let _ = write!(row, " {} {}", n(location.y), n(location.x));
                        }
                        None => row.push_str(" \"\" \"\""),
                    }
                }
                rows.push(row);
            }
        },
    );

    // The total load is constant power: the S components are the fields
    // Simulator requires to create a load. LoadMW/LoadMVR are the totals it
    // derives from the S, I, and Z components.
    block(
        &mut s,
        "Load",
        "[BusNum, LoadID, LoadStatus, LoadSMW, LoadSMVR]",
        |rows| {
            let mut at_bus = HashMap::new();
            for l in net.loads() {
                rows.push(format!(
                    "{} \"{}\" \"{}\" {} {}",
                    l.bus,
                    id_of(&l.extras, "LoadID", position_at(&mut at_bus, l.bus)),
                    status(l.in_service),
                    n(l.p),
                    n(l.q)
                ));
            }
        },
    );

    // A PowerWorld Shunt is a switched shunt; a fixed one is control mode
    // Fixed, with its nominal MW and Mvar at 1 pu voltage.
    block(
        &mut s,
        "Shunt",
        "[BusNum, ShuntID, SSStatus, SSCMode, SSNMW, SSNMVR]",
        |rows| {
            let mut at_bus = HashMap::new();
            for sh in net.shunts() {
                rows.push(format!(
                    "{} \"{}\" \"{}\" \"Fixed\" {} {}",
                    sh.bus,
                    id_of(&sh.extras, "ShuntID", position_at(&mut at_bus, sh.bus)),
                    status(sh.in_service),
                    n(sh.g),
                    n(sh.b)
                ));
            }
        },
    );

    // Simulator requires GenAGCAble and GenAVRAble to create a generator. AVR
    // is what makes a bus PV in Simulator, so it follows the bus type: a
    // machine regulates when its regulation is on and its bus is PV or the
    // slack, and a machine on a PQ bus holds its Mvar output, as it does in a
    // MATPOWER power flow. A disconnected generator cannot control its bus,
    // but its AVR setting still describes the machine when reconnected.
    // Areas start off AGC, so the default YES does not move the dispatch.
    let bus_kinds: HashMap<BusId, BusType> = net.buses().iter().map(|b| (b.id, b.kind)).collect();
    block(&mut s, "Gen", &gen_fields, |rows| {
        let mut at_bus = HashMap::new();
        for g in net.generators() {
            let regulates = g.voltage_regulation_on
                && (!g.in_service
                    || matches!(bus_kinds.get(&g.bus), Some(BusType::Pv | BusType::Ref)));
            let mut row = format!(
                "{} \"{}\" \"{}\" \"YES\" \"{}\" {} {} {} {} {} {} {}",
                g.bus,
                position_at(&mut at_bus, g.bus) + 1,
                status(g.in_service),
                yes_no(regulates),
                n(g.pg),
                n(g.qg),
                n(g.pmax),
                n(g.pmin),
                n(g.qmax),
                n(g.qmin),
                n(g.vg),
            );
            if write_gen_reg {
                let _ = write!(row, " {}", g.regulated_bus.unwrap_or(g.bus));
            }
            let _ = write!(row, " {}", n(g.mbase));
            if write_gen_cost {
                // Highest order last in the row: the constant rides
                // GenFixedCost and the three powers of MW ride
                // GenIOB/GenIOC/GenIOD, at a unit fuel price so the
                // input-output curve is the cost curve itself.
                let mut coefficients = [0.0f64; GEN_IO_COEFFICIENTS];
                if let Some(cost) = g.cost.as_ref().filter(|cost| cost.model == 2) {
                    for (slot, value) in coefficients
                        .iter_mut()
                        .zip(cost.coeffs.iter().rev().take(GEN_IO_COEFFICIENTS))
                    {
                        *slot = *value;
                    }
                }
                let _ = write!(
                    row,
                    " \"Cubic\" 1 {} {} {} {}",
                    n(coefficients[0]),
                    n(coefficients[1]),
                    n(coefficients[2]),
                    n(coefficients[3])
                );
            }
            rows.push(row);
        }
    });

    // Simulator reads a row's fields in order, and LineTap is enterable only
    // on a transformer, so BranchDeviceType comes before it. Ratings B and C
    // are LineAMVA:1 and LineAMVA:2.
    block(
        &mut s,
        "Branch",
        "[BusNum, BusNum:1, LineCircuit, BranchDeviceType, LineStatus, LineR, LineX, LineC, LineAMVA, LineAMVA:1, LineAMVA:2, LineTap, LinePhase]",
        |rows| {
            // Parallel branches need distinct circuit IDs: the bus pair, in
            // either order, plus the circuit is the PowerWorld branch
            // identity, and Simulator merges equal identities into one
            // branch without a word. A reversed parallel counts as a
            // parallel.
            let mut parallel: HashMap<(BusId, BusId), u32> = HashMap::new();
            for br in net.branches() {
                let kind = match br.extras.get(BRANCH_DEVICE_TYPE).and_then(|v| v.as_str()) {
                    Some(v) => v,
                    None if br.is_transformer() => "Transformer",
                    None => "Line",
                };
                let nth = parallel
                    .entry(super::branch_pair(br.from, br.to))
                    .or_insert(0);
                *nth += 1;
                let fallback = nth.to_string();
                let circuit = br
                    .extras
                    .get(LINE_CIRCUIT)
                    .and_then(|v| v.as_str())
                    .unwrap_or(&fallback);
                rows.push(format!(
                    "{} {} \"{}\" \"{}\" \"{}\" {} {} {} {} {} {} {} {}",
                    br.from,
                    br.to,
                    circuit,
                    kind,
                    status(br.in_service),
                    n(br.r),
                    n(br.x),
                    n(br.calc_total_charging_b()),
                    n(crate::thermal_limit::to_zero_unlimited(br.rate_a)),
                    n(crate::thermal_limit::to_zero_unlimited(br.rate_b)),
                    n(crate::thermal_limit::to_zero_unlimited(br.rate_c)),
                    n(br.calc_effective_tap()),
                    n(br.shift)
                ));
            }
        },
    );

    // A polynomial cost rides the input-output curve columns. What the row has
    // no field for is stated per field.
    let piecewise_costs = net
        .generators()
        .iter()
        .filter(|g| g.cost.as_ref().is_some_and(|cost| cost.model != 2))
        .count();
    if piecewise_costs > 0 {
        warnings.push(&F.field_dropped, format!(
            "{piecewise_costs} piecewise generator cost curve(s) dropped: a PowerWorld .aux Gen row states its cost as a cubic input-output curve and has no breakpoint field"
        ));
    }
    let long_costs = net
        .generators()
        .iter()
        .filter(|g| {
            g.cost
                .as_ref()
                .is_some_and(|cost| cost.model == 2 && cost.coeffs.len() > GEN_IO_COEFFICIENTS)
        })
        .count();
    if long_costs > 0 {
        warnings.push(&F.value_truncated, format!(
            "{long_costs} generator cost curve(s) truncated to a cubic: a PowerWorld .aux Gen row states GenFixedCost, GenIOB, GenIOC, and GenIOD and no higher power of MW"
        ));
    }
    let commitment_costs = net
        .generators()
        .iter()
        .filter(|g| {
            g.cost
                .as_ref()
                .is_some_and(|cost| cost.startup != 0.0 || cost.shutdown != 0.0)
        })
        .count();
    if commitment_costs > 0 {
        warnings.push(&F.field_dropped, format!(
            "{commitment_costs} generator startup and shutdown cost(s) dropped: a PowerWorld .aux Gen row states a running cost curve and no commitment cost"
        ));
    }
    // A cost curve with fewer than four coefficients reads back padded with
    // leading zeros, which states the same cost at every MW but not the same
    // coefficient count.
    let padded_costs = net
        .generators()
        .iter()
        .filter(|g| {
            g.cost
                .as_ref()
                .is_some_and(|cost| cost.model == 2 && cost.coeffs.len() < GEN_IO_COEFFICIENTS)
        })
        .count();
    if padded_costs > 0 {
        warnings.push(&F.value_defaulted, format!(
            "{padded_costs} generator cost curve(s) read back as four coefficients: a PowerWorld .aux Gen row states GenFixedCost, GenIOB, GenIOC, and GenIOD and no coefficient count, so a shorter curve returns padded with leading zeros"
        ));
    }
    if !net.hvdc().is_empty() {
        warnings.push(
            &F.record_dropped,
            format!(
                "{} dcline(s) dropped: a PowerWorld DC line is a separate object family, and no vendored \
                 .aux export states its field names, so writing one would invent a vocabulary",
                net.hvdc().len()
            ),
        );
    }
    if !net.transformers_3w().is_empty() {
        warnings.push(&F.record_dropped, format!(
            "{} 3-winding transformer(s) dropped: a PowerWorld .aux Branch row states two terminals, so a three winding record needs the star bus and three branches a projection would synthesize",
            net.transformers_3w().len()
        ));
    }
    // Simulator substitutes what it cannot hold: a bus needs a positive
    // nominal voltage (it loads 0 kV at its 138 kV default) and areas and
    // zones number from 1 (it loads 0 as 1). Per unit values, and so the
    // power flow, do not depend on either.
    let unstated_kv = net.buses().iter().filter(|b| b.base_kv <= 0.0).count();
    if unstated_kv > 0 {
        warnings.push(&F.value_defaulted, format!(
            "{unstated_kv} bus(es) state no positive nominal voltage: Simulator requires one and loads these at its default (138 kV in Simulator 24)"
        ));
    }
    let unnumbered = net
        .buses()
        .iter()
        .filter(|b| b.area == 0 || b.zone == 0)
        .count();
    if unnumbered > 0 {
        warnings.push(&F.value_defaulted, format!(
            "{unnumbered} bus(es) in area or zone 0: Simulator numbers areas and zones from 1 and loads these in area or zone 1"
        ));
    }
    if net
        .buses()
        .iter()
        .any(|b| b.evhi.is_some() || b.evlo.is_some())
    {
        warnings.push(
            &F.field_dropped,
            "emergency voltage band(s) (EVHI/EVLO) dropped: a PowerWorld .aux Bus row states one BusVoltLimHigh:1/BusVoltLimLow:1 pair",
        );
    }
    if !net.storage().is_empty() {
        warnings.push(
            &F.record_dropped,
            format!(
                "{} storage unit(s) dropped: a PowerWorld energy storage object is a separate object family, \
                 and no vendored .aux export states its field names, so writing one would invent \
                 a vocabulary",
                net.storage().len()
            ),
        );
    }
    let voltage_loads = net
        .loads()
        .iter()
        .filter(|l| {
            l.voltage_model
                .as_ref()
                .is_some_and(LoadVoltageModel::has_non_matpower_fields)
        })
        .count();
    if voltage_loads > 0 {
        warnings.push(&F.field_dropped, format!(
            "{voltage_loads} voltage dependent load model(s) dropped: a PowerWorld .aux Load row states constant MW/MVR, constant current, and constant impedance components and no exponential model or model nominal voltage"
        ));
    }
    let terminal_charging = net
        .branches()
        .iter()
        .filter(|b| b.has_non_matpower_charging())
        .count();
    if terminal_charging > 0 {
        warnings.push(&F.value_collapsed, format!(
            "{terminal_charging} branch terminal admittance record(s) collapsed to total susceptance: a PowerWorld .aux Branch row states one LineC and no terminal conductance"
        ));
    }
    let current_ratings = net
        .branches()
        .iter()
        .filter(|b| b.current_ratings.is_some())
        .count();
    if current_ratings > 0 {
        warnings.push(&F.field_dropped, format!(
            "{current_ratings} branch current rating record(s) dropped: a PowerWorld .aux Branch row states its ratings in MVA through LineAMVA, LineAMVA:1, and LineAMVA:2"
        ));
    }
    warn_extra_branch_rating_sets(&F, "PowerWorld .aux", net, &mut warnings);
    // The keys this writer replays: the two device ids, the branch circuit,
    // and the device type. Anything else a reader retained — a foreign
    // format's ids, ZIP components, LineLength — is dropped, and says so
    // (#330).
    super::super::warn_dropped_extras(
        &F,
        "PowerWorld .aux",
        net,
        |key| matches!(key, "LoadID" | "ShuntID" | "BranchDeviceType") || key == LINE_CIRCUIT,
        &mut warnings,
    );
    super::super::warn_dropped_areas(&F, "PowerWorld .aux", true, net, &mut warnings);
    let branch_solutions = net
        .branches()
        .iter()
        .filter(|b| b.solution.is_some())
        .count();
    if branch_solutions > 0 {
        warnings.push(&F.field_dropped, format!(
            "{branch_solutions} branch solution value set(s) dropped: a PowerWorld .aux flow field is a case result, and no vendored .aux export states its field names, so writing one would invent a vocabulary"
        ));
    }
    if net.branches().iter().any(Branch::has_angle_limits) {
        warnings.push(
            &F.field_dropped,
            "branch angle limits (angmin/angmax) dropped: a PowerWorld .aux Branch row states no angle difference limit",
        );
    }
    if net.generators().iter().any(Generator::has_caps) {
        warnings.push(
            &F.field_dropped,
            "generator ramp/capability columns dropped: a PowerWorld .aux Gen row states no reactive capability curve point, and its ramp rate fields are named by no vendored export",
        );
    }
    if nonfinite {
        warnings.push(
            &F.not_a_number,
            "non-finite values written as ±1e10 sentinels",
        );
    }
    if sanitized_names > 0 {
        warnings.push(
            &F.value_substituted,
            format!(
                "{sanitized_names} bus name(s) contained a double quote that would corrupt a \
             PowerWorld value; replaced with spaces"
            ),
        );
    }

    TextEmission::new(s, warnings)
}

/// Device ID for the writer: the retained PowerWorld ID from `extras` when the
/// element came from an aux read, else the 1-based position among the
/// devices of its kind at its bus, from [`position_at`].
fn id_of(extras: &Extras, key: &str, position: usize) -> String {
    match extras.get(key).and_then(serde_json::Value::as_str) {
        Some(v) => v.to_string(),
        None => (position + 1).to_string(),
    }
}

/// The 0-based position of the next device at `bus`. Simulator's device IDs
/// are two characters and it truncates a longer one, so positional IDs count
/// per bus: a table position of 100 would read as 10 and collide.
fn position_at(at_bus: &mut HashMap<BusId, usize>, bus: BusId) -> usize {
    let next = at_bus.entry(bus).or_insert(0);
    let position = *next;
    *next += 1;
    position
}

fn block(s: &mut String, object: &str, fields: &str, fill: impl FnOnce(&mut Vec<String>)) {
    let mut rows = Vec::new();
    fill(&mut rows);
    let _ = writeln!(s, "DATA ({object}, {fields})");
    let _ = writeln!(s, "{{");
    for r in &rows {
        let _ = writeln!(s, "  {r}");
    }
    let _ = writeln!(s, "}}");
    let _ = writeln!(s);
}

fn status(on: bool) -> &'static str {
    if on { "Closed" } else { "Open" }
}

fn yes_no(on: bool) -> &'static str {
    if on { "YES" } else { "NO" }
}

fn bus_cat(kind: BusType) -> &'static str {
    match kind {
        BusType::Pq => "PQ",
        BusType::Pv => "PV",
        BusType::Ref => "Slack",
        BusType::Isolated => "Disconnected",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn read_bus_rejects_non_integral_and_out_of_range_ids() {
        // The bus's own identity goes through the same guard as every bus
        // reference: a fractional or oversized BusNum is a read error, not a
        // silently truncated or saturated id.
        for bad in ["5.7", "1e20", "-3", "NaN", "inf"] {
            let mut row: Row = HashMap::new();
            row.insert("BusNum", bad);
            assert!(
                read_bus(&row).is_err(),
                "BusNum={bad} should be refused, not bent to an id"
            );
        }
        let mut ok: Row = HashMap::new();
        ok.insert("BusNum", "42");
        assert_eq!(read_bus(&ok).unwrap().id, BusId(42));
    }
}
