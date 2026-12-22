//! Read and write pandapower `pandapowerNet` JSON.
//!
//! pandapower serializes each element table as a pandas split oriented
//! `DataFrame` encoded inside a JSON string. This module implements that small
//! table codec directly so the Rust core stays Python-free.

use std::collections::{BTreeMap, HashMap, HashSet};

use powerio_core::__implementation::ElementMapBuilder;
use powerio_core::RowRef;
use serde_json::{Map, Value};

use super::{
    TargetFormat, TextEmission, bus_kv, element_map, finish, jnum, set_bus_kind,
    warn_extra_branch_rating_sets, zbase,
};
use crate::diagnostics::codes::EMIT_PANDAPOWER as F;
use crate::diagnostics::{Diagnostics, codes};
use crate::network::{
    BalancedNetwork, BalancedNetworkTables, Branch, BranchCharging, Bus, BusId, BusType, Extras,
    GenCost, Generator, GeneratorEnergySource, Hvdc, Load, LoadVoltageModel, Shunt, SourceFormat,
    Storage,
};
use crate::{Error, Result};

const FMT: &str = "pandapower JSON";
const F_HZ: f64 = 50.0;
/// pandapower's marker for an unlimited line current (converter from_ppc MAX_VAL).
pub const MAX_I_KA: f64 = 99_999.0;

#[allow(clippy::too_many_lines)] // direct table-to-BalancedNetwork mapper; split helpers obscure column mapping
pub(crate) fn parse_pandapower_source(
    source: &str,
    name_hint: Option<&str>,
    warnings: &mut Diagnostics,
) -> Result<BalancedNetwork> {
    let obj = &network_object(source)?;
    // 0.12.0 read a three-phase network here, and this reader keeps doing
    // so. It names what it drops.
    if has_three_phase_tables(obj) {
        warnings.push(
            &codes::READ_PANDAPOWER_TABLE_UNSUPPORTED,
            "the network carries asymmetric_load, asymmetric_sgen or res_bus_3ph rows, so it is \
             a three-phase (runpp_3ph) network. The balanced reader drops the per-phase \
             detail. powerio_tnd::formats::pandapower reads it into a MulticonductorNetwork",
        );
    }

    // Present-but-unparseable would silently rescale the whole per unit
    // system (sn_mva) or every line charging value (f_hz), so both are errors;
    // only a genuinely absent field takes the pandapower default.
    let base_mva = match obj.get("sn_mva") {
        None => 1.0,
        Some(v) => value_f64(v)
            .filter(|b| b.is_finite() && *b > 0.0)
            .ok_or_else(|| {
                bad(format!(
                    "`sn_mva` is not a positive number (`{}`)",
                    value_repr(v)
                ))
            })?,
    };
    let f_hz = match obj.get("f_hz") {
        None => F_HZ,
        Some(v) => value_f64(v)
            .filter(|f| f.is_finite() && *f > 0.0)
            .ok_or_else(|| {
                bad(format!(
                    "`f_hz` is not a positive number (`{}`)",
                    value_repr(v)
                ))
            })?,
    };
    let name = obj
        .get("name")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .or(name_hint)
        .unwrap_or("case")
        .to_string();

    let bus_frame = read_frame(obj, "bus")?.ok_or_else(|| bad("missing `bus` table"))?;
    let mut buses = Vec::with_capacity(bus_frame.data.len());
    let mut bus_of_pp = HashMap::with_capacity(bus_frame.data.len());
    for row in bus_frame.rows() {
        let pp_idx = row.index_usize()?;
        // pandapower bus ids are the pandas index values, 0-based; BusId is
        // 1-based, so shift by one. The writer shifts back.
        let id = BusId(pp_idx + 1);
        if bus_of_pp.insert(pp_idx, id).is_some() {
            return Err(bad(format!("`bus` table: duplicate index {pp_idx}")));
        }
        buses.push(Bus {
            id,
            kind: if row.bool_or("in_service", true) {
                BusType::Pq
            } else {
                BusType::Isolated
            },
            vm: 1.0,
            va: 0.0,
            base_kv: row.req_f("vn_kv")?,
            vmax: row.f_or("max_vm_pu", 1.1),
            vmin: row.f_or("min_vm_pu", 0.9),
            evhi: None,
            evlo: None,
            area: 1,
            zone: row.usize_or("zone", 1),
            name: row.string("name"),
            uid: None,
            location: read_bus_geo(row.get("geo")),
            extras: row.extras_excluding(&[
                "name",
                "vn_kv",
                "type",
                "zone",
                "in_service",
                "geo",
                "min_vm_pu",
                "max_vm_pu",
            ]),
        });
    }
    let bus_pos: HashMap<BusId, usize> = buses.iter().enumerate().map(|(i, b)| (b.id, i)).collect();
    read_bus_results(obj, &mut buses, &bus_pos, warnings)?;

    let mut loads = Vec::new();
    if let Some(load_frame) = read_frame(obj, "load")? {
        let mut zip_rows = 0_usize;
        for row in load_frame.rows() {
            let scale = row.f_or("scaling", 1.0);
            // pandapower <= 3.1 uses the two aggregate names; >= 3.2 splits
            // them into separate P/Q columns. Check all six so a file that
            // carries only the split names still triggers the warning.
            let has_zip = row.f_or("const_z_percent", 0.0) != 0.0
                || row.f_or("const_i_percent", 0.0) != 0.0
                || row.f_or("const_z_p_percent", 0.0) != 0.0
                || row.f_or("const_i_p_percent", 0.0) != 0.0
                || row.f_or("const_z_q_percent", 0.0) != 0.0
                || row.f_or("const_i_q_percent", 0.0) != 0.0;
            if has_zip {
                zip_rows += 1;
            }
            let p = row.f_or("p_mw", 0.0) * scale;
            let q = row.f_or("q_mvar", 0.0) * scale;
            let p_z_pct = if row.get("const_z_p_percent").is_some() {
                row.f_or("const_z_p_percent", 0.0)
            } else {
                row.f_or("const_z_percent", 0.0)
            };
            let p_i_pct = if row.get("const_i_p_percent").is_some() {
                row.f_or("const_i_p_percent", 0.0)
            } else {
                row.f_or("const_i_percent", 0.0)
            };
            let q_z_pct = if row.get("const_z_q_percent").is_some() {
                row.f_or("const_z_q_percent", 0.0)
            } else {
                row.f_or("const_z_percent", 0.0)
            };
            let q_i_pct = if row.get("const_i_q_percent").is_some() {
                row.f_or("const_i_q_percent", 0.0)
            } else {
                row.f_or("const_i_percent", 0.0)
            };
            let voltage_model = has_zip.then(|| {
                let p_z = p * p_z_pct / 100.0;
                let p_i = p * p_i_pct / 100.0;
                let q_z = q * q_z_pct / 100.0;
                let q_i = q * q_i_pct / 100.0;
                LoadVoltageModel::Zip {
                    p_constant_power: p - p_z - p_i,
                    q_constant_power: q - q_z - q_i,
                    p_constant_current: p_i,
                    q_constant_current: q_i,
                    p_constant_impedance: p_z,
                    q_constant_impedance: q_z,
                    v_nom: None,
                    load_type: None,
                    scaling: Some(scale),
                }
            });
            loads.push(Load {
                bus: bus_ref("load", &row, "bus", &bus_of_pp)?,
                p,
                q,
                voltage_model,
                in_service: row.bool_or("in_service", true),
                uid: None,
                extras: row.extras_excluding(&[
                    "name",
                    "bus",
                    "p_mw",
                    "q_mvar",
                    "const_z_percent",
                    "const_i_percent",
                    "const_z_p_percent",
                    "const_i_p_percent",
                    "const_z_q_percent",
                    "const_i_q_percent",
                    "sn_mva",
                    "scaling",
                    "in_service",
                    "type",
                ]),
            });
        }
        let _ = zip_rows;
    }

    let mut shunts = Vec::new();
    if let Some(shunt_frame) = read_frame(obj, "shunt")? {
        for row in shunt_frame.rows() {
            let step = row.f_or("step", 1.0);
            let bus = bus_ref("shunt", &row, "bus", &bus_of_pp)?;
            // pandapower rates a shunt at its own vn_kv and scales the power
            // by (bus_kv / vn_kv)^2 (_calc_shunts_and_add_on_ppc); a missing
            // vn_kv means the bus voltage.
            let bus_v = bus_kv(&buses, &bus_pos, bus);
            let vn = row.f_finite("vn_kv").filter(|v| *v > 0.0).unwrap_or(bus_v);
            let v_ratio = if vn > 0.0 && bus_v > 0.0 {
                (bus_v / vn).powi(2)
            } else {
                1.0
            };
            shunts.push(Shunt {
                bus,
                g: row.f_or("p_mw", 0.0) * step * v_ratio,
                b: -row.f_or("q_mvar", 0.0) * step * v_ratio,
                in_service: row.bool_or("in_service", true),
                section_count: None,
                control: None,
                uid: None,
                extras: row.extras_excluding(&[
                    "bus",
                    "name",
                    "q_mvar",
                    "p_mw",
                    "vn_kv",
                    "step",
                    "max_step",
                    "in_service",
                ]),
            });
        }
    }

    let mut costs = read_poly_costs(obj, warnings)?;
    for (key, cost) in read_pwl_costs(obj, warnings)? {
        match costs.entry(key) {
            std::collections::btree_map::Entry::Vacant(slot) => {
                slot.insert(cost);
            }
            std::collections::btree_map::Entry::Occupied(_) => {
                warnings.push(&codes::READ_PANDAPOWER_FIELD_DROPPED, format!(
                    "`pwl_cost`: et `{:?}` element {} also states a poly_cost; the polynomial curve is kept",
                    key.0, key.1
                ));
            }
        }
    }
    // pandapower states a generator's reactive output as a power flow result,
    // not an input: `res_gen.q_mvar` (and `res_ext_grid.p_mw`/`q_mvar` for the
    // slack), index-aligned with the input tables. A solved net carries them,
    // and so does a powerio-written snapshot; an unsolved net has none and the
    // outputs read as zero, as before.
    let res_gen = read_result_powers(obj, "res_gen")?;
    let res_ext_grid = read_result_powers(obj, "res_ext_grid")?;
    let mut generators = Vec::new();
    if let Some(gen_frame) = read_frame(obj, "gen")? {
        for row in gen_frame.rows() {
            let idx = row.index_usize()?;
            let bus = bus_ref("gen", &row, "bus", &bus_of_pp)?;
            let in_service = row.bool_or("in_service", true);
            if in_service {
                let slack = row.bool_or("slack", false);
                set_bus_kind(
                    &mut buses,
                    &bus_pos,
                    bus,
                    if slack { BusType::Ref } else { BusType::Pv },
                );
            }
            generators.push(Generator {
                bus,
                energy_source: GeneratorEnergySource::default(),
                pg: row.f_or("p_mw", 0.0) * row.f_or("scaling", 1.0),
                qg: res_gen.get(&idx).map_or(0.0, |r| r.1),
                pmax: row.f_or("max_p_mw", row.f_or("p_mw", 0.0)),
                pmin: row.f_or("min_p_mw", 0.0),
                qmax: row.f_or("max_q_mvar", f64::INFINITY),
                qmin: row.f_or("min_q_mvar", f64::NEG_INFINITY),
                vg: row.f_or("vm_pu", 1.0),
                mbase: row.f_or("sn_mva", base_mva),
                in_service,
                cost: costs.get(&(CostElement::Gen, idx)).cloned(),
                caps: [None; crate::network::GEN_EXTRA_KEYS.len()],
                voltage_regulation_on: true,
                regulating_terminal: None,
                regulated_bus: None,
                active_power_control: None,
                uid: None,
            });
        }
    }
    if let Some(ext_grid_frame) = read_frame(obj, "ext_grid")? {
        for row in ext_grid_frame.rows() {
            let idx = row.index_usize()?;
            let bus = bus_ref("ext_grid", &row, "bus", &bus_of_pp)?;
            let in_service = row.bool_or("in_service", true);
            if in_service {
                set_bus_kind(&mut buses, &bus_pos, bus, BusType::Ref);
            }
            let solved = res_ext_grid.get(&idx).copied().unwrap_or((0.0, 0.0));
            generators.push(Generator {
                bus,
                energy_source: GeneratorEnergySource::default(),
                pg: solved.0,
                qg: solved.1,
                pmax: row.f_or("max_p_mw", f64::INFINITY),
                pmin: row.f_or("min_p_mw", f64::NEG_INFINITY),
                qmax: row.f_or("max_q_mvar", f64::INFINITY),
                qmin: row.f_or("min_q_mvar", f64::NEG_INFINITY),
                vg: row.f_or("vm_pu", 1.0),
                mbase: base_mva,
                in_service,
                cost: costs.get(&(CostElement::ExtGrid, idx)).cloned(),
                caps: [None; crate::network::GEN_EXTRA_KEYS.len()],
                voltage_regulation_on: true,
                regulating_terminal: None,
                regulated_bus: None,
                active_power_control: None,
                uid: None,
            });
        }
    }
    // Static generators read as PQ injections: the bus kind stays whatever the
    // gen/ext_grid tables made it.
    if let Some(sgen_frame) = read_frame(obj, "sgen")? {
        for row in sgen_frame.rows() {
            let idx = row.index_usize()?;
            let bus = bus_ref("sgen", &row, "bus", &bus_of_pp)?;
            let scale = row.f_or("scaling", 1.0);
            let p = row.f_or("p_mw", 0.0);
            generators.push(Generator {
                bus,
                energy_source: GeneratorEnergySource::default(),
                pg: p * scale,
                qg: row.f_or("q_mvar", 0.0) * scale,
                pmax: row.f_or("max_p_mw", p),
                pmin: row.f_or("min_p_mw", 0.0),
                qmax: row.f_or("max_q_mvar", f64::INFINITY),
                qmin: row.f_or("min_q_mvar", f64::NEG_INFINITY),
                vg: 1.0,
                mbase: row.f_or("sn_mva", base_mva),
                in_service: row.bool_or("in_service", true),
                cost: costs.get(&(CostElement::Sgen, idx)).cloned(),
                caps: [None; crate::network::GEN_EXTRA_KEYS.len()],
                voltage_regulation_on: false,
                regulating_terminal: None,
                regulated_bus: None,
                active_power_control: None,
                uid: None,
            });
        }
    }

    let mut branches = Vec::new();
    if let Some(line_frame) = read_frame(obj, "line")? {
        for row in line_frame.rows() {
            let from = bus_ref("line", &row, "from_bus", &bus_of_pp)?;
            let to = bus_ref("line", &row, "to_bus", &bus_of_pp)?;
            // pandapower refers line ohms and max_i_ka to the FROM bus voltage
            // (build_branch._calc_line_parameter).
            let v_from = bus_kv(&buses, &bus_pos, from);
            let zbase = zbase(v_from, base_mva);
            let par = parallel_or_one(&row);
            let max_i_ka = row.f_or("max_i_ka", 0.0);
            let b = row.f_or("c_nf_per_km", 0.0)
                * row.f_or("length_km", 1.0)
                * 1e-9
                * 2.0
                * std::f64::consts::PI
                * f_hz
                * zbase
                * par;
            let g = row.f_or("g_us_per_km", 0.0) * row.f_or("length_km", 1.0) * 1e-6 * zbase * par;
            branches.push(Branch {
                name: None,
                from,
                to,
                r: row.f_or("r_ohm_per_km", 0.0) * row.f_or("length_km", 1.0) / zbase / par,
                x: row.f_or("x_ohm_per_km", 0.0) * row.f_or("length_km", 1.0) / zbase / par,
                b,
                charging: Some(BranchCharging {
                    g_fr: g / 2.0,
                    b_fr: b / 2.0,
                    g_to: g / 2.0,
                    b_to: b / 2.0,
                }),
                rate_a: if max_i_ka >= MAX_I_KA {
                    f64::INFINITY
                } else {
                    crate::thermal_limit::scaled(
                        crate::thermal_limit::from_zero_unlimited(max_i_ka)?,
                        powerio_core::electrical::calc_wye_line_voltage(v_from) * par,
                    )?
                },
                rate_b: f64::INFINITY,
                rate_c: f64::INFINITY,
                rating_sets: Vec::new(),
                // The line states one rating: `max_i_ka`, carried as `rate_a`
                // through the file's own vn_kv (the writer inverts the same
                // conversion). A second copy in amps would restate that one
                // fact, and every downstream hop would warn about dropping the
                // restatement. Formats that state current ratings alongside
                // MVA ratings (Surge) still fill this field.
                current_ratings: None,
                tap: 0.0,
                shift: 0.0,
                in_service: row.bool_or("in_service", true),
                angmin: -360.0,
                angmax: 360.0,
                control: None,
                solution: None,
                uid: None,
                route: None,
                extras: row.extras_excluding(&[
                    "name",
                    "std_type",
                    "from_bus",
                    "to_bus",
                    "length_km",
                    "r_ohm_per_km",
                    "x_ohm_per_km",
                    "c_nf_per_km",
                    "g_us_per_km",
                    "max_i_ka",
                    "df",
                    "parallel",
                    "type",
                    "in_service",
                    "geo",
                ]),
            });
        }
    }
    if let Some(trafo_frame) = read_frame(obj, "trafo")? {
        let has_changer = trafo_frame.col("tap_changer_type").is_some();
        let mut tabular_rows = 0_usize;
        for row in trafo_frame.rows() {
            let from = bus_ref("trafo", &row, "hv_bus", &bus_of_pp)?;
            let to = bus_ref("trafo", &row, "lv_bus", &bus_of_pp)?;
            // `sn` divides the impedance below; a zero, negative, or
            // non-finite rating would put NaN/Inf straight into Branch.r/x.
            let sn = row
                .f_finite("sn_mva")
                .filter(|v| *v > 0.0)
                .unwrap_or(base_mva);
            let par = parallel_or_one(&row);
            let pfe_mw = row.f_or("pfe_kw", 0.0) * 1e-3 * par;
            let g_mag = pfe_mw / base_mva;
            let i0_mva = row.f_or("i0_percent", 0.0).abs() * sn * par / 100.0;
            let s_mag = i0_mva / base_mva;
            let b_mag = -(s_mag * s_mag - g_mag * g_mag).max(0.0).sqrt();

            // Mirror pandapower's build_branch: the tap adjusts the nominal
            // voltage of its side (_calc_tap_from_dataframe), the impedance is
            // referred through (vn_trafo_lv / vn_bus_lv)^2
            // (_calc_r_x_from_dataframe), and the ppc ratio is
            // (vn_trafo_hv / vn_bus_hv) / (vn_trafo_lv / vn_bus_lv). MATPOWER
            // carries any (tap, shift) pair, so all of it is representable.
            let v_bus_hv = bus_kv(&buses, &bus_pos, from);
            let v_bus_lv = bus_kv(&buses, &bus_pos, to);
            let vn_hv = row
                .f_finite("vn_hv_kv")
                .filter(|v| *v > 0.0)
                .unwrap_or(v_bus_hv);
            let vn_lv = row
                .f_finite("vn_lv_kv")
                .filter(|v| *v > 0.0)
                .unwrap_or(v_bus_lv);
            let tap_neutral = row.f_or("tap_neutral", 0.0);
            let diff = row.f_or("tap_pos", tap_neutral) - tap_neutral;
            let step_percent = row.f_or("tap_step_percent", 0.0);
            let step_degree = row.f_or("tap_step_degree", 0.0);
            let lv_side = row
                .string("tap_side")
                .is_some_and(|s| s.eq_ignore_ascii_case("lv"));
            // pandapower >= 3.0 applies the tap columns only when
            // tap_changer_type names a changer (a null cell means none); 2.x
            // files gate ideal phase shifters on the tap_phase_shifter bool
            // and apply ratio taps unconditionally.
            let changer = if row.bool_or("tap_dependency_table", false) {
                Changer::Tabular
            } else if has_changer {
                match row.string("tap_changer_type") {
                    Some(t)
                        if t.eq_ignore_ascii_case("ratio")
                            || t.eq_ignore_ascii_case("symmetrical") =>
                    {
                        Changer::Ratio
                    }
                    Some(t) if t.eq_ignore_ascii_case("ideal") => Changer::Ideal,
                    Some(_) => Changer::Tabular,
                    None => Changer::Inactive,
                }
            } else if row.bool_or("tap_phase_shifter", false) {
                Changer::Ideal
            } else {
                Changer::Ratio
            };
            let mut tap_factor_hv = 1.0;
            let mut tap_factor_lv = 1.0;
            let mut shift = row.f_or("shift_degree", 0.0);
            let direction = if lv_side { -1.0 } else { 1.0 };
            match changer {
                Changer::Ratio => {
                    let du = diff * step_percent / 100.0;
                    let th = step_degree.to_radians();
                    let mag = (1.0 + du * th.cos()).hypot(du * th.sin());
                    shift += (direction * du * th.sin())
                        .atan2(1.0 + du * th.cos())
                        .to_degrees();
                    if lv_side {
                        tap_factor_lv = mag;
                    } else {
                        tap_factor_hv = mag;
                    }
                }
                Changer::Ideal => {
                    // pandapower prefers the degree column when it is set.
                    shift += if step_degree == 0.0 {
                        direction * 2.0 * (diff * step_percent / 200.0).asin().to_degrees()
                    } else {
                        direction * diff * step_degree
                    };
                }
                Changer::Inactive => {}
                Changer::Tabular => tabular_rows += 1,
            }
            // The off-nominal part needs real voltages on both sides; without
            // them (a baseKV-less source) only the tap factor itself applies.
            let nominal = if vn_hv > 0.0 && vn_lv > 0.0 && v_bus_hv > 0.0 && v_bus_lv > 0.0 {
                (vn_hv / v_bus_hv) / (vn_lv / v_bus_lv)
            } else {
                1.0
            };
            let tap = nominal * tap_factor_hv / tap_factor_lv;
            let z_corr = tap_factor_lv.powi(2)
                * if vn_lv > 0.0 && v_bus_lv > 0.0 {
                    (vn_lv / v_bus_lv).powi(2)
                } else {
                    1.0
                };

            let r = row.f_or("vkr_percent", 0.0) * base_mva / (sn * 100.0) * z_corr;
            let z = row.f_or("vk_percent", 0.0).abs() * base_mva / (sn * 100.0) * z_corr;
            let x = (z * z - r * r).max(0.0).sqrt() * row.f_or("vk_percent", 0.0).signum();
            branches.push(Branch {
                name: None,
                from,
                to,
                r: r / par,
                x: x / par,
                b: b_mag,
                charging: Some(BranchCharging {
                    g_fr: g_mag,
                    b_fr: b_mag,
                    g_to: 0.0,
                    b_to: 0.0,
                }),
                rate_a: crate::thermal_limit::scaled(
                    crate::thermal_limit::from_zero_unlimited(sn)?,
                    par,
                )?,
                rate_b: f64::INFINITY,
                rate_c: f64::INFINITY,
                rating_sets: Vec::new(),
                current_ratings: None,
                tap,
                shift,
                in_service: row.bool_or("in_service", true),
                angmin: -360.0,
                angmax: 360.0,
                control: None,
                solution: None,
                uid: None,
                route: None,
                extras: row.extras_excluding(&[
                    "name",
                    "std_type",
                    "hv_bus",
                    "lv_bus",
                    "sn_mva",
                    "vn_hv_kv",
                    "vn_lv_kv",
                    "vk_percent",
                    "vkr_percent",
                    "pfe_kw",
                    "i0_percent",
                    "shift_degree",
                    "tap_side",
                    "tap_neutral",
                    "tap_step_percent",
                    "tap_step_degree",
                    "tap_pos",
                    "tap_changer_type",
                    "tap_phase_shifter",
                    "tap_dependency_table",
                    "parallel",
                    "df",
                    "in_service",
                ]),
            });
        }
        if tabular_rows > 0 {
            warnings.push(&codes::READ_PANDAPOWER_FIELD_DROPPED, format!(
                "`trafo`: {tabular_rows} row(s) have a tabular or unrecognized tap changer; those taps were ignored"
            ));
        }
    }

    let mut storage = Vec::new();
    if let Some(storage_frame) = read_frame(obj, "storage")? {
        for row in storage_frame.rows() {
            let bus = bus_ref("storage", &row, "bus", &bus_of_pp)?;
            let scale = row.f_or("scaling", 1.0);
            // Load convention: positive ps = charging. No sign flip.
            let ps = row.f_or("p_mw", 0.0) * scale;
            let qs = row.f_or("q_mvar", 0.0) * scale;
            let min_e = row.f_or("min_e_mwh", 0.0);
            let max_e = row.f_or("max_e_mwh", 0.0);
            let charge_rating = row.f_finite("max_p_mw").unwrap_or_else(|| ps.abs());
            let discharge_rating = row.f_finite("min_p_mw").map_or(ps.abs(), |v| (-v).max(0.0));
            storage.push(Storage {
                bus,
                ps,
                qs,
                energy: min_e + (max_e - min_e) * row.f_or("soc_percent", 0.0) / 100.0,
                energy_rating: max_e,
                charge_rating,
                discharge_rating,
                charge_efficiency: 1.0,
                discharge_efficiency: 1.0,
                thermal_rating: row
                    .f_finite("sn_mva")
                    .unwrap_or_else(|| charge_rating.max(discharge_rating)),
                current_rating: None,
                qmin: row.f_or("min_q_mvar", f64::NEG_INFINITY),
                qmax: row.f_or("max_q_mvar", f64::INFINITY),
                r: 0.0,
                x: 0.0,
                p_loss: 0.0,
                q_loss: 0.0,
                in_service: row.bool_or("in_service", true),
                active_power_control: None,
                uid: None,
                extras: row.extras_excluding(&[
                    "bus",
                    "p_mw",
                    "q_mvar",
                    "scaling",
                    "min_e_mwh",
                    "max_e_mwh",
                    "soc_percent",
                    "max_p_mw",
                    "min_p_mw",
                    "sn_mva",
                    "min_q_mvar",
                    "max_q_mvar",
                    "in_service",
                ]),
            });
        }
    }

    let mut hvdc = Vec::new();
    if let Some(dcline_frame) = read_frame(obj, "dcline")? {
        for row in dcline_frame.rows() {
            let from = bus_ref("dcline", &row, "from_bus", &bus_of_pp)?;
            let to = bus_ref("dcline", &row, "to_bus", &bus_of_pp)?;
            let transfer = row.f_or("p_mw", 0.0);
            let cap = row.f_or("max_p_mw", f64::INFINITY);
            let fixed = row.f_or("loss_mw", 0.0);
            let rate = row.f_or("loss_percent", 0.0) / 100.0;
            let delivered = Hvdc::calc_delivered_power(transfer.abs(), fixed, rate);
            if !delivered.is_finite() || cap < 0.0 {
                return Err(bad(
                    "dcline needs finite terminal powers and a nonnegative max_p_mw",
                ));
            }
            // _add_dcline_gens sends from the to bus also at zero transfer.
            // Keep bus order, voltage controls and Q limits at their own ends.
            let (pf, pt, pmin, pmax, loss0, loss1) = if transfer > 0.0 {
                (transfer, delivered, 0.0, cap, fixed, rate)
            } else {
                let (loss0, loss1) = reverse_loss(fixed, rate)
                    .filter(|&(c, r)| (Hvdc::calc_delivered_power(-delivered, c, r) - transfer).abs() <= 1e-9)
                    .unwrap_or_else(|| {
                    warnings.push(&codes::READ_PANDAPOWER_FIELD_DROPPED,
                        "reverse dcline loss law cannot be inverted. The equivalent keeps only the stated terminal powers and their fixed loss");
                    (-delivered - transfer, 0.0)
                });
                (-delivered, transfer, -cap, 0.0, loss0, loss1)
            };
            if !loss0.is_finite() {
                return Err(bad("dcline losses exceed the supported numeric range"));
            }
            hvdc.push(Hvdc {
                from,
                to,
                in_service: row.bool_or("in_service", true),
                pf,
                pt,
                qf: 0.0,
                qt: 0.0,
                vf: row.f_or("vm_from_pu", 1.0),
                vt: row.f_or("vm_to_pu", 1.0),
                pmin,
                pmax,
                qminf: row.f_or("min_q_from_mvar", f64::NEG_INFINITY),
                qmaxf: row.f_or("max_q_from_mvar", f64::INFINITY),
                qmint: row.f_or("min_q_to_mvar", f64::NEG_INFINITY),
                qmaxt: row.f_or("max_q_to_mvar", f64::INFINITY),
                loss0,
                loss1,
                resistance_ohm: None,
                nominal_voltage_kv: None,
                converters_mode: None,
                converter1: None,
                converter2: None,
                cost: None,
                uid: None,
                extras: row.extras_excluding(&[
                    "from_bus",
                    "to_bus",
                    "p_mw",
                    "loss_mw",
                    "loss_percent",
                    "vm_from_pu",
                    "vm_to_pu",
                    "max_p_mw",
                    "min_q_from_mvar",
                    "max_q_from_mvar",
                    "min_q_to_mvar",
                    "max_q_to_mvar",
                    "in_service",
                ]),
            });
        }
    }

    if hvdc.iter().any(has_dcline_loss) {
        warnings.push(&codes::READ_PANDAPOWER_DCLINE_PF_ONLY, DCLINE_PF_ONLY);
    }

    warn_nonempty_table(
        obj,
        "trafo3w",
        "three winding transformers are not mapped",
        warnings,
    )?;
    warn_nonempty_table(obj, "ward", "Ward equivalents are not mapped", warnings)?;
    warn_nonempty_table(
        obj,
        "xward",
        "extended Ward equivalents are not mapped",
        warnings,
    )?;
    warn_nonempty_table(
        obj,
        "impedance",
        "bus-to-bus impedance elements are not mapped",
        warnings,
    )?;
    warn_nonempty_table(obj, "motor", "motors are not mapped", warnings)?;
    warn_nonempty_table(
        obj,
        "switch",
        "switches are not modeled; open switches are not applied",
        warnings,
    )?;

    // The enumerations above cover the common element tables; anything else
    // shaped like a non-empty DataFrame (svc, tcsc, asymmetric loads, but
    // also res_* result tables) may carry model data, so name it instead of
    // letting it vanish.
    for key in obj.keys() {
        if HANDLED_TABLES.contains(&key.as_str()) {
            continue;
        }
        let looks_like_frame = obj
            .get(key)
            .and_then(Value::as_object)
            .is_some_and(|m| m.get("_class").and_then(Value::as_str) == Some("DataFrame"));
        if !looks_like_frame {
            continue;
        }
        if let Some(frame) = read_frame(obj, key)?
            && !frame.data.is_empty()
        {
            warnings.push(
                &codes::READ_PANDAPOWER_TABLE_UNSUPPORTED,
                format!(
                    "`{key}` table ignored ({} rows): not mapped",
                    frame.data.len()
                ),
            );
        }
    }

    let net = BalancedNetwork::from_tables(BalancedNetworkTables {
        name,
        base_mva,
        base_frequency: f_hz,
        geo: super::geographic_meta(&buses),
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
        storage: storage.into(),
        hvdc: hvdc.into(),
        transformers_3w: Vec::new().into(),
        areas: Vec::new().into(),
        solver: None,
        source_format: SourceFormat::PandapowerJson,
    });
    net.check_references(FMT)?;
    Ok(net)
}

#[derive(Default)]
struct BusResultRows {
    count: usize,
    examples: Vec<usize>,
}

impl BusResultRows {
    fn record(&mut self, index: usize) {
        self.count += 1;
        if self.examples.len() < 3 {
            self.examples.push(index);
        }
    }
}

/// Native voltage results are indexed like `bus`, independently of the
/// generator/ext_grid voltage targets. See pandapower's bus result definitions:
/// <https://pandapower.readthedocs.io/en/v3.2.1/elements/bus.html#result-parameters>.
fn read_bus_results(
    obj: &Map<String, Value>,
    buses: &mut [Bus],
    bus_pos: &HashMap<BusId, usize>,
    warnings: &mut Diagnostics,
) -> Result<()> {
    let Some(frame) = read_frame(obj, "res_bus")? else {
        return Ok(());
    };
    let mut seen = HashSet::with_capacity(frame.data.len());
    let mut unmapped = BTreeMap::<&str, usize>::new();
    let mut unmatched = BusResultRows::default();
    let mut unavailable = BTreeMap::<(&str, &str), BusResultRows>::new();
    for row in frame.rows() {
        let index = row.index_usize()?;
        if !seen.insert(index) {
            return Err(bad(format!("`res_bus` table: duplicate index {index}")));
        }
        let Some(&position) = bus_pos.get(&BusId(index + 1)) else {
            unmatched.record(index);
            continue;
        };
        let bus = &mut buses[position];
        for (column, state) in [("vm_pu", &mut bus.vm), ("va_degree", &mut bus.va)] {
            if let Some(value) = row.f_finite(column) {
                *state = value;
            } else {
                let reason = match row.get(column) {
                    None => "absent",
                    Some(Value::Null) => "null",
                    Some(_) => "non-numeric or non-finite",
                };
                unavailable
                    .entry((column, reason))
                    .or_default()
                    .record(index);
            }
        }
        for (column, value) in frame.columns.iter().zip(&frame.data[row.i]) {
            if !matches!(column.as_str(), "vm_pu" | "va_degree") && !value.is_null() {
                *unmapped.entry(column).or_default() += 1;
            }
        }
    }
    if unmatched.count > 0 {
        warnings.push(
            &codes::READ_PANDAPOWER_FIELD_DROPPED,
            format!(
                "`res_bus`: {} row(s) ignored with no matching `bus` index; examples {:?}",
                unmatched.count, unmatched.examples
            ),
        );
    }
    for ((column, reason), rows) in unavailable {
        let default = i32::from(column == "vm_pu");
        warnings.push(
            &codes::READ_PANDAPOWER_VALUE_INFERRED,
            format!("`res_bus.{column}`: {} {reason} value(s); bus states keep default {default}; row examples {:?}", rows.count, rows.examples),
        );
    }
    for (column, count) in unmapped {
        warnings.push(
            &codes::READ_PANDAPOWER_FIELD_DROPPED,
            format!("`res_bus.{column}`: {count} value(s) have no typed bus result field"),
        );
    }
    if !frame.data.is_empty() {
        let missing = buses
            .iter()
            .filter(|bus| !seen.contains(&(bus.id.0 - 1)))
            .count();
        if missing > 0 {
            warnings.push(
                &codes::READ_PANDAPOWER_VALUE_INFERRED,
                format!("`res_bus` has no row for {missing} bus(es); their voltage states keep the defaults vm = 1 and va = 0"),
            );
        }
    }
    Ok(())
}

/// The solved (p_mw, q_mvar) per row index of a result table, empty when the
/// net carries no results. See the `res_gen`/`res_ext_grid` notes at the gen
/// reader: pandapower states reactive output only here.
fn read_result_powers(obj: &Map<String, Value>, table: &str) -> Result<HashMap<usize, (f64, f64)>> {
    let mut out = HashMap::new();
    if let Some(frame) = read_frame(obj, table)? {
        for row in frame.rows() {
            out.insert(
                row.index_usize()?,
                (row.f_or("p_mw", 0.0), row.f_or("q_mvar", 0.0)),
            );
        }
    }
    Ok(out)
}

/// Every `_object` table key the reader consumes or warns about by name; any
/// other non-empty DataFrame gets the generic ignored-table warning.
const HANDLED_TABLES: [&str; 21] = [
    "bus",
    "load",
    "sgen",
    "shunt",
    "gen",
    "ext_grid",
    "line",
    "trafo",
    "storage",
    "dcline",
    "poly_cost",
    "trafo3w",
    "ward",
    "xward",
    "impedance",
    "motor",
    "switch",
    "pwl_cost",
    "res_gen",
    "res_ext_grid",
    "res_bus",
];

/// The pandapower tap changer kinds the trafo reader distinguishes: ratio
/// (and symmetrical) changers adjust their side's nominal voltage, ideal
/// changers shift the angle, tabular and unrecognized changers are not
/// representable, and a null `tap_changer_type` cell deactivates the tap.
enum Changer {
    Inactive,
    Ratio,
    Ideal,
    Tabular,
}

/// `parallel` column, treating missing or nonpositive values as one device.
fn parallel_or_one(row: &Row<'_>) -> f64 {
    let par = row.f_or("parallel", 1.0);
    if par <= 0.0 { 1.0 } else { par }
}

fn warn_nonempty_table(
    obj: &Map<String, Value>,
    name: &str,
    reason: &str,
    warnings: &mut Diagnostics,
) -> Result<()> {
    if let Some(frame) = read_frame(obj, name)?
        && !frame.data.is_empty()
    {
        warnings.push(
            &codes::READ_PANDAPOWER_TABLE_UNSUPPORTED,
            format!(
                "`{name}` table ignored ({} rows): {reason}",
                frame.data.len()
            ),
        );
    }
    Ok(())
}

/// Write `net` as a pandapower JSON network.
///
/// The element map names, for each bus, branch, and generator, the frame row
/// that carries it: buses in `bus` keyed on the pandapower index label (the
/// bus number less one), branches in `line` or `trafo`, generators in `gen`.
/// Row indices are positions in the frame as written. A branch row's
/// `from_bus`/`hv_bus` is always the network's `from` end, so no row flips.
#[must_use]
pub fn write_pandapower_json(net: &BalancedNetwork) -> TextEmission {
    let mut warnings = Diagnostics::new();
    warn_pandapower_writer_losses(net, &mut warnings);
    let mut map = element_map::builder(net, TargetFormat::PandapowerJson);

    let mut object = Map::new();
    // The written vn_kv per bus, shared by every frame that rebases impedances
    // or stamps a shunt voltage.
    let kv_of: HashMap<BusId, f64> = net
        .buses()
        .iter()
        .map(|b| (b.id, written_kv(b.base_kv)))
        .collect();
    let (line, trafo, charging) = branch_frames(net, &kv_of, &mut map, &mut warnings);
    warn_pandapower_charging_shunts(charging.len(), &mut warnings);
    object.insert("bus".into(), bus_frame(net, &mut map, &mut warnings));
    object.insert("res_bus".into(), res_bus_frame(net, &mut warnings));
    object.insert("load".into(), load_frame(net, &mut warnings));
    object.insert(
        "shunt".into(),
        shunt_frame(net, &charging, &kv_of, &mut warnings),
    );
    object.insert("gen".into(), gen_frame(net, &mut map, &mut warnings));
    if net.generators().iter().any(|g| g.qg != 0.0) {
        object.insert("res_gen".into(), res_gen_frame(net, &mut warnings));
    }
    object.insert("ext_grid".into(), ext_grid_frame(net, &mut warnings));
    if !net.hvdc().is_empty() {
        object.insert("dcline".into(), dcline_frame(net, &mut warnings));
    }
    object.insert("line".into(), line);
    object.insert("trafo".into(), trafo);
    object.insert("poly_cost".into(), poly_cost_frame(net, &mut warnings));
    if let Some(pwl) = pwl_cost_frame(net, &mut warnings) {
        object.insert("pwl_cost".into(), pwl);
    }
    object.insert("name".into(), Value::String(net.name().clone()));
    // Label the file with the network's own frequency and compute c_nf_per_km
    // against the same value, so a re-read (which divides by the file's f_hz)
    // reconstructs the exact line charging. Defaults to 60 Hz for sources that
    // record none; a pandapower source carries its parsed f_hz back out.
    object.insert("f_hz".into(), jnum(net.base_frequency()));
    object.insert("sn_mva".into(), jnum(net.base_mva()));
    // pandapower 3.2.1 uses data format 3.1.0 and split P/Q ZIP columns.
    // Package and data-format versions are independent upstream.
    object.insert("version".into(), Value::String("3.2.1".into()));
    object.insert("format_version".into(), Value::String("3.1.0".into()));

    let mut root = Map::new();
    root.insert(
        "_module".into(),
        Value::String("pandapower.auxiliary".into()),
    );
    root.insert("_class".into(), Value::String("pandapowerNet".into()));
    root.insert("_object".into(), Value::Object(object));
    finish(&F, root, warnings).with_element_map(map)
}

fn warn_pandapower_writer_losses(net: &BalancedNetwork, warnings: &mut Diagnostics) {
    if !net.transformers_3w().is_empty() {
        warnings.push(&F.record_dropped, format!(
            "{} 3-winding transformer(s) dropped: the pandapower JSON writer emits no trafo3w table",
            net.transformers_3w().len()
        ));
    }
    if net
        .buses()
        .iter()
        .any(|b| b.evhi.is_some() || b.evlo.is_some())
    {
        warnings.push(
            &F.field_dropped,
            "emergency voltage band(s) (EVHI/EVLO) dropped: this writer carries one voltage band",
        );
    }
    if !net.storage().is_empty() {
        warnings.push(
            &F.record_dropped,
            format!(
                "{} storage unit(s) dropped: the pandapower JSON writer does not model storage",
                net.storage().len()
            ),
        );
    }
    warn_pandapower_generator_losses(net, warnings);
    warn_pandapower_branch_losses(net, warnings);
    let no_kv = net.buses().iter().filter(|b| b.base_kv <= 0.0).count();
    if no_kv > 0 {
        warnings.push(
            &F.value_defaulted,
            format!(
                "{no_kv} bus(es) carry no base_kv; written with vn_kv = 1 so pandapower's \
             ohm-based model stays defined (per-unit impedances are preserved exactly)"
            ),
        );
    }
}

fn warn_pandapower_generator_losses(net: &BalancedNetwork, warnings: &mut Diagnostics) {
    let with_caps = net.generators().iter().filter(|g| g.has_caps()).count();
    if with_caps > 0 {
        warnings.push(&F.field_dropped, format!("generator capability/ramp columns dropped for {with_caps} generator(s): pandapower gen tables have no MATPOWER capability columns"));
    }
}

fn warn_pandapower_branch_losses(net: &BalancedNetwork, warnings: &mut Diagnostics) {
    let constrained = net
        .branches()
        .iter()
        .filter(|b| b.has_angle_limits())
        .count();
    if constrained > 0 {
        warnings.push(&F.field_dropped, format!("{constrained} branch angle limit(s) dropped: pandapower line/trafo tables do not carry MATPOWER angle limits"));
    }
    let rate_bc = net
        .branches()
        .iter()
        // These fields read back as zero even when their source values equal
        // rate_a, so equal ratings still lose their separate assignments.
        .filter(|b| !b.rate_b.is_infinite() || !b.rate_c.is_infinite())
        .count();
    if rate_bc > 0 {
        warnings.push(&F.field_dropped, format!(
            "{rate_bc} branch rate_b/rate_c value set(s) dropped: pandapower carries one loading limit"
        ));
    }
    let current_ratings = net
        .branches()
        .iter()
        .filter(|b| b.current_ratings.is_some())
        .count();
    if current_ratings > 0 {
        warnings.push(&F.field_dropped, format!(
            "{current_ratings} branch current rating record(s) dropped: pandapower line/trafo tables carry MVA loading limits, not current ratings"
        ));
    }
    warn_extra_branch_rating_sets(&F, "pandapower JSON", net, warnings);
    super::warn_dropped_areas(&F, "pandapower JSON", false, net, warnings);
    let branch_solutions = net
        .branches()
        .iter()
        .filter(|b| b.solution.is_some())
        .count();
    if branch_solutions > 0 {
        warnings.push(&F.field_dropped, format!(
            "{branch_solutions} branch solution value set(s) dropped: pandapower branch result tables are not written"
        ));
    }
}

fn warn_pandapower_charging_shunts(count: usize, warnings: &mut Diagnostics) {
    if count > 0 {
        warnings.push(
            &F.value_collapsed,
            format!(
                "{count} transformer terminal charging shunt(s) written into `shunt`: pandapower's \
             trafo magnetizing model is inductive only, so MATPOWER transformer line \
             charging b rides as bus shunts (Y_bus exact)"
            ),
        );
    }
}

fn bus_frame(
    net: &BalancedNetwork,
    map: &mut ElementMapBuilder,
    warnings: &mut Diagnostics,
) -> Value {
    let columns = [
        "name",
        "vn_kv",
        "type",
        "zone",
        "in_service",
        "geo",
        "min_vm_pu",
        "max_vm_pu",
    ];
    // `pp_bus` folds bus 0 onto bus 1's label; a label two rows share keys
    // neither of them, so the map never names an ambiguous key.
    let label = |id: BusId| id.0.saturating_sub(1);
    let mut label_count: HashMap<usize, usize> = HashMap::new();
    for b in net.buses() {
        *label_count.entry(label(b.id)).or_default() += 1;
    }
    let mut index = Vec::with_capacity(net.buses().len());
    let mut data = Vec::with_capacity(net.buses().len());
    for (position, b) in net.buses().iter().enumerate() {
        let row = RowRef::new("bus", position);
        let written = label(b.id);
        map.bus(
            position,
            if label_count[&written] == 1 {
                row.with_key(written.to_string())
            } else {
                row
            },
        );
        index.push(pp_bus(b.id));
        data.push(vec![
            b.name.clone().map_or(Value::Null, Value::String),
            jnum(written_kv(b.base_kv)),
            Value::String("b".into()),
            Value::from(b.zone as u64),
            Value::Bool(b.kind != BusType::Isolated),
            write_bus_geo(b.location),
            jnum(b.vmin),
            jnum(b.vmax),
        ]);
    }
    frame("bus", &columns, index, data, warnings)
}

/// State already stored in the network, without claiming convergence or
/// inventing the aggregate bus powers that `res_bus` can also carry.
fn res_bus_frame(net: &BalancedNetwork, warnings: &mut Diagnostics) -> Value {
    let columns = ["vm_pu", "va_degree"];
    let mut index = Vec::with_capacity(net.buses().len());
    let mut data = Vec::with_capacity(net.buses().len());
    for bus in net.buses() {
        index.push(pp_bus(bus.id));
        data.push(vec![jnum(bus.vm), jnum(bus.va)]);
    }
    frame("res_bus", &columns, index, data, warnings)
}

#[derive(Clone, Copy)]
struct PandapowerLoadValues {
    p_mw: f64,
    q_mvar: f64,
    const_z_p_percent: f64,
    const_i_p_percent: f64,
    const_z_q_percent: f64,
    const_i_q_percent: f64,
    scaling: f64,
}

fn same_load_total(a: f64, b: f64) -> bool {
    (a - b).abs() <= 1e-9 * a.abs().max(b.abs()).max(1.0)
}

fn load_percent(part: f64, total: f64) -> Option<f64> {
    if total.abs() <= f64::EPSILON {
        (part.abs() <= f64::EPSILON).then_some(0.0)
    } else {
        Some(part / total * 100.0)
    }
}

fn constant_power_load_values(p_mw: f64, q_mvar: f64, scaling: f64) -> PandapowerLoadValues {
    PandapowerLoadValues {
        p_mw,
        q_mvar,
        const_z_p_percent: 0.0,
        const_i_p_percent: 0.0,
        const_z_q_percent: 0.0,
        const_i_q_percent: 0.0,
        scaling,
    }
}

fn zip_requires_nonzero_total(
    l: &Load,
    out: PandapowerLoadValues,
    kind: &str,
    total: &str,
    warnings: &mut Diagnostics,
) -> PandapowerLoadValues {
    warnings.push(&F.value_substituted, format!(
        "pandapower load at bus {}: {kind} ZIP components need a nonzero total {total}; wrote typed p/q as constant power",
        l.bus
    ));
    constant_power_load_values(out.p_mw, out.q_mvar, out.scaling)
}

fn load_values_for_pandapower(l: &Load, warnings: &mut Diagnostics) -> PandapowerLoadValues {
    let mut out = constant_power_load_values(l.p, l.q, 1.0);
    let Some(model) = &l.voltage_model else {
        return out;
    };
    match model {
        LoadVoltageModel::ConstantPower => out,
        LoadVoltageModel::Zip {
            p_constant_power,
            q_constant_power,
            p_constant_current,
            q_constant_current,
            p_constant_impedance,
            q_constant_impedance,
            v_nom,
            load_type,
            scaling,
        } => {
            if !same_load_total(
                p_constant_power + p_constant_current + p_constant_impedance,
                l.p,
            ) || !same_load_total(
                q_constant_power + q_constant_current + q_constant_impedance,
                l.q,
            ) {
                warnings.push(&F.value_substituted, format!(
                    "pandapower load at bus {}: stale voltage model components did not match typed p/q; wrote typed p/q as constant power",
                    l.bus
                ));
                return out;
            }
            if let Some(v_nom) = v_nom {
                warnings.push(&F.field_dropped, format!(
                    "pandapower load at bus {}: nominal voltage {v_nom} has no load table field; dropped",
                    l.bus
                ));
            }
            if let Some(load_type) = load_type {
                warnings.push(&F.field_dropped, format!(
                    "pandapower load at bus {}: source load type {load_type} has no load table field; dropped",
                    l.bus
                ));
            }
            if let Some(s) = *scaling {
                if s.is_finite()
                    && (s.abs() > f64::EPSILON
                        || (l.p.abs() <= f64::EPSILON && l.q.abs() <= f64::EPSILON))
                {
                    out.scaling = s;
                    if s.abs() > f64::EPSILON {
                        out.p_mw = l.p / s;
                        out.q_mvar = l.q / s;
                    }
                } else {
                    warnings.push(&F.value_substituted, format!(
                        "pandapower load at bus {}: non-finite or unusable scaling {s}; wrote scaling 1",
                        l.bus
                    ));
                }
            }
            let Some(p_z_pct) = load_percent(*p_constant_impedance, l.p) else {
                return zip_requires_nonzero_total(l, out, "active", "p", warnings);
            };
            let Some(p_i_pct) = load_percent(*p_constant_current, l.p) else {
                return zip_requires_nonzero_total(l, out, "active", "p", warnings);
            };
            let Some(q_z_pct) = load_percent(*q_constant_impedance, l.q) else {
                return zip_requires_nonzero_total(l, out, "reactive", "q", warnings);
            };
            let Some(q_i_pct) = load_percent(*q_constant_current, l.q) else {
                return zip_requires_nonzero_total(l, out, "reactive", "q", warnings);
            };
            out.const_z_p_percent = p_z_pct;
            out.const_i_p_percent = p_i_pct;
            out.const_z_q_percent = q_z_pct;
            out.const_i_q_percent = q_i_pct;
            out
        }
        LoadVoltageModel::Exponential { .. } => {
            warnings.push(&F.value_substituted, format!(
                "pandapower load at bus {}: exponential voltage model has no load table fields; wrote typed p/q as constant power",
                l.bus
            ));
            out
        }
    }
}

fn load_frame(net: &BalancedNetwork, warnings: &mut Diagnostics) -> Value {
    let columns = [
        "name",
        "bus",
        "p_mw",
        "q_mvar",
        // Emit the 3.2+ split fields only. Mixing legacy aggregate names
        // with these makes the native format migration insert duplicates.
        "const_z_p_percent",
        "const_i_p_percent",
        "const_z_q_percent",
        "const_i_q_percent",
        "sn_mva",
        "scaling",
        "in_service",
        "type",
    ];
    let mut index = Vec::with_capacity(net.loads().len());
    let mut data = Vec::with_capacity(net.loads().len());
    for l in net.loads() {
        let values = load_values_for_pandapower(l, warnings);
        index.push(Value::from(data.len() as u64));
        data.push(vec![
            Value::Null,
            pp_bus(l.bus),
            jnum(values.p_mw),
            jnum(values.q_mvar),
            jnum(values.const_z_p_percent),
            jnum(values.const_i_p_percent),
            jnum(values.const_z_q_percent),
            jnum(values.const_i_q_percent),
            Value::Null,
            jnum(values.scaling),
            Value::Bool(l.in_service),
            Value::String("wye".into()),
        ]);
    }
    frame("load", &columns, index, data, warnings)
}

fn shunt_frame(
    net: &BalancedNetwork,
    charging: &[(BusId, f64, f64, bool)],
    kv_of: &HashMap<BusId, f64>,
    warnings: &mut Diagnostics,
) -> Value {
    let columns = [
        "bus",
        "name",
        "q_mvar",
        "p_mw",
        "vn_kv",
        "step",
        "max_step",
        "in_service",
    ];
    let mut index = Vec::with_capacity(net.shunts().len());
    let mut data = Vec::with_capacity(net.shunts().len());
    for s in net.shunts() {
        index.push(Value::from(data.len() as u64));
        data.push(vec![
            pp_bus(s.bus),
            Value::Null,
            jnum(-s.b),
            jnum(s.g),
            jnum(*kv_of.get(&s.bus).unwrap_or(&1.0)),
            Value::from(1_u64),
            Value::from(1_u64),
            Value::Bool(s.in_service),
        ]);
    }
    for (bus, g_pu, b_pu, in_service) in charging {
        index.push(Value::from(data.len() as u64));
        data.push(vec![
            pp_bus(*bus),
            Value::String("trafo charging".into()),
            jnum(-b_pu * net.base_mva()),
            jnum(g_pu * net.base_mva()),
            jnum(*kv_of.get(bus).unwrap_or(&1.0)),
            Value::from(1_u64),
            Value::from(1_u64),
            Value::Bool(*in_service),
        ]);
    }
    frame("shunt", &columns, index, data, warnings)
}

fn gen_frame(
    net: &BalancedNetwork,
    map: &mut ElementMapBuilder,
    warnings: &mut Diagnostics,
) -> Value {
    let columns = [
        "name",
        "bus",
        "p_mw",
        "vm_pu",
        "sn_mva",
        "min_q_mvar",
        "max_q_mvar",
        "scaling",
        "slack",
        "controllable",
        "in_service",
        "slack_weight",
        "type",
        "min_p_mw",
        "max_p_mw",
    ];
    let bus_kind: HashMap<BusId, BusType> = net.buses().iter().map(|b| (b.id, b.kind)).collect();
    let mut index = Vec::with_capacity(net.generators().len());
    let mut data = Vec::with_capacity(net.generators().len());
    for (position, g) in net.generators().iter().enumerate() {
        // The index label is the row position, so the row needs no key.
        map.generator(position, RowRef::new("gen", data.len()));
        index.push(Value::from(data.len() as u64));
        data.push(vec![
            Value::Null,
            pp_bus(g.bus),
            jnum(g.pg),
            jnum(g.vg),
            jnum(g.mbase),
            jnum(g.qmin),
            jnum(g.qmax),
            jnum(1.0),
            Value::Bool(bus_kind.get(&g.bus).copied() == Some(BusType::Ref)),
            Value::Bool(true),
            Value::Bool(g.in_service),
            jnum(1.0),
            Value::Null,
            jnum(g.pmin),
            jnum(g.pmax),
        ]);
    }
    frame("gen", &columns, index, data, warnings)
}

/// Build the line and trafo frames, plus the charging shunts: one
/// `(bus, g_pu, b_pu, in_service)` per terminal of every trafo-written branch
/// that carries terminal shunt admittance (see the comment at the push site).
#[allow(clippy::too_many_lines)] // mirrors pandapower line/trafo column order in one place
#[allow(clippy::type_complexity)]
// The exact v_from != v_to compare is the point: both come from written_kv of
// the same bus table, so any difference is a real voltage level split.
#[allow(clippy::float_cmp)]
fn branch_frames(
    net: &BalancedNetwork,
    kv_of: &HashMap<BusId, f64>,
    map: &mut ElementMapBuilder,
    warnings: &mut Diagnostics,
) -> (Value, Value, Vec<(BusId, f64, f64, bool)>) {
    let line_columns = [
        "name",
        "std_type",
        "from_bus",
        "to_bus",
        "length_km",
        "r_ohm_per_km",
        "x_ohm_per_km",
        "c_nf_per_km",
        "g_us_per_km",
        "max_i_ka",
        "df",
        "parallel",
        "type",
        "in_service",
        "geo",
    ];
    let trafo_columns = [
        "name",
        "std_type",
        "hv_bus",
        "lv_bus",
        "sn_mva",
        "vn_hv_kv",
        "vn_lv_kv",
        "vk_percent",
        "vkr_percent",
        "pfe_kw",
        "i0_percent",
        "shift_degree",
        "tap_side",
        "tap_neutral",
        "tap_step_percent",
        "tap_step_degree",
        "tap_pos",
        // pandapower 3.x only applies the tap when tap_changer_type is "Ratio";
        // without the column every written tap silently reads back as 1.0.
        "tap_changer_type",
        // pandapower 3.0 warns, and may later fail, when the column is
        // missing. No written transformer takes its tap from a table.
        "tap_dependency_table",
        "parallel",
        "df",
        "in_service",
    ];
    let mut line_index = Vec::new();
    let mut line_data = Vec::new();
    let mut trafo_index = Vec::new();
    let mut trafo_data = Vec::new();
    let mut charging = Vec::new();
    let mut negative_x_trafos = 0usize;
    let mut unrated_transformers = 0usize;
    let mut unrated_transformer_examples = Vec::with_capacity(5);
    for (position, br) in net.branches().iter().enumerate() {
        let v_from = *kv_of.get(&br.from).unwrap_or(&1.0);
        let v_to = *kv_of.get(&br.to).unwrap_or(&1.0);
        // pandapower refers line ohms and max_i_ka to the FROM bus voltage
        // (build_branch._calc_line_parameter); for written lines the two ends
        // agree by the trafo coercion below, but the reader holds the same
        // convention for third party files.
        let zb = zbase(v_from, net.base_mva());
        // A branch across two voltage levels must be a trafo even with tap 1:
        // a pandapower line lives on one voltage level, so its ohmic values
        // would be rebased to the wrong vn on import.
        if br.is_transformer() || v_from != v_to {
            let sn = if let Some(value) =
                crate::thermal_limit::as_option(br.rate_a).filter(|value| *value > 0.0)
            {
                value
            } else {
                unrated_transformers += 1;
                if unrated_transformer_examples.len() < 5 {
                    unrated_transformer_examples.push(format!("{}-{}", br.from, br.to));
                }
                net.base_mva()
            };
            let z = (br.r * br.r + br.x * br.x).sqrt();
            let tap = br.calc_effective_tap();
            let tap_delta = tap - 1.0;
            // pandapower's trafo magnetizing branch is inductive only and
            // single sided; MATPOWER's capacitive charging maps exactly onto a
            // bus shunt at each terminal instead (the from-side half sits
            // behind the tap in MATPOWER's model, hence the tap² rebase).
            let terminal = br.calc_terminal_charging();
            if terminal.g_fr != 0.0 || terminal.b_fr != 0.0 {
                charging.push((
                    br.from,
                    terminal.g_fr / (tap * tap),
                    terminal.b_fr / (tap * tap),
                    br.in_service,
                ));
            }
            if terminal.g_to != 0.0 || terminal.b_to != 0.0 {
                charging.push((br.to, terminal.g_to, terminal.b_to, br.in_service));
            }
            // A series capacitive branch states x < 0, which `vk_percent` — a
            // magnitude in pandapower proper — cannot carry. The sign rides on
            // vk_percent, the same signed spelling the reader takes it back
            // from; without it the readback rectified the reactance and the
            // branch's admittance flipped sign silently. pandapower itself
            // reads the magnitude, which is what the warning is for.
            let vk = if br.x < 0.0 { -z } else { z };
            if br.x < 0.0 {
                negative_x_trafos += 1;
            }
            // hv_bus is always the branch's from end, whichever side has the
            // higher voltage, so the row never flips.
            map.branch(position, RowRef::new("trafo", trafo_data.len()), false);
            trafo_index.push(Value::from(trafo_data.len() as u64));
            trafo_data.push(vec![
                Value::Null,
                Value::Null,
                pp_bus(br.from),
                pp_bus(br.to),
                jnum(sn),
                jnum(v_from),
                jnum(v_to),
                jnum(vk * sn * 100.0 / net.base_mva()),
                jnum(br.r * sn * 100.0 / net.base_mva()),
                jnum(0.0),
                jnum(0.0),
                jnum(br.shift),
                Value::String("hv".into()),
                Value::from(0_i64),
                jnum(tap_delta.abs() * 100.0),
                jnum(0.0),
                jnum(tap_delta.signum()),
                Value::String("Ratio".into()),
                Value::Bool(false),
                Value::from(1_u64),
                jnum(1.0),
                Value::Bool(br.in_service),
            ]);
        } else {
            let terminal = br.calc_terminal_charging();
            if br.charging.is_some()
                && ((terminal.g_fr - terminal.g_to).abs() > f64::EPSILON
                    || (terminal.b_fr - terminal.b_to).abs() > f64::EPSILON)
            {
                warnings.push(&F.value_collapsed, format!(
                    "branch {} -> {} terminal admittance collapsed to symmetric line charging: pandapower line tables cannot carry asymmetric terminal charging",
                    br.from, br.to
                ));
            }
            map.branch(position, RowRef::new("line", line_data.len()), false);
            line_index.push(Value::from(line_data.len() as u64));
            line_data.push(vec![
                Value::Null,
                Value::Null,
                pp_bus(br.from),
                pp_bus(br.to),
                jnum(1.0),
                jnum(br.r * zb),
                jnum(br.x * zb),
                jnum(
                    terminal.calc_total_b()
                        / zb
                        / (2.0 * std::f64::consts::PI * net.base_frequency())
                        * 1e9,
                ),
                jnum((terminal.g_fr + terminal.g_to) / zb * 1e6),
                jnum(
                    crate::thermal_limit::as_option(br.rate_a).map_or(0.0, |value| {
                        powerio_core::electrical::calc_line_current(
                            value,
                            v_from,
                            powerio_core::electrical::SQRT_3,
                        )
                    }),
                ),
                jnum(1.0),
                Value::from(1_u64),
                Value::Null,
                Value::Bool(br.in_service),
                Value::Null,
            ]);
        }
    }
    if unrated_transformers > 0 {
        let examples = unrated_transformer_examples.join(", ");
        let remaining = unrated_transformers - unrated_transformer_examples.len();
        let remaining = if remaining > 0 {
            format!(", and {remaining} more")
        } else {
            String::new()
        };
        warnings.push(
            &F.value_substituted,
            format!(
                "sn_mva = {} substituted for {unrated_transformers} transformer(s) with no positive rate_a ({examples}{remaining}): pandapower requires a positive impedance base; these ratings are not preserved",
                net.base_mva()
            ),
        );
    }
    if negative_x_trafos > 0 {
        warnings.push(&F.value_substituted, format!(
            "{negative_x_trafos} series capacitive transformer branch(es) (x < 0) written with a \
             negative vk_percent: powerio reads the sign back exactly, but pandapower itself \
             treats vk_percent as a magnitude and will read the reactance positive"
        ));
    }
    (
        frame("line", &line_columns, line_index, line_data, warnings),
        frame("trafo", &trafo_columns, trafo_index, trafo_data, warnings),
        charging,
    )
}

/// The solved generator outputs, index-aligned with [`gen_frame`]. pandapower
/// has no `qg` input column — reactive output is a power flow result — so the
/// snapshot's solved Q rides `res_gen.q_mvar`, exactly where a solved
/// pandapower net states it and where the reader takes it back.
fn res_gen_frame(net: &BalancedNetwork, warnings: &mut Diagnostics) -> Value {
    let columns = ["p_mw", "q_mvar"];
    let mut index = Vec::with_capacity(net.generators().len());
    let mut data = Vec::with_capacity(net.generators().len());
    for g in net.generators() {
        index.push(Value::from(data.len() as u64));
        data.push(vec![jnum(g.pg), jnum(g.qg)]);
    }
    frame("res_gen", &columns, index, data, warnings)
}

const DCLINE_PF_ONLY: &str = "dcline terminal powers follow pandapower runpp. The native OPF loss constraint uses different coefficients and is not preserved";

fn has_dcline_loss(d: &Hvdc) -> bool {
    d.loss0 != 0.0 || d.loss1 != 0.0
}

/// Reverse the reference terminal of the affine loss law. If
/// `pf = (1 - rate) * pt + fixed`, solve for `pt = (1 - loss1) * pf - loss0`.
/// The same transformation recovers the native coefficients when writing.
fn reverse_loss(fixed: f64, rate: f64) -> Option<(f64, f64)> {
    let factor = 1.0 - rate;
    let pair = (fixed / factor, -rate / factor);
    (factor > 0.0 && pair.0.is_finite() && pair.1.is_finite()).then_some(pair)
}

/// Return native signed transfer, fixed loss, fractional loss and transfer cap.
/// A native cap bounds the sending end in the chosen direction only.
fn dcline_parameters(d: &Hvdc, warnings: &mut Diagnostics) -> (f64, f64, f64, f64) {
    // A zero transfer with a fixed loss draws that loss from the from bus.
    // pf can therefore be positive even in the reverse direction.
    let reverse = d.pt <= 0.0 && (d.pf <= 0.0 || d.pmax == 0.0);
    let (cap, floor) = if reverse {
        (-d.pmin, -d.pmax)
    } else {
        (d.pmax, d.pmin)
    };
    if floor != 0.0 || cap < 0.0 {
        warnings.push(&F.field_dropped,
            "dcline active bounds projected to the selected direction. pandapower has only max_p_mw at the sending terminal");
    }
    // A zero setpoint picks the reverse native direction even on an idle
    // forward-only line. Keep its stated cap when the floor is projected.
    let cap = if reverse && d.pmin >= 0.0 && d.pt == 0.0 {
        d.pmax
    } else {
        cap.max(0.0)
    };
    if !reverse && d.pf > 0.0 {
        return (d.pf, d.loss0, d.loss1, cap);
    }
    if reverse
        && let Some((fixed, rate)) = reverse_loss(d.loss0, d.loss1)
        && rate >= 0.0
        && fixed >= 0.0
        && d.pt_matches_loss_model(1e-9)
    {
        return (d.pt, fixed, rate, cap);
    }
    warnings.push(&F.value_substituted,
        "dcline loss law cannot represent this direction in pandapower. Using the stated operating point with a constant loss");
    (d.pt.min(0.0), d.pf - d.pt.min(0.0), 0.0, cap)
}

/// Write the directional power flow equivalent, preserving terminal order.
fn dcline_frame(net: &BalancedNetwork, warnings: &mut Diagnostics) -> Value {
    let columns = [
        "name",
        "from_bus",
        "to_bus",
        "p_mw",
        "loss_percent",
        "loss_mw",
        "vm_from_pu",
        "vm_to_pu",
        "max_p_mw",
        "min_q_from_mvar",
        "max_q_from_mvar",
        "min_q_to_mvar",
        "max_q_to_mvar",
        "in_service",
    ];
    // An unbounded limit has no finite spelling; a null cell reads back as the
    // same unbounded default.
    let bound = |v: f64| if v.is_finite() { jnum(v) } else { Value::Null };
    // pandapower enforces one voltage setpoint per bus across generators,
    // ext_grids, and dclines (its power flow refuses to build otherwise),
    // while MATPOWER lets each dcline state its own terminal setpoint. An
    // in-service generator's vg claims its bus first; after that the first
    // dcline terminal claims, and every later conflicting terminal is coerced
    // to the claimed value and counted into a warning.
    let mut claimed: HashMap<BusId, f64> = HashMap::new();
    for g in net.generators().iter().filter(|g| g.in_service) {
        claimed.entry(g.bus).or_insert(g.vg);
    }
    let mut coerced = 0usize;
    let mut terminal = |bus: BusId, v: f64| -> f64 {
        let held = *claimed.entry(bus).or_insert(v);
        if (held - v).abs() > 1e-9 {
            coerced += 1;
        }
        held
    };
    let mut index = Vec::with_capacity(net.hvdc().len());
    let mut data = Vec::with_capacity(net.hvdc().len());
    for d in net.hvdc() {
        let (transfer, fixed, rate, cap) = dcline_parameters(d, warnings);
        let vf = terminal(d.from, d.vf);
        let vt = terminal(d.to, d.vt);
        index.push(Value::from(data.len() as u64));
        data.push(vec![
            Value::Null,
            pp_bus(d.from),
            pp_bus(d.to),
            jnum(transfer),
            jnum(rate * 100.0),
            jnum(fixed),
            jnum(vf),
            jnum(vt),
            bound(cap),
            bound(d.qminf),
            bound(d.qmaxf),
            bound(d.qmint),
            bound(d.qmaxt),
            Value::Bool(d.in_service),
        ]);
    }
    if coerced > 0 {
        warnings.push(&F.value_substituted, format!(
            "{coerced} dcline terminal voltage setpoint(s) coerced to the bus's controlling setpoint: pandapower enforces one voltage setpoint per bus"
        ));
    }
    if net.hvdc().iter().any(has_dcline_loss) {
        warnings.push(&codes::EMIT_PANDAPOWER_DCLINE_PF_ONLY, DCLINE_PF_ONLY);
    }
    let flows = net
        .hvdc()
        .iter()
        .filter(|d| d.qf != 0.0 || d.qt != 0.0)
        .count();
    if flows > 0 {
        warnings.push(&F.field_dropped, format!(
            "{flows} dcline reactive flow value pair(s) (qf/qt) dropped: pandapower dcline states limits, not flows"
        ));
    }
    let off_model = net
        .hvdc()
        .iter()
        .filter(|d| !d.pt_matches_loss_model(1e-9))
        .count();
    if off_model > 0 {
        warnings.push(&F.field_dropped, format!(
            "{off_model} dcline received power value(s) disagree with the stated loss law. The native loss coefficients or receiving power must change"
        ));
    }
    if net.hvdc().iter().any(|d| d.cost.is_some()) {
        warnings.push(
            &F.field_dropped,
            "DC line cost curves dropped: pandapower dcline carries no cost data",
        );
    }
    frame("dcline", &columns, index, data, warnings)
}

fn ext_grid_frame(net: &BalancedNetwork, warnings: &mut Diagnostics) -> Value {
    let columns = [
        "name",
        "bus",
        "vm_pu",
        "va_degree",
        "slack_weight",
        "in_service",
        "controllable",
    ];
    let mut index = Vec::new();
    let mut data = Vec::new();
    // A Ref bus with no generator gets an ext_grid row so pandapower sees a
    // slack; reading the file back materializes the row as a Ref generator.
    let mut synthesized = 0usize;
    for b in net.buses() {
        if b.kind != BusType::Ref || net.generators().iter().any(|g| g.bus == b.id) {
            continue;
        }
        index.push(Value::from(data.len() as u64));
        synthesized += 1;
        data.push(vec![
            b.name.clone().map_or(Value::Null, Value::String),
            pp_bus(b.id),
            jnum(b.vm),
            jnum(b.va),
            jnum(1.0),
            Value::Bool(true),
            Value::Bool(true),
        ]);
    }
    if synthesized > 0 {
        warnings.push(
            &F.value_defaulted,
            format!(
                "{synthesized} reference bus(es) have no generator; emitted zero-output ext_grid rows because pandapower requires a slack element, and those rows read back as generators"
            ),
        );
    }
    frame("ext_grid", &columns, index, data, warnings)
}

fn poly_cost_frame(net: &BalancedNetwork, warnings: &mut Diagnostics) -> Value {
    let columns = [
        "element",
        "et",
        "cp0_eur",
        "cp1_eur_per_mw",
        "cp2_eur_per_mw2",
        "cq0_eur",
        "cq1_eur_per_mvar",
        "cq2_eur_per_mvar2",
    ];
    let mut index = Vec::new();
    let mut data = Vec::new();
    let mut dropped = 0_usize;
    let mut truncated = 0_usize;
    let mut empty = 0_usize;
    for (i, g) in net.generators().iter().enumerate() {
        let Some(cost) = &g.cost else {
            continue;
        };
        if cost.model == 1 {
            continue; // pwl_cost_frame carries piecewise curves
        }
        if cost.model != 2 {
            dropped += 1;
            continue;
        }
        // Coefficients are highest order first; keep the lowest order three.
        let n = cost.coeffs.len();
        let (c2, c1, c0) = match n {
            0 => {
                empty += 1;
                (0.0, 0.0, 0.0)
            }
            1 => (0.0, 0.0, cost.coeffs[0]),
            2 => (0.0, cost.coeffs[0], cost.coeffs[1]),
            _ => {
                if n > 3 {
                    truncated += 1;
                }
                (cost.coeffs[n - 3], cost.coeffs[n - 2], cost.coeffs[n - 1])
            }
        };
        index.push(Value::from(data.len() as u64));
        data.push(vec![
            Value::from(i as u64),
            Value::String("gen".into()),
            jnum(c0),
            jnum(c1),
            jnum(c2),
            jnum(0.0),
            jnum(0.0),
            jnum(0.0),
        ]);
    }
    if dropped > 0 {
        warnings.push(&F.field_dropped, format!(
            "{dropped} generator costs dropped: pandapower carries polynomial (poly_cost) and piecewise (pwl_cost) costs only"
        ));
    }
    if truncated > 0 {
        warnings.push(&F.value_truncated, format!(
            "{truncated} generator costs truncated to quadratic: poly_cost carries cp0/cp1/cp2 only"
        ));
    }
    if empty > 0 {
        warnings.push(
            &F.value_defaulted,
            format!("{empty} generator costs had no coefficients and were written as zero"),
        );
    }
    frame("poly_cost", &columns, index, data, warnings)
}

/// The `pwl_cost` frame for piecewise (model 1) generator costs. A MATPOWER
/// breakpoint curve `(p_i, f_i)` supplies pandapower's per range
/// `[p_from, p_to, slope]` points. Its native objective anchors the first
/// breakpoint at `p_1 * slope_1`, so a different absolute level is declared
/// as a shifted objective.
fn pwl_cost_frame(net: &BalancedNetwork, warnings: &mut Diagnostics) -> Option<Value> {
    let columns = ["power_type", "element", "et", "points"];
    let mut index = Vec::new();
    let mut data = Vec::new();
    let mut shifted = 0_usize;
    let mut malformed = 0_usize;
    for (i, g) in net.generators().iter().enumerate() {
        let Some(cost) = &g.cost else {
            continue;
        };
        if cost.model != 1 {
            continue;
        }
        let pairs: Vec<(f64, f64)> = cost
            .coeffs
            .as_chunks::<2>()
            .0
            .iter()
            .map(|pair| (pair[0], pair[1]))
            .collect();
        if pairs.len() < 2 || pairs.windows(2).any(|w| w[1].0 <= w[0].0) {
            malformed += 1;
            continue;
        }
        let first_slope = (pairs[1].1 - pairs[0].1) / (pairs[1].0 - pairs[0].0);
        let anchor = pairs[0].0 * first_slope;
        // Reconstructing a slope from floating-point breakpoints can round.
        let rounding = 4.0 * f64::EPSILON * pairs[0].1.abs().max(anchor.abs()).max(1.0);
        if (pairs[0].1 - anchor).abs() > rounding {
            shifted += 1;
        }
        let points: Vec<Value> = pairs
            .windows(2)
            .map(|w| {
                let slope = (w[1].1 - w[0].1) / (w[1].0 - w[0].0);
                Value::Array(vec![jnum(w[0].0), jnum(w[1].0), jnum(slope)])
            })
            .collect();
        index.push(Value::from(data.len() as u64));
        data.push(vec![
            Value::String("p".into()),
            Value::from(i as u64),
            Value::String("gen".into()),
            Value::Array(points),
        ]);
    }
    if shifted > 0 {
        warnings.push(&F.field_dropped, format!(
            "{shifted} piecewise cost curves differ from pandapower's first-power times first-slope cost anchor; pwl_cost has no independent constant, so the absolute objective shifts"
        ));
    }
    if malformed > 0 {
        warnings.push(&F.field_dropped, format!(
            "{malformed} piecewise cost curves dropped: fewer than two breakpoints or nonincreasing powers"
        ));
    }
    if data.is_empty() {
        return None;
    }
    Some(frame("pwl_cost", &columns, index, data, warnings))
}

/// pandapower bus column value for a 1-based [`BusId`]: pandapower indices are
/// 0-based, so shift down. The reader shifts back up.
fn pp_bus(id: BusId) -> Value {
    Value::from(id.0.saturating_sub(1) as u64)
}

#[allow(clippy::needless_pass_by_value)] // ownership emphasizes the frame consumes constructed rows
fn frame(
    table: &str,
    columns: &[&str],
    index: Vec<Value>,
    data: Vec<Vec<Value>>,
    warnings: &mut Diagnostics,
) -> Value {
    // `jnum` writes a non-finite f64 as null, and the frame body is serialized
    // to a string below, so the hub's generic null-key warning in `finish`
    // never sees these tables. The one float64 column the writer nulls on
    // purpose is load `sn_mva` (pandapower's own default is NaN); every other
    // numeric null is a non-finite value, reported here.
    let nonfinite: Vec<String> = columns
        .iter()
        .enumerate()
        .filter(|(_, c)| dtype_for(c) == "float64" && !(table == "load" && **c == "sn_mva"))
        .filter_map(|(ci, c)| {
            let n = data
                .iter()
                .filter(|row| row.get(ci) == Some(&Value::Null))
                .count();
            (n > 0).then(|| format!("`{c}` ({n})"))
        })
        .collect();
    if !nonfinite.is_empty() {
        warnings.push(&F.not_a_number, format!(
            "`{table}`: non-finite value(s) written as null in column(s) {}; pandapower reads them as NaN",
            nonfinite.join(", ")
        ));
    }
    let inner = serde_json::json!({
        "columns": columns,
        "index": index,
        "data": data,
    });
    let dtype = columns
        .iter()
        .map(|c| ((*c).to_string(), Value::String(dtype_for(c).into())))
        .collect();
    let mut m = Map::new();
    m.insert("_module".into(), Value::String("pandas.core.frame".into()));
    m.insert("_class".into(), Value::String("DataFrame".into()));
    m.insert(
        "_object".into(),
        Value::String(serde_json::to_string(&inner).expect("frame inner serializes")),
    );
    m.insert("orient".into(), Value::String("split".into()));
    m.insert("dtype".into(), Value::Object(dtype));
    m.insert("is_multiindex".into(), Value::Bool(false));
    m.insert("is_multicolumn".into(), Value::Bool(false));
    Value::Object(m)
}

fn dtype_for(column: &str) -> &'static str {
    match column {
        "bus" | "from_bus" | "to_bus" | "hv_bus" | "lv_bus" | "parallel" | "element" => "uint32",
        "in_service" | "slack" | "controllable" | "tap_dependency_table" => "bool",
        "name" | "type" | "std_type" | "geo" | "et" | "tap_side" | "tap_changer_type" => "object",
        _ => "float64",
    }
}

#[derive(Debug)]
pub struct DataFrame {
    /// Table name, for error messages.
    name: String,
    columns: Vec<String>,
    index: Vec<Value>,
    data: Vec<Vec<Value>>,
}

impl DataFrame {
    pub fn rows(&self) -> impl Iterator<Item = Row<'_>> {
        (0..self.data.len()).map(|i| Row { frame: self, i })
    }
    fn col(&self, key: &str) -> Option<usize> {
        self.columns.iter().position(|c| c == key)
    }
}

pub struct Row<'a> {
    frame: &'a DataFrame,
    i: usize,
}

impl Row<'_> {
    /// The pandas index value as a non-negative integer; pandapower element
    /// ids live in the index, so a bad value is an error, never a default.
    /// The shared id ceiling keeps the float cast exact and lets the bus
    /// loop's `+ 1` never overflow.
    pub fn index_usize(&self) -> Result<usize> {
        let v = &self.frame.index[self.i];
        value_usize(v)
            .or_else(|| {
                v.as_f64()
                    .filter(|f| f.fract() == 0.0)
                    .and_then(|f| crate::format::id_from_f64(f, "index").ok())
            })
            .ok_or_else(|| {
                bad(format!(
                    "`{}` row at position {}: index `{}` is not a non-negative integer in the id range 0..2^63",
                    self.frame.name,
                    self.i,
                    value_repr(v)
                ))
            })
    }
    /// Row label for error messages: the pandas index value verbatim, else the
    /// row position.
    pub fn label(&self) -> String {
        match self.frame.index.get(self.i) {
            Some(Value::Number(n)) => n.to_string(),
            Some(Value::String(s)) => s.clone(),
            _ => format!("position {}", self.i),
        }
    }
    pub fn get(&self, key: &str) -> Option<&Value> {
        self.frame
            .col(key)
            .and_then(|c| self.frame.data.get(self.i).and_then(|r| r.get(c)))
    }
    pub fn f_or(&self, key: &str, default: f64) -> f64 {
        self.get(key).and_then(value_f64).unwrap_or(default)
    }
    /// Required numeric column: a missing, null, or non-numeric cell is an
    /// error, never a default. For columns whose default would silently change
    /// the electrical model (`vn_kv` -> zbase 1.0 reads ohms as per unit).
    pub fn req_f(&self, key: &str) -> Result<f64> {
        self.get(key).and_then(value_f64).ok_or_else(|| {
            bad(format!(
                "`{}` row {}: required column `{key}` is missing or not numeric",
                self.frame.name,
                self.label()
            ))
        })
    }
    pub fn f_finite(&self, key: &str) -> Option<f64> {
        self.get(key).and_then(value_f64).filter(|v| v.is_finite())
    }
    fn usize_or(&self, key: &str, default: usize) -> usize {
        self.get(key).and_then(value_usize).unwrap_or(default)
    }
    pub fn bool_or(&self, key: &str, default: bool) -> bool {
        self.get(key).and_then(value_bool).unwrap_or(default)
    }
    pub fn string(&self, key: &str) -> Option<String> {
        self.get(key)
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
            .map(str::to_string)
    }
    /// Cells in columns outside `known`, preserved as element extras for round
    /// trips and cross format conversion (the PowerModels reader's stance, per
    /// column instead of per key). `known` carries the columns the reader
    /// consumes plus the ones powerio's own writer emits with no model slot
    /// behind them (`type`, `std_type`, `df`, ...), so a powerio-written file
    /// reads back extras-free. A null cell is pandas' "unset" marker, not
    /// source data, and is skipped.
    pub fn extras_excluding(&self, known: &[&str]) -> Extras {
        self.frame
            .columns
            .iter()
            .enumerate()
            .filter(|(_, column)| !known.contains(&column.as_str()))
            .filter_map(|(ci, column)| {
                let cell = self.frame.data.get(self.i).and_then(|r| r.get(ci))?;
                (!cell.is_null()).then(|| (column.clone(), cell.clone()))
            })
            .collect()
    }
}

/// The written `geo` cell: pandapower 3 stores a GeoJSON Point string per
/// bus, null when the bus has no location. A non-finite coordinate has no
/// GeoJSON representation and writes null too. The fixed shape is formatted
/// directly; a `Value` tree per bus would be needless churn.
fn write_bus_geo(location: Option<crate::geo::Location>) -> Value {
    match location {
        Some(location) if location.x.is_finite() && location.y.is_finite() => {
            Value::String(format!(
                r#"{{"type": "Point", "coordinates": [{}, {}]}}"#,
                location.x, location.y
            ))
        }
        _ => Value::Null,
    }
}

/// The bus `geo` cell: a GeoJSON Point, serialized as a string (pandapower 3)
/// or carried as an object. Anything else (null, LineStrings, malformed
/// JSON) reads as no location.
pub fn read_bus_geo(cell: Option<&Value>) -> Option<crate::geo::Location> {
    let cell = cell?;
    let owned;
    let geometry = match cell {
        Value::String(text) => {
            owned = serde_json::from_str::<Value>(text).ok()?;
            &owned
        }
        Value::Object(_) => cell,
        _ => return None,
    };
    if geometry.get("type").and_then(Value::as_str) != Some("Point") {
        return None;
    }
    let coordinates = geometry.get("coordinates")?.as_array()?;
    let x = coordinates.first().and_then(value_f64)?;
    let y = coordinates.get(1).and_then(value_f64)?;
    (x.is_finite() && y.is_finite()).then_some(crate::geo::Location { x, y, kind: None })
}

/// The `_object` network map of a `pandapowerNet` document. pandapower
/// writes it as a JSON object or as a JSON string holding one.
pub fn network_object(content: &str) -> Result<Map<String, Value>> {
    let root: Value = serde_json::from_str(content).map_err(|e| bad(e.to_string()))?;
    let Value::Object(mut root) = root else {
        return Err(bad("top level is not a JSON object"));
    };
    if root.get("_class").and_then(Value::as_str) != Some("pandapowerNet") {
        return Err(bad("top level `_class` is not `pandapowerNet`"));
    }
    match root.remove("_object") {
        Some(Value::Object(obj)) => Ok(obj),
        Some(Value::String(raw)) => match serde_json::from_str::<Value>(&raw) {
            Ok(Value::Object(obj)) => Ok(obj),
            Ok(_) => Err(bad("top level `_object` string is not a network map")),
            Err(e) => Err(bad(format!("top level `_object`: {e}"))),
        },
        Some(_) => Err(bad("top level `_object` is not a network map")),
        None => Err(bad("missing `_object` network map")),
    }
}

/// Whether a pandapower document is a three-phase (`runpp_3ph`) network: its
/// `asymmetric_load`, `asymmetric_sgen` or `res_bus_3ph` table has rows. Text
/// that is not a pandapower document is not one.
pub fn is_three_phase_pandapower(content: &str) -> bool {
    network_object(content).is_ok_and(|obj| has_three_phase_tables(&obj))
}

pub fn has_three_phase_tables(obj: &Map<String, Value>) -> bool {
    ["asymmetric_load", "asymmetric_sgen", "res_bus_3ph"]
        .iter()
        .any(|name| matches!(read_frame(obj, name), Ok(Some(frame)) if !frame.data.is_empty()))
}

pub fn read_frame(root: &Map<String, Value>, name: &str) -> Result<Option<DataFrame>> {
    let Some(v) = root.get(name) else {
        return Ok(None);
    };
    let obj = v
        .as_object()
        .ok_or_else(|| bad(format!("`{name}` table is not a DataFrame object")))?;
    if obj.get("is_multicolumn").and_then(Value::as_bool) == Some(true) {
        return Err(bad(format!(
            "`{name}` table: multi-column frames are unsupported"
        )));
    }
    let raw = obj
        .get("_object")
        .and_then(Value::as_str)
        .ok_or_else(|| bad(format!("`{name}` table missing string `_object`")))?;
    let mut inner: Value =
        serde_json::from_str(raw).map_err(|e| bad(format!("`{name}` table: {e}")))?;
    let inner = inner
        .as_object_mut()
        .ok_or_else(|| bad(format!("`{name}` split payload is not an object")))?;
    let columns = inner
        .get("columns")
        .and_then(Value::as_array)
        .ok_or_else(|| bad(format!("`{name}` split payload missing columns")))?
        .iter()
        .map(|v| {
            v.as_str()
                .map(str::to_string)
                .ok_or_else(|| bad(format!("`{name}` table: column names must be strings")))
        })
        .collect::<Result<Vec<_>>>()?;
    let index = inner
        .get("index")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    // Move the rows out of the inner document instead of cloning each one.
    // The inner DOM is a local parsed from the table's escaped JSON string,
    // so the clone made a third full copy of the largest table (outer DOM
    // text, inner DOM, rows) live at once.
    let Some(Value::Array(raw_data)) = inner.remove("data") else {
        return Err(bad(format!("`{name}` split payload missing data")));
    };
    let mut data = Vec::with_capacity(raw_data.len());
    for (i, row) in raw_data.into_iter().enumerate() {
        match row {
            Value::Array(cells) => {
                if cells.len() != columns.len() {
                    return Err(bad(format!(
                        "`{name}` table: row {i} has {} cells for {} columns",
                        cells.len(),
                        columns.len()
                    )));
                }
                data.push(cells);
            }
            _ => return Err(bad(format!("`{name}` table: row {i} is not an array"))),
        }
    }
    if index.len() != data.len() {
        return Err(bad(format!(
            "`{name}` table: index length {} does not match data length {}",
            index.len(),
            data.len()
        )));
    }
    Ok(Some(DataFrame {
        name: name.to_string(),
        columns,
        index,
        data,
    }))
}

/// The pandapower `poly_cost.et` element-type domain that maps onto powerio's
/// model (gen, ext_grid, and sgen all read as generators). Other `et` values
/// (`load`, `dcline`, `storage`) have no powerio element carrying a cost, so
/// those rows are skipped on read.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug)]
enum CostElement {
    Gen,
    ExtGrid,
    Sgen,
}

impl CostElement {
    fn from_et(et: &str) -> Option<Self> {
        match et {
            "gen" => Some(Self::Gen),
            "ext_grid" => Some(Self::ExtGrid),
            "sgen" => Some(Self::Sgen),
            _ => None,
        }
    }
}

fn read_poly_costs(
    root: &Map<String, Value>,
    warnings: &mut Diagnostics,
) -> Result<BTreeMap<(CostElement, usize), GenCost>> {
    let mut out = BTreeMap::new();
    let Some(frame) = read_frame(root, "poly_cost")? else {
        return Ok(out);
    };
    let mut cq_rows = 0_usize;
    let mut unmapped_rows = 0_usize;
    for row in frame.rows() {
        // The (et, element) key decides which generator owns the cost; a
        // defaulted key would silently attach a cost curve to the wrong
        // element, so both columns are required (the bus_ref standard).
        let et_raw = row.string("et").ok_or_else(|| {
            bad(format!(
                "`poly_cost` row {}: required column `et` is missing",
                row.label()
            ))
        })?;
        let element = row
            .get("element")
            .and_then(|v| {
                value_usize(v).or_else(|| {
                    v.as_f64()
                        .filter(|f| f.fract() == 0.0)
                        .and_then(|f| crate::format::id_from_f64(f, "element").ok())
                })
            })
            .ok_or_else(|| {
                bad(format!(
                    "`poly_cost` row {}: required column `element` is missing or not a non-negative integer in the id range 0..2^63",
                    row.label()
                ))
            })?;
        let Some(et) = CostElement::from_et(&et_raw) else {
            unmapped_rows += 1;
            continue;
        };
        if row.f_or("cq2_eur_per_mvar2", 0.0) != 0.0
            || row.f_or("cq1_eur_per_mvar", 0.0) != 0.0
            || row.f_or("cq0_eur", 0.0) != 0.0
        {
            cq_rows += 1;
        }
        let previous = out.insert(
            (et, element),
            GenCost {
                model: 2,
                startup: 0.0,
                shutdown: 0.0,
                ncost: 3,
                coeffs: vec![
                    row.f_or("cp2_eur_per_mw2", 0.0),
                    row.f_or("cp1_eur_per_mw", 0.0),
                    row.f_or("cp0_eur", 0.0),
                ],
            },
        );
        if previous.is_some() {
            return Err(bad(format!(
                "`poly_cost` row {}: duplicate cost for et `{et_raw}` element {element}",
                row.label()
            )));
        }
    }
    if cq_rows > 0 {
        warnings.push(&codes::READ_PANDAPOWER_FIELD_DROPPED, format!(
            "`poly_cost`: reactive cost coefficients (cq*) nonzero on {cq_rows} rows; only active power costs are read"
        ));
    }
    if unmapped_rows > 0 {
        warnings.push(&codes::READ_PANDAPOWER_TABLE_UNSUPPORTED, format!(
            "`poly_cost`: {unmapped_rows} row(s) skipped; only gen/ext_grid/sgen costs map onto powerio generators"
        ));
    }
    Ok(out)
}

/// Read `pwl_cost` piecewise curves into MATPOWER breakpoint (model 1)
/// curves. pandapower states per range `[p_from, p_to, slope]` marginal
/// costs. The native `costs_from_areas` objective anchors the first cost at
/// the first power times the first slope, then integrates each range.
// The row scan, range validation, and breakpoint accumulation read as one
// sequence.
#[allow(clippy::too_many_lines)]
fn read_pwl_costs(
    root: &Map<String, Value>,
    warnings: &mut Diagnostics,
) -> Result<BTreeMap<(CostElement, usize), GenCost>> {
    let mut out = BTreeMap::new();
    let Some(frame) = read_frame(root, "pwl_cost")? else {
        return Ok(out);
    };
    let mut reactive_rows = 0_usize;
    let mut unmapped_rows = 0_usize;
    let mut malformed_rows = 0_usize;
    for row in frame.rows() {
        let et_raw = row.string("et").ok_or_else(|| {
            bad(format!(
                "`pwl_cost` row {}: required column `et` is missing",
                row.label()
            ))
        })?;
        let element = row
            .get("element")
            .and_then(|v| {
                value_usize(v).or_else(|| {
                    v.as_f64()
                        .filter(|f| f.fract() == 0.0)
                        .and_then(|f| crate::format::id_from_f64(f, "element").ok())
                })
            })
            .ok_or_else(|| {
                bad(format!(
                    "`pwl_cost` row {}: required column `element` is missing or not a non-negative integer in the id range 0..2^63",
                    row.label()
                ))
            })?;
        if row
            .string("power_type")
            .is_some_and(|p| !p.eq_ignore_ascii_case("p"))
        {
            reactive_rows += 1;
            continue;
        }
        let Some(et) = CostElement::from_et(&et_raw) else {
            unmapped_rows += 1;
            continue;
        };
        let ranges: Option<Vec<(f64, f64, f64)>> = row
            .get("points")
            .and_then(Value::as_array)
            .and_then(|points| {
                points
                    .iter()
                    .map(|point| {
                        let triple = point.as_array()?;
                        match triple.as_slice() {
                            [from, to, slope] => {
                                Some((from.as_f64()?, to.as_f64()?, slope.as_f64()?))
                            }
                            _ => None,
                        }
                    })
                    .collect::<Option<Vec<_>>>()
            });
        let Some(ranges) = ranges else {
            malformed_rows += 1;
            continue;
        };
        // Contiguous ascending ranges convert exactly to breakpoints.
        let contiguous = !ranges.is_empty()
            && ranges.iter().all(|(from, to, _)| to > from)
            && ranges
                .windows(2)
                .all(|w| w[1].0.to_bits() == w[0].1.to_bits());
        if !contiguous {
            malformed_rows += 1;
            continue;
        }
        let mut coeffs = Vec::with_capacity((ranges.len() + 1) * 2);
        let mut level = ranges[0].0 * ranges[0].2;
        coeffs.extend([ranges[0].0, level]);
        for (from, to, slope) in &ranges {
            level += slope * (to - from);
            coeffs.extend([*to, level]);
        }
        let curve = GenCost {
            model: 1,
            startup: 0.0,
            shutdown: 0.0,
            ncost: ranges.len() + 1,
            coeffs,
        };
        if out.insert((et, element), curve).is_some() {
            return Err(bad(format!(
                "`pwl_cost` row {}: duplicate cost for et `{et_raw}` element {element}",
                row.label()
            )));
        }
    }
    if reactive_rows > 0 {
        warnings.push(&codes::READ_PANDAPOWER_FIELD_DROPPED, format!(
            "`pwl_cost`: {reactive_rows} reactive power row(s) skipped; only active power costs are read"
        ));
    }
    if unmapped_rows > 0 {
        warnings.push(&codes::READ_PANDAPOWER_TABLE_UNSUPPORTED, format!(
            "`pwl_cost`: {unmapped_rows} row(s) skipped; only gen/ext_grid/sgen costs map onto powerio generators"
        ));
    }
    if malformed_rows > 0 {
        warnings.push(&codes::READ_PANDAPOWER_FIELD_DROPPED, format!(
            "`pwl_cost`: {malformed_rows} row(s) with missing, noncontiguous, or nonincreasing points skipped"
        ));
    }
    Ok(out)
}

/// Resolve a bus reference cell strictly: a missing, negative, fractional, or
/// unknown value is an error, never a default. Float encoded integers are
/// accepted (pandas dtype maps make bus columns float64 routinely).
fn bus_ref(
    table: &str,
    row: &Row<'_>,
    key: &str,
    bus_of_pp: &HashMap<usize, BusId>,
) -> Result<BusId> {
    let label = row.label();
    let cell = match row.get(key) {
        None | Some(Value::Null) => {
            return Err(bad(format!(
                "`{table}` row {label}: missing bus reference `{key}`"
            )));
        }
        Some(v) => v,
    };
    let idx = decode_bus_index(cell).map_err(|e| match e {
        BusRefError::Negative => bad(format!(
            "`{table}` row {label}: bus reference `{key}` is negative ({})",
            value_repr(cell)
        )),
        BusRefError::NotInteger => bad(format!(
            "`{table}` row {label}: bus reference `{key}` is not an integer (`{}`)",
            value_repr(cell)
        )),
        BusRefError::OutOfRange => bad(format!(
            "`{table}` row {label}: bus reference `{key}` is outside the id range 0..2^63 ({})",
            value_repr(cell)
        )),
    })?;
    bus_of_pp.get(&idx).copied().ok_or_else(|| {
        bad(format!(
            "`{table}` row {label}: bus reference `{key}` points to unknown bus {idx}"
        ))
    })
}

enum BusRefError {
    Negative,
    NotInteger,
    OutOfRange,
}

fn decode_bus_index(v: &Value) -> std::result::Result<usize, BusRefError> {
    fn from_f64(f: f64) -> std::result::Result<usize, BusRefError> {
        if f.fract() != 0.0 || !f.is_finite() {
            Err(BusRefError::NotInteger)
        } else if f < 0.0 {
            Err(BusRefError::Negative)
        } else {
            crate::format::id_from_f64(f, "bus").map_err(|_| BusRefError::OutOfRange)
        }
    }
    fn from_u64(u: u64) -> std::result::Result<usize, BusRefError> {
        if u <= BusId::MAX.0 as u64 {
            Ok(u as usize)
        } else {
            Err(BusRefError::OutOfRange)
        }
    }
    match v {
        Value::Number(n) => {
            if let Some(u) = n.as_u64() {
                from_u64(u)
            } else if n.as_i64().is_some() {
                // as_u64 failed, so the integer is negative.
                Err(BusRefError::Negative)
            } else {
                from_f64(n.as_f64().ok_or(BusRefError::NotInteger)?)
            }
        }
        Value::String(s) => {
            let s = s.trim();
            if let Ok(u) = s.parse::<u64>() {
                from_u64(u)
            } else if s.parse::<i64>().is_ok() {
                Err(BusRefError::Negative)
            } else {
                from_f64(s.parse::<f64>().map_err(|_| BusRefError::NotInteger)?)
            }
        }
        _ => Err(BusRefError::NotInteger),
    }
}

/// A cell rendered for an error message: strings verbatim, everything else as
/// its JSON text.
fn value_repr(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        other => other.to_string(),
    }
}

/// The `vn_kv` the writer puts in the file. MATPOWER's IEEE cases carry
/// `base_kv = 0`, which pandapower's ohm-based model divides by; write 1 kV
/// instead and convert impedances on the same 1 kV zbase, so pandapower's
/// `vn² / sn` reconstruction returns the exact per-unit values (warned in
/// `write_pandapower_json`).
fn written_kv(base_kv: f64) -> f64 {
    if base_kv > 0.0 { base_kv } else { 1.0 }
}

fn value_f64(v: &Value) -> Option<f64> {
    match v {
        Value::Number(_) => v.as_f64(),
        // `f64::from_str` accepts "nan"/"inf"/"-infinity"; a string cell must
        // not smuggle a non-finite value into a numeric column that a JSON
        // number could never carry.
        Value::String(s) => s.parse().ok().filter(|f: &f64| f.is_finite()),
        _ => None,
    }
}

/// Every caller reads an id column (pandas index, `zone`, cost `element`), so
/// integer input gets the same [`BusId::MAX`] ceiling the float paths get from
/// [`crate::format::id_from_f64`].
fn value_usize(v: &Value) -> Option<usize> {
    match v {
        Value::Number(_) => v
            .as_u64()
            .filter(|&x| x <= BusId::MAX.0 as u64)
            .map(|x| x as usize),
        Value::String(s) => s.parse().ok().filter(|&x: &usize| x <= BusId::MAX.0),
        _ => None,
    }
}

fn value_bool(v: &Value) -> Option<bool> {
    match v {
        Value::Bool(b) => Some(*b),
        Value::Number(_) => v.as_f64().map(|x| x != 0.0),
        Value::String(s) => match s.to_ascii_lowercase().as_str() {
            "true" => Some(true),
            "false" => Some(false),
            _ => None,
        },
        _ => None,
    }
}

fn bad(message: impl Into<String>) -> Error {
    Error::FormatRead {
        format: FMT,
        message: message.into(),
    }
}

#[cfg(test)]
// Exact float compares are the point: a mapped value deviating from the
// fixture arithmetic means a column was misread. Helpers take `Value` by
// value for `json!` call site ergonomics.
#[allow(clippy::float_cmp, clippy::needless_pass_by_value)]
mod tests {
    #[derive(Debug)]
    struct Parsed {
        network: BalancedNetwork,
        diagnostics: Vec<crate::diagnostics::Diagnostic>,
    }

    impl Parsed {
        fn render_diagnostics(&self) -> Vec<String> {
            crate::diagnostics::render_diagnostics(&self.diagnostics)
        }
    }

    fn parse_pandapower_json(content: &str) -> Result<Parsed> {
        let mut warnings = Diagnostics::new();
        let network = parse_pandapower_source(content, None, &mut warnings)?;
        Ok(Parsed {
            network,
            diagnostics: warnings.into_records(),
        })
    }

    use super::*;
    use serde_json::json;

    /// A split oriented DataFrame the way pandapower `to_json` encodes it.
    fn pp_frame_raw(columns: Value, index: Value, data: Value) -> Value {
        let inner = json!({ "columns": columns, "index": index, "data": data });
        json!({
            "_module": "pandas.core.frame",
            "_class": "DataFrame",
            "_object": serde_json::to_string(&inner).unwrap(),
            "orient": "split",
            "dtype": {},
            "is_multiindex": false,
            "is_multicolumn": false,
        })
    }

    fn pp_frame(columns: &[&str], index: Value, data: Value) -> Value {
        pp_frame_raw(json!(columns), index, data)
    }

    fn pp_net(tables: Vec<(&str, Value)>) -> String {
        let mut object = Map::new();
        object.insert("sn_mva".into(), json!(100.0));
        object.insert("f_hz".into(), json!(50.0));
        for (name, frame) in tables {
            object.insert(name.into(), frame);
        }
        serde_json::to_string(&json!({
            "_module": "pandapower.auxiliary",
            "_class": "pandapowerNet",
            "_object": object,
        }))
        .unwrap()
    }

    /// `bus` table with the given pandas index values, all 110 kV in service.
    /// A series capacitive transformer branch (x < 0, a series capacitor with
    /// a tap) must keep its reactance sign through a write and readback. The
    /// sign rides on `vk_percent`, which the reader already takes back signed;
    /// the writer used to emit the magnitude, and 1/x flipped from a large
    /// negative susceptance to a large positive one with nothing saying so.
    #[test]
    fn a_series_capacitive_transformer_keeps_its_reactance_sign() {
        let mut net = BalancedNetwork::new("sc", 100.0);
        for (id, kv) in [(1, 138.0), (2, 500.0)] {
            let mut bus = crate::network::Bus::new(BusId(id), crate::network::BusType::Pq, 1.0);
            bus.base_kv = kv;
            net.buses_mut().push(bus);
        }
        net.buses_mut()[0].kind = crate::network::BusType::Ref;
        let mut br = Branch::new(BusId(1), BusId(2), 0.00044, -0.00422);
        br.tap = 1.06772;
        net.branches_mut().push(br);

        let conv = write_pandapower_json(&net);
        assert!(
            conv.render_diagnostics()
                .iter()
                .any(|w| w.contains("negative vk_percent")),
            "the nonstandard spelling must be declared: {:?}",
            conv.render_diagnostics()
        );
        let back = parse_pandapower_json(&conv.text).unwrap().network;
        let b = &back.branches()[0];
        assert!(
            b.x < 0.0,
            "the reactance sign must survive the round trip, got x = {}",
            b.x
        );
        assert!((b.x - -0.00422).abs() < 1e-9, "got x = {}", b.x);
        assert!((b.r - 0.00044).abs() < 1e-9, "got r = {}", b.r);
    }

    fn bus_table(indices: Value) -> (&'static str, Value) {
        let n = indices.as_array().unwrap().len();
        let data: Vec<Value> = (0..n).map(|_| json!([null, 110.0, true])).collect();
        (
            "bus",
            pp_frame(&["name", "vn_kv", "in_service"], indices, json!(data)),
        )
    }

    fn err(text: &str) -> String {
        parse_pandapower_json(text).unwrap_err().to_string()
    }

    #[test]
    fn bus_ids_shift_pandas_index_by_one() {
        let parsed = parse_pandapower_json(&pp_net(vec![bus_table(json!([0, 1, 2]))])).unwrap();
        let ids: Vec<usize> = parsed.network.buses().iter().map(|b| b.id.0).collect();
        assert_eq!(ids, vec![1, 2, 3]);
    }

    #[test]
    fn bus_results_follow_indices_without_changing_voltage_targets_or_status() {
        let parsed = parse_pandapower_json(&pp_net(vec![
            (
                "bus",
                pp_frame(
                    &["vn_kv", "in_service", "vm_pu", "va_degree"],
                    json!([42, 7, 19]),
                    json!([[110, true, 9, 90], [110, true, 8, 80], [110, false, 7, 70]]),
                ),
            ),
            (
                "gen",
                pp_frame(&["bus", "vm_pu"], json!([5]), json!([[42, 1.05]])),
            ),
            (
                "ext_grid",
                pp_frame(
                    &["bus", "vm_pu", "va_degree"],
                    json!([3]),
                    json!([[7, 1.04, 4.0]]),
                ),
            ),
            (
                "res_bus",
                pp_frame(
                    &["vm_pu", "va_degree"],
                    json!([19, 7, 42]),
                    json!([[0.0, 0.0], [1.02, -3.5], [0.98, 2.5]]),
                ),
            ),
        ]))
        .unwrap();
        let buses = parsed.network.buses();
        assert_eq!((buses[0].vm, buses[0].va), (0.98, 2.5));
        assert_eq!((buses[1].vm, buses[1].va), (1.02, -3.5));
        assert_eq!((buses[2].vm, buses[2].va), (0.0, 0.0));
        assert_eq!(buses[2].kind, BusType::Isolated);
        assert_eq!(parsed.network.generators()[0].vg, 1.05);
        assert_eq!(parsed.network.generators()[1].vg, 1.04);
        assert_eq!(buses[0].extras.get("vm_pu"), Some(&json!(9)));
        assert!(
            !parsed
                .diagnostics
                .iter()
                .any(|d| d.message().contains("res_bus"))
        );
    }

    #[test]
    fn bus_result_gaps_are_reported_without_inventing_finite_results() {
        let parsed = parse_pandapower_json(&pp_net(vec![
            bus_table(json!([2, 8, 10])),
            (
                "res_bus",
                pp_frame(
                    &["vm_pu", "va_degree", "p_mw", "vendor_result"],
                    json!([8, 2, 999]),
                    json!([
                        [null, "NaN", 0, null],
                        [0.97, "inf", 3, "kept in source"],
                        [1, 0, 9, null]
                    ]),
                ),
            ),
        ]))
        .unwrap();
        let buses = parsed.network.buses();
        assert_eq!((buses[0].vm, buses[0].va), (0.97, 0.0));
        assert_eq!((buses[1].vm, buses[1].va), (1.0, 0.0));
        assert_eq!((buses[2].vm, buses[2].va), (1.0, 0.0));
        let messages = parsed.render_diagnostics().join("\n");
        for expected in [
            "`res_bus.vm_pu`: 1 null value(s)",
            "`res_bus.va_degree`: 2 non-numeric or non-finite value(s)",
            "1 row(s) ignored with no matching `bus` index; examples [999]",
            "no row for 1 bus(es)",
            "`res_bus.p_mw`: 2 value(s)",
            "`res_bus.vendor_result`: 1 value(s)",
        ] {
            assert!(messages.contains(expected), "{expected}: {messages}");
        }
    }

    #[test]
    fn unavailable_bus_results_have_bounded_diagnostics() {
        let buses: Vec<_> = (0..100).collect();
        let indices: Vec<_> = (0..200).collect();
        let data = vec![json!([null, null]); indices.len()];
        let parsed = parse_pandapower_json(&pp_net(vec![
            bus_table(json!(buses)),
            (
                "res_bus",
                pp_frame(&["vm_pu", "va_degree"], json!(indices), json!(data)),
            ),
        ]))
        .unwrap();
        let results: Vec<_> = parsed
            .diagnostics
            .iter()
            .filter(|d| d.message().contains("res_bus"))
            .collect();
        assert_eq!(results.len(), 3);
        for finding in results {
            if finding.code() == codes::READ_PANDAPOWER_VALUE_INFERRED.code {
                assert!(finding.message().contains("100 null value(s)"));
                assert!(finding.message().contains("row examples [0, 1, 2]"));
            } else {
                assert!(finding.message().contains("100 row(s) ignored"));
                assert!(finding.message().contains("examples [100, 101, 102]"));
            }
        }
    }

    #[test]
    fn duplicate_bus_result_indices_are_rejected() {
        let error = parse_pandapower_json(&pp_net(vec![
            bus_table(json!([0])),
            (
                "res_bus",
                pp_frame(
                    &["vm_pu", "va_degree"],
                    json!([0, 0]),
                    json!([[1, 0], [0.9, 5]]),
                ),
            ),
        ]))
        .unwrap_err();
        assert!(
            error
                .to_string()
                .contains("`res_bus` table: duplicate index 0")
        );
    }

    #[test]
    fn empty_bus_results_keep_unsolved_defaults_without_result_warnings() {
        let parsed = parse_pandapower_json(&pp_net(vec![
            bus_table(json!([0])),
            (
                "res_bus",
                pp_frame(&["vm_pu", "va_degree"], json!([]), json!([])),
            ),
        ]))
        .unwrap();
        assert_eq!(
            (parsed.network.buses()[0].vm, parsed.network.buses()[0].va),
            (1.0, 0.0)
        );
        assert!(
            !parsed
                .diagnostics
                .iter()
                .any(|d| d.message().contains("res_bus"))
        );
    }

    #[test]
    fn unrecognized_columns_are_preserved_as_extras() {
        // The fidelity policy for handled tables: a column the reader has no
        // model slot for must survive as element extras. Consumed columns and
        // the writer's own slot-less columns (`type`) stay out, and a null
        // cell (pandas' "unset") is not captured.
        let net = pp_net(vec![
            (
                "bus",
                pp_frame(
                    &["name", "vn_kv", "in_service", "type", "vendor_ext", "empty"],
                    json!([0, 1]),
                    json!([
                        [null, 110.0, true, "b", 42.0, null],
                        [null, 110.0, true, "b", null, null]
                    ]),
                ),
            ),
            (
                "trafo",
                pp_frame(
                    &["hv_bus", "lv_bus", "sn_mva", "vk_percent", "vector_group"],
                    json!([0]),
                    json!([[0, 1, 25.0, 12.0, "Dyn"]]),
                ),
            ),
        ]);
        let parsed = parse_pandapower_json(&net).unwrap();
        assert_eq!(
            parsed.network.buses()[0].extras.get("vendor_ext"),
            Some(&json!(42.0))
        );
        assert!(!parsed.network.buses()[0].extras.contains_key("type"));
        assert!(!parsed.network.buses()[0].extras.contains_key("empty"));
        assert!(parsed.network.buses()[1].extras.is_empty());
        assert_eq!(
            parsed.network.branches()[0].extras.get("vector_group"),
            Some(&json!("Dyn"))
        );
    }

    #[test]
    fn top_level_object_may_be_json_encoded_string() {
        let mut root: Value =
            serde_json::from_str(&pp_net(vec![bus_table(json!([0, 1]))])).unwrap();
        let object = root.as_object_mut().unwrap().remove("_object").unwrap();
        root.as_object_mut().unwrap().insert(
            "_object".into(),
            Value::String(serde_json::to_string(&object).unwrap()),
        );

        let parsed = parse_pandapower_json(&root.to_string()).unwrap();

        assert_eq!(parsed.network.buses().len(), 2);
    }

    #[test]
    fn a_three_phase_network_reads_balanced_with_a_warning() {
        for (name, column) in [
            ("asymmetric_load", "p_a_mw"),
            ("asymmetric_sgen", "p_a_mw"),
            ("res_bus_3ph", "vm_a_pu"),
        ] {
            let full = pp_frame(&["bus", column], json!([0]), json!([[0, 0.01]]));
            let text = pp_net(vec![bus_table(json!([0])), (name, full)]);
            assert!(is_three_phase_pandapower(&text), "{name}");
            // 0.12.0 read it, so the balanced reader still does.
            let parsed = parse_pandapower_json(&text).unwrap();
            assert_eq!(parsed.network.buses().len(), 1, "{name}");
            assert!(
                parsed
                    .diagnostics
                    .iter()
                    .any(|d| d.message().contains("three-phase (runpp_3ph) network")),
                "{name}: {:?}",
                parsed.diagnostics
            );

            // A table without rows does not make the network three-phase.
            let empty = pp_frame(&["bus", column], json!([]), json!([]));
            let text = pp_net(vec![bus_table(json!([0])), (name, empty)]);
            assert!(
                !is_three_phase_pandapower(&text),
                "empty {name} must not count"
            );
            assert!(
                parse_pandapower_json(&text).is_ok(),
                "empty {name} must parse"
            );
        }
    }

    #[test]
    fn duplicate_bus_index_errors() {
        let msg = err(&pp_net(vec![bus_table(json!([0, 0]))]));
        assert!(msg.contains("`bus` table: duplicate index 0"), "{msg}");
    }

    #[test]
    fn bus_index_must_be_non_negative_integer() {
        let msg = err(&pp_net(vec![bus_table(json!(["x"]))]));
        assert!(
            msg.contains(
                "`bus` row at position 0: index `x` is not a non-negative integer in the id range"
            ),
            "{msg}"
        );
    }

    fn load_with_bus(bus: Value) -> Vec<(&'static str, Value)> {
        vec![
            bus_table(json!([0, 1])),
            (
                "load",
                pp_frame(&["bus", "p_mw"], json!([0]), json!([[bus, 1.0]])),
            ),
        ]
    }

    #[test]
    fn bus_missing_vn_kv_is_an_error() {
        // vn_kv drives zbase; a default would silently read ohms as per unit.
        let msg = err(&pp_net(vec![(
            "bus",
            pp_frame(&["name", "in_service"], json!([0]), json!([[null, true]])),
        )]));
        assert!(
            msg.contains("`bus` row 0: required column `vn_kv` is missing or not numeric"),
            "{msg}"
        );
        let msg = err(&pp_net(vec![(
            "bus",
            pp_frame(&["vn_kv", "in_service"], json!([0]), json!([[null, true]])),
        )]));
        assert!(
            msg.contains("`bus` row 0: required column `vn_kv` is missing or not numeric"),
            "{msg}"
        );
    }

    #[test]
    fn bus_ref_missing_column() {
        let msg = err(&pp_net(vec![
            bus_table(json!([0])),
            ("load", pp_frame(&["p_mw"], json!([0]), json!([[1.0]]))),
        ]));
        assert!(
            msg.contains("`load` row 0: missing bus reference `bus`"),
            "{msg}"
        );
    }

    #[test]
    fn bus_ref_null_cell() {
        let msg = err(&pp_net(load_with_bus(json!(null))));
        assert!(
            msg.contains("`load` row 0: missing bus reference `bus`"),
            "{msg}"
        );
    }

    #[test]
    fn bus_ref_negative() {
        let msg = err(&pp_net(load_with_bus(json!(-1))));
        assert!(
            msg.contains("`load` row 0: bus reference `bus` is negative (-1)"),
            "{msg}"
        );
    }

    #[test]
    fn bus_ref_fractional() {
        let msg = err(&pp_net(load_with_bus(json!(1.5))));
        assert!(
            msg.contains("`load` row 0: bus reference `bus` is not an integer (`1.5`)"),
            "{msg}"
        );
    }

    #[test]
    fn bus_ref_unparsable_string() {
        let msg = err(&pp_net(load_with_bus(json!("abc"))));
        assert!(
            msg.contains("`load` row 0: bus reference `bus` is not an integer (`abc`)"),
            "{msg}"
        );
    }

    #[test]
    fn bus_ref_unknown_bus() {
        let msg = err(&pp_net(load_with_bus(json!(7))));
        assert!(
            msg.contains("`load` row 0: bus reference `bus` points to unknown bus 7"),
            "{msg}"
        );
    }

    #[test]
    fn bus_ref_accepts_float_encoded_integer() {
        let parsed = parse_pandapower_json(&pp_net(load_with_bus(json!(1.0)))).unwrap();
        assert_eq!(parsed.network.loads()[0].bus, BusId(2));
    }

    #[test]
    fn read_frame_rejects_non_string_columns() {
        let frame = pp_frame_raw(json!([1, 2]), json!([0]), json!([[1.0, 2.0]]));
        let msg = err(&pp_net(vec![("bus", frame)]));
        assert!(
            msg.contains("`bus` table: column names must be strings"),
            "{msg}"
        );
    }

    #[test]
    fn read_frame_rejects_multicolumn() {
        let (_, mut frame) = bus_table(json!([0]));
        frame["is_multicolumn"] = json!(true);
        let msg = err(&pp_net(vec![("bus", frame)]));
        assert!(
            msg.contains("`bus` table: multi-column frames are unsupported"),
            "{msg}"
        );
    }

    #[test]
    fn read_frame_rejects_non_array_row() {
        let frame = pp_frame(&["vn_kv"], json!([0]), json!([42]));
        let msg = err(&pp_net(vec![("bus", frame)]));
        assert!(msg.contains("`bus` table: row 0 is not an array"), "{msg}");
    }

    #[test]
    fn read_frame_rejects_row_column_length_mismatch() {
        // Reject malformed row shape before field decoding: otherwise reader defaults such as
        // a zero-MW load when the row simply omitted its declared p/q cells.
        let frame = pp_frame(&["bus", "p_mw", "q_mvar"], json!([0]), json!([[0, 10.0]]));
        let msg = err(&pp_net(vec![bus_table(json!([0])), ("load", frame)]));
        assert!(
            msg.contains("`load` table: row 0 has 2 cells for 3 columns"),
            "{msg}"
        );
    }

    #[test]
    fn read_frame_rejects_overlong_row() {
        let frame = pp_frame(&["bus", "p_mw"], json!([0]), json!([[0, 10.0, 2.0]]));
        let msg = err(&pp_net(vec![bus_table(json!([0])), ("load", frame)]));
        assert!(
            msg.contains("`load` table: row 0 has 3 cells for 2 columns"),
            "{msg}"
        );
    }

    #[test]
    fn malformed_unmapped_table_is_not_silently_ignored() {
        // Unknown DataFrames are still parsed before a warning is emitted.
        // A malformed row must not disappear merely because its table is unmapped.
        let frame = pp_frame(&["bus", "x_l_ohm"], json!([0]), json!([[0]]));
        let msg = err(&pp_net(vec![bus_table(json!([0])), ("svc", frame)]));
        assert!(
            msg.contains("`svc` table: row 0 has 1 cells for 2 columns"),
            "{msg}"
        );
    }

    #[test]
    fn read_frame_rejects_index_data_length_mismatch() {
        let frame = pp_frame(&["vn_kv"], json!([0]), json!([[110.0], [110.0]]));
        let msg = err(&pp_net(vec![("bus", frame)]));
        assert!(
            msg.contains("`bus` table: index length 1 does not match data length 2"),
            "{msg}"
        );
    }

    #[test]
    fn sgen_reads_as_pq_generator() {
        let parsed = parse_pandapower_json(&pp_net(vec![
            bus_table(json!([0])),
            (
                "sgen",
                pp_frame(
                    &["bus", "p_mw", "q_mvar", "scaling", "in_service"],
                    json!([0]),
                    json!([[0, 10.0, 2.0, 0.5, true]]),
                ),
            ),
        ]))
        .unwrap();
        let net = &parsed.network;
        assert_eq!(net.generators().len(), 1);
        let g = &net.generators()[0];
        assert_eq!(g.bus, BusId(1));
        assert_eq!(g.pg, 5.0);
        assert_eq!(g.qg, 1.0);
        assert_eq!(g.pmax, 10.0);
        assert_eq!(g.pmin, 0.0);
        assert_eq!(g.qmax, f64::INFINITY);
        assert_eq!(g.qmin, f64::NEG_INFINITY);
        assert_eq!(g.vg, 1.0);
        assert_eq!(g.mbase, 100.0);
        // sgen is a PQ injection: the bus kind stays untouched.
        assert_eq!(net.buses()[0].kind, BusType::Pq);
    }

    #[test]
    fn storage_maps_soc_and_ratings() {
        let parsed = parse_pandapower_json(&pp_net(vec![
            bus_table(json!([0])),
            (
                "storage",
                pp_frame(
                    &[
                        "bus",
                        "p_mw",
                        "q_mvar",
                        "scaling",
                        "min_e_mwh",
                        "max_e_mwh",
                        "soc_percent",
                        "max_p_mw",
                        "min_p_mw",
                        "sn_mva",
                        "min_q_mvar",
                        "max_q_mvar",
                        "in_service",
                    ],
                    json!([0]),
                    json!([[
                        0, 2.0, 0.5, 1.0, 10.0, 50.0, 25.0, 4.0, -3.0, 6.0, -1.0, 1.0, true
                    ]]),
                ),
            ),
        ]))
        .unwrap();
        let st = &parsed.network.storage()[0];
        assert_eq!(st.bus, BusId(1));
        assert_eq!(st.ps, 2.0);
        assert_eq!(st.qs, 0.5);
        assert_eq!(st.energy, 10.0 + (50.0 - 10.0) * 25.0 / 100.0);
        assert_eq!(st.energy_rating, 50.0);
        assert_eq!(st.charge_rating, 4.0);
        assert_eq!(st.discharge_rating, 3.0);
        assert_eq!(st.thermal_rating, 6.0);
        assert_eq!(st.qmin, -1.0);
        assert_eq!(st.qmax, 1.0);
        assert_eq!(st.charge_efficiency, 1.0);
        assert_eq!(st.discharge_efficiency, 1.0);
        assert_eq!(st.r, 0.0);
        assert_eq!(st.x, 0.0);
    }

    #[test]
    fn storage_rating_fallbacks() {
        let parsed = parse_pandapower_json(&pp_net(vec![
            bus_table(json!([0])),
            (
                "storage",
                pp_frame(
                    &["bus", "p_mw", "max_e_mwh"],
                    json!([0]),
                    json!([[0, -2.5, 8.0]]),
                ),
            ),
        ]))
        .unwrap();
        let st = &parsed.network.storage()[0];
        assert_eq!(st.charge_rating, 2.5);
        assert_eq!(st.discharge_rating, 2.5);
        assert_eq!(st.thermal_rating, 2.5);
        assert_eq!(st.energy, 8.0 * 0.0 / 100.0);
    }

    #[test]
    fn dcline_maps_to_hvdc() {
        let parsed = parse_pandapower_json(&pp_net(vec![
            bus_table(json!([0, 1])),
            (
                "dcline",
                pp_frame(
                    &[
                        "from_bus",
                        "to_bus",
                        "p_mw",
                        "loss_mw",
                        "loss_percent",
                        "vm_from_pu",
                        "vm_to_pu",
                        "max_p_mw",
                        "min_q_from_mvar",
                        "max_q_from_mvar",
                        "min_q_to_mvar",
                        "max_q_to_mvar",
                        "in_service",
                    ],
                    json!([0]),
                    json!([[
                        0, 1, 2.0, 0.05, 1.0, 1.01, 1.0, 3.0, -1.0, 1.0, -2.0, 2.0, true
                    ]]),
                ),
            ),
        ]))
        .unwrap();
        let d = &parsed.network.hvdc()[0];
        assert_eq!(d.from, BusId(1));
        assert_eq!(d.to, BusId(2));
        assert_eq!(d.pf, 2.0);
        assert_eq!(d.pt, 2.0 - 0.05 - 2.0 * 1.0 / 100.0);
        assert_eq!(d.loss0, 0.05);
        assert_eq!(d.loss1, 0.01);
        assert_eq!(d.vf, 1.01);
        assert_eq!(d.vt, 1.0);
        assert_eq!(d.pmin, 0.0);
        assert_eq!(d.pmax, 3.0);
        assert_eq!((d.qminf, d.qmaxf), (-1.0, 1.0));
        assert_eq!((d.qmint, d.qmaxt), (-2.0, 2.0));
        assert_eq!((d.qf, d.qt), (0.0, 0.0));
    }

    fn dcline_source(transfer: f64, percentage: f64, base: f64) -> String {
        let mut object: Value = serde_json::from_str(&pp_net(vec![
            bus_table(json!([0, 1])),
            (
                "ext_grid",
                pp_frame(&["bus", "vm_pu"], json!([0]), json!([[0, 1.01]])),
            ),
            (
                "line",
                pp_frame(
                    &[
                        "from_bus",
                        "to_bus",
                        "length_km",
                        "r_ohm_per_km",
                        "x_ohm_per_km",
                    ],
                    json!([0]),
                    json!([[0, 1, 1.0, 0.1, 0.2]]),
                ),
            ),
            (
                "dcline",
                pp_frame(
                    &[
                        "from_bus",
                        "to_bus",
                        "p_mw",
                        "loss_mw",
                        "loss_percent",
                        "max_p_mw",
                        "vm_from_pu",
                        "vm_to_pu",
                        "min_q_from_mvar",
                        "max_q_from_mvar",
                        "min_q_to_mvar",
                        "max_q_to_mvar",
                    ],
                    json!([0]),
                    json!([[
                        0, 1, transfer, 1.0, percentage, 200.0, 1.01, 0.99, -7.0, 8.0, -9.0, 10.0
                    ]]),
                ),
            ),
        ]))
        .unwrap();
        object["_object"]["sn_mva"] = json!(base);
        object.to_string()
    }

    #[test]
    fn dcline_follows_native_direction_and_bus_injections() {
        for base in [1.0, 100.0] {
            for (transfer, pf, pt, bounds) in [
                (100.0, 100.0, 97.0, (0.0, 200.0)),
                (-100.0, -97.0, -100.0, (-200.0, 0.0)),
                (0.0, 1.0, 0.0, (-200.0, 0.0)),
                (-0.5, 0.51, -0.5, (-200.0, 0.0)),
            ] {
                let parsed = parse_pandapower_json(&dcline_source(transfer, 2.0, base)).unwrap();
                assert!(
                    parsed
                        .render_diagnostics()
                        .iter()
                        .any(|s| s.contains("native OPF"))
                );
                let raw = &parsed.network;
                let fresh = write_pandapower_json(raw);
                let restored = parse_pandapower_json(&fresh.text).unwrap().network;
                for net in [raw, &restored] {
                    let d = &net.hvdc()[0];
                    assert_eq!((d.from, d.to), (BusId(1), BusId(2)));
                    assert_eq!((d.vf, d.vt), (1.01, 0.99));
                    assert_eq!(
                        (d.qminf, d.qmaxf, d.qmint, d.qmaxt),
                        (-7.0, 8.0, -9.0, 10.0)
                    );
                    assert_eq!((d.pmin, d.pmax), bounds);
                    for (network, scale) in [(net, 1.0), (&net.to_normalized().unwrap(), base)] {
                        let line = &network.hvdc()[0];
                        assert!(line.pt_matches_loss_model(1e-10));
                        let view = crate::IndexedNetwork::new(network);
                        let from = view.bus_index(line.from).unwrap();
                        let to = view.bus_index(line.to).unwrap();
                        assert!((view.p_hvdc()[from] * scale + pf).abs() < 1e-10);
                        assert!((view.p_hvdc()[to] * scale - pt).abs() < 1e-10);
                    }
                }
            }
        }
    }

    #[test]
    fn dcline_diagnoses_a_singular_reverse_law_and_preserves_the_point() {
        for percent in [100.0, 110.0] {
            let parsed = parse_pandapower_json(&dcline_source(-100.0, percent, 100.0)).unwrap();
            assert!(
                parsed
                    .render_diagnostics()
                    .iter()
                    .any(|s| s.contains("cannot be inverted"))
            );
            let line = &parsed.network.hvdc()[0];
            assert!((line.pf - (percent - 99.0)).abs() < 1e-10);
            assert_eq!(line.pt, -100.0);
            assert!(line.pt_matches_loss_model(1e-10));
            let fresh = write_pandapower_json(&parsed.network);
            let restored = parse_pandapower_json(&fresh.text).unwrap();
            let back = &restored.network.hvdc()[0];
            assert!((line.pf - back.pf).abs() < 1e-10);
            assert_eq!(line.pt, back.pt);
        }
    }

    #[test]
    fn dcline_preserves_an_idle_forward_cap_and_reports_native_direction() {
        let mut line = Hvdc::new(BusId(1), BusId(2));
        line.pmin = 1.0;
        line.pmax = 10.0;
        let mut diagnostics = Diagnostics::new();
        let (transfer, _, _, cap) = dcline_parameters(&line, &mut diagnostics);
        assert_eq!((transfer, cap), (0.0, 10.0));
        assert!(
            diagnostics
                .into_records()
                .iter()
                .any(|d| d.code() == "EMIT.PANDAPOWER.FIELD_DROPPED")
        );
    }

    #[test]
    fn dcline_defaults() {
        let parsed = parse_pandapower_json(&pp_net(vec![
            bus_table(json!([0, 1])),
            (
                "dcline",
                pp_frame(
                    &["from_bus", "to_bus", "p_mw"],
                    json!([0]),
                    json!([[0, 1, 5.0]]),
                ),
            ),
        ]))
        .unwrap();
        let d = &parsed.network.hvdc()[0];
        assert_eq!(d.pt, 5.0);
        assert_eq!((d.vf, d.vt), (1.0, 1.0));
        assert_eq!(d.pmax, f64::INFINITY);
        assert_eq!(d.qminf, f64::NEG_INFINITY);
        assert_eq!(d.qmaxt, f64::INFINITY);
        assert!(d.in_service);
    }

    #[test]
    fn line_parallel_scales_impedance_and_rating() {
        let parsed = parse_pandapower_json(&pp_net(vec![
            bus_table(json!([0, 1])),
            (
                "line",
                pp_frame(
                    &[
                        "from_bus",
                        "to_bus",
                        "length_km",
                        "r_ohm_per_km",
                        "x_ohm_per_km",
                        "c_nf_per_km",
                        "max_i_ka",
                        "parallel",
                    ],
                    json!([0]),
                    json!([[0, 1, 4.0, 1.0, 2.0, 100.0, 0.5, 2.0]]),
                ),
            ),
        ]))
        .unwrap();
        // length_km = 4 scales r/x and the charging b (pandapower build_branch
        // multiplies c_nf_per_km by the line length).
        let br = &parsed.network.branches()[0];
        let zb = 110.0 * 110.0 / 100.0;
        assert!((br.r - 1.0 * 4.0 / zb / 2.0).abs() < 1e-12);
        assert!((br.x - 2.0 * 4.0 / zb / 2.0).abs() < 1e-12);
        let b = 100.0e-9 * 4.0 * 2.0 * std::f64::consts::PI * 50.0 * zb * 2.0;
        assert!((br.b - b).abs() < 1e-12);
        assert!((br.rate_a - 0.5 * 110.0 * 3.0_f64.sqrt() * 2.0).abs() < 1e-9);
    }

    fn trafo_net(columns: &[&str], row: Value) -> String {
        pp_net(vec![
            bus_table(json!([0, 1])),
            ("trafo", pp_frame(columns, json!([0]), json!([row]))),
        ])
    }

    #[test]
    fn trafo_parallel_scales_impedance_and_rating() {
        let parsed = parse_pandapower_json(&trafo_net(
            &[
                "hv_bus",
                "lv_bus",
                "sn_mva",
                "vk_percent",
                "vkr_percent",
                "parallel",
            ],
            json!([0, 1, 50.0, 10.0, 4.0, 2.0]),
        ))
        .unwrap();
        let br = &parsed.network.branches()[0];
        let r0: f64 = 4.0 * 100.0 / (50.0 * 100.0);
        let z0: f64 = 10.0 * 100.0 / (50.0 * 100.0);
        let x0 = (z0 * z0 - r0 * r0).sqrt();
        assert!((br.r - r0 / 2.0).abs() < 1e-12);
        assert!((br.x - x0 / 2.0).abs() < 1e-12);
        assert_eq!(br.rate_a, (100.0));
    }

    #[test]
    fn trafo_tap_uses_neutral_offset() {
        let parsed = parse_pandapower_json(&trafo_net(
            &[
                "hv_bus",
                "lv_bus",
                "vk_percent",
                "tap_neutral",
                "tap_pos",
                "tap_step_percent",
            ],
            json!([0, 1, 10.0, 1.0, 3.0, 2.0]),
        ))
        .unwrap();
        let br = &parsed.network.branches()[0];
        assert!((br.tap - 1.04).abs() < 1e-12);
    }

    #[test]
    fn trafo_without_tap_columns_keeps_tap_one() {
        let parsed = parse_pandapower_json(&trafo_net(
            &["hv_bus", "lv_bus", "vk_percent"],
            json!([0, 1, 10.0]),
        ))
        .unwrap();
        assert_eq!(parsed.network.branches()[0].tap, 1.0);
    }

    #[test]
    fn trafo_lv_tap_adjusts_ratio_and_impedance() {
        // An lv side tap divides the ppc ratio and refers the impedance
        // through (vn_trafo_lv / vn_bus_lv)^2, exactly as pandapower does.
        let parsed = parse_pandapower_json(&trafo_net(
            &[
                "hv_bus",
                "lv_bus",
                "vk_percent",
                "tap_side",
                "tap_pos",
                "tap_step_percent",
            ],
            json!([0, 1, 10.0, "LV", 3.0, 2.0]),
        ))
        .unwrap();
        let br = &parsed.network.branches()[0];
        assert!((br.tap - 1.0 / 1.06).abs() < 1e-12);
        assert!((br.x - 0.1 * 1.06 * 1.06).abs() < 1e-12);
        assert!(
            !parsed
                .render_diagnostics()
                .iter()
                .any(|w| w.contains("tap")),
            "{:?}",
            parsed.render_diagnostics()
        );
    }

    const TAP_COLUMNS: [&str; 6] = [
        "hv_bus",
        "lv_bus",
        "vk_percent",
        "tap_pos",
        "tap_step_percent",
        "tap_changer_type",
    ];

    #[test]
    fn trafo_null_tap_changer_type_deactivates_tap() {
        // pandapower >= 3.0 ignores the tap columns when tap_changer_type is
        // null; the tap is simply inactive, so no warning either.
        let parsed = parse_pandapower_json(&trafo_net(
            &TAP_COLUMNS,
            json!([0, 1, 10.0, 3.0, 2.0, null]),
        ))
        .unwrap();
        assert_eq!(parsed.network.branches()[0].tap, 1.0);
        assert!(
            !parsed
                .render_diagnostics()
                .iter()
                .any(|w| w.contains("tap")),
            "{:?}",
            parsed.render_diagnostics()
        );
    }

    #[test]
    fn trafo_ratio_tap_changer_applies_tap() {
        let parsed = parse_pandapower_json(&trafo_net(
            &TAP_COLUMNS,
            json!([0, 1, 10.0, 3.0, 2.0, "Ratio"]),
        ))
        .unwrap();
        assert!((parsed.network.branches()[0].tap - 1.06).abs() < 1e-12);
    }

    #[test]
    fn trafo_ideal_tap_changer_becomes_phase_shift() {
        // An ideal changer with only tap_step_percent set shifts the angle by
        // 2*asin(diff*step/200) degrees (pandapower _calc_tap_from_dataframe).
        let parsed = parse_pandapower_json(&trafo_net(
            &TAP_COLUMNS,
            json!([0, 1, 10.0, 3.0, 2.0, "Ideal"]),
        ))
        .unwrap();
        let br = &parsed.network.branches()[0];
        assert_eq!(br.tap, 1.0);
        let want = 2.0 * (3.0 * 2.0 / 200.0_f64).asin().to_degrees();
        assert!((br.shift - want).abs() < 1e-12, "{}", br.shift);
    }

    #[test]
    fn trafo_ideal_tap_changer_with_degrees_shifts_by_step() {
        let parsed = parse_pandapower_json(&trafo_net(
            &[
                "hv_bus",
                "lv_bus",
                "vk_percent",
                "tap_pos",
                "tap_step_degree",
                "tap_changer_type",
            ],
            json!([0, 1, 10.0, 2.0, 1.5, "Ideal"]),
        ))
        .unwrap();
        let br = &parsed.network.branches()[0];
        assert_eq!(br.tap, 1.0);
        assert!((br.shift - 3.0).abs() < 1e-12, "{}", br.shift);
    }

    #[test]
    fn trafo_tap_phase_shifter_bool_becomes_phase_shift() {
        // pandapower 2.x gated ideal phase shifters on a bool instead.
        let parsed = parse_pandapower_json(&trafo_net(
            &[
                "hv_bus",
                "lv_bus",
                "vk_percent",
                "tap_pos",
                "tap_step_percent",
                "tap_phase_shifter",
            ],
            json!([0, 1, 10.0, 3.0, 2.0, true]),
        ))
        .unwrap();
        let br = &parsed.network.branches()[0];
        assert_eq!(br.tap, 1.0);
        let want = 2.0 * (3.0 * 2.0 / 200.0_f64).asin().to_degrees();
        assert!((br.shift - want).abs() < 1e-12, "{}", br.shift);
    }

    #[test]
    fn trafo_tabular_tap_changer_ignored_with_warning() {
        let parsed = parse_pandapower_json(&trafo_net(
            &TAP_COLUMNS,
            json!([0, 1, 10.0, 3.0, 2.0, "Tabular"]),
        ))
        .unwrap();
        assert_eq!(parsed.network.branches()[0].tap, 1.0);
        assert!(
            parsed.diagnostics.iter().any(|d| d.message()
                == "`trafo`: 1 row(s) have a tabular or unrecognized tap changer; those taps were ignored"),
            "{:?}",
            parsed.render_diagnostics()
        );
    }

    #[test]
    fn sixty_hz_file_scales_line_charging() {
        let mut object = Map::new();
        object.insert("sn_mva".into(), json!(100.0));
        object.insert("f_hz".into(), json!(60.0));
        let (k, v) = bus_table(json!([0, 1]));
        object.insert(k.into(), v);
        object.insert(
            "line".into(),
            pp_frame(
                &["from_bus", "to_bus", "c_nf_per_km", "length_km"],
                json!([0]),
                json!([[0, 1, 100.0, 1.0]]),
            ),
        );
        let text = serde_json::to_string(&json!({
            "_module": "pandapower.auxiliary",
            "_class": "pandapowerNet",
            "_object": object,
        }))
        .unwrap();
        let parsed = parse_pandapower_json(&text).unwrap();
        let zb = 110.0 * 110.0 / 100.0;
        let want = 100.0e-9 * 2.0 * std::f64::consts::PI * 60.0 * zb;
        assert!((parsed.network.branches()[0].b - want).abs() < 1e-15);
    }

    #[test]
    fn only_online_voltage_controllers_determine_bus_types() {
        let parsed = parse_pandapower_json(&pp_net(vec![
            (
                "bus",
                pp_frame(
                    &["vn_kv", "in_service"],
                    json!([0, 1, 2, 3, 4]),
                    json!([
                        [110, true],
                        [110, true],
                        [110, true],
                        [110, true],
                        [110, false]
                    ]),
                ),
            ),
            (
                "gen",
                pp_frame(
                    &["bus", "slack", "in_service"],
                    json!([0, 1, 2, 3]),
                    json!([
                        [1, true, false],
                        [2, false, false],
                        [3, false, true],
                        [4, true, true]
                    ]),
                ),
            ),
            (
                "ext_grid",
                pp_frame(
                    &["bus", "in_service"],
                    json!([0, 1, 2]),
                    json!([[0, true], [2, false], [3, false]]),
                ),
            ),
        ]))
        .unwrap();
        let net = &parsed.network;
        assert_eq!(
            net.buses().iter().map(|b| b.kind).collect::<Vec<_>>(),
            [
                BusType::Ref,
                BusType::Pq,
                BusType::Pq,
                BusType::Pv,
                BusType::Isolated
            ]
        );
        assert_eq!(
            net.generators()
                .iter()
                .map(|g| g.in_service)
                .collect::<Vec<_>>(),
            [false, false, true, true, true, false, false]
        );
    }

    #[test]
    fn online_slack_and_pv_order_does_not_change_reference_coverage() {
        for first in [true, false] {
            let parsed = parse_pandapower_json(&pp_net(vec![
                bus_table(json!([0])),
                (
                    "gen",
                    pp_frame(
                        &["bus", "slack"],
                        json!([0, 1]),
                        json!([[0, first], [0, !first]]),
                    ),
                ),
            ]))
            .unwrap();
            assert_eq!(parsed.network.buses()[0].kind, BusType::Ref);
            crate::IndexedNetwork::new(&parsed.network)
                .check_reference_coverage()
                .unwrap();
        }
    }

    #[test]
    fn out_of_service_bus_round_trips_as_isolated() {
        let parsed = parse_pandapower_json(&pp_net(vec![(
            "bus",
            pp_frame(
                &["name", "vn_kv", "in_service"],
                json!([0, 1]),
                json!([[null, 110.0, true], [null, 110.0, false]]),
            ),
        )]))
        .unwrap();
        assert_eq!(parsed.network.buses()[1].kind, BusType::Isolated);
        let conv = write_pandapower_json(&parsed.network);
        let bus = written_frame(&conv.text, "bus");
        assert_eq!(col(&bus, "in_service"), vec![json!(true), json!(false)]);
    }

    #[test]
    fn shunt_vn_kv_scales_power_by_voltage_ratio() {
        // A 10 kV rated shunt on a 110 kV bus: pandapower scales the power by
        // (bus_kv / vn_kv)^2 (_calc_shunts_and_add_on_ppc).
        let parsed = parse_pandapower_json(&pp_net(vec![
            bus_table(json!([0])),
            (
                "shunt",
                pp_frame(
                    &["bus", "p_mw", "q_mvar", "vn_kv"],
                    json!([0]),
                    json!([[0, 2.0, 5.0, 10.0]]),
                ),
            ),
        ]))
        .unwrap();
        let s = &parsed.network.shunts()[0];
        let ratio = (110.0_f64 / 10.0).powi(2);
        assert!((s.g - 2.0 * ratio).abs() < 1e-9);
        assert!((s.b + 5.0 * ratio).abs() < 1e-9);
    }

    #[test]
    fn unknown_nonempty_table_warns() {
        let frame = pp_frame(&["bus", "x_l_ohm"], json!([0]), json!([[0, 1.0]]));
        let parsed =
            parse_pandapower_json(&pp_net(vec![bus_table(json!([0])), ("svc", frame)])).unwrap();
        assert!(
            parsed
                .diagnostics
                .iter()
                .any(|d| d.message() == "`svc` table ignored (1 rows): not mapped"),
            "{:?}",
            parsed.render_diagnostics()
        );
    }

    #[test]
    fn poly_cost_missing_element_is_an_error() {
        let msg = err(&pp_net(vec![
            bus_table(json!([0])),
            (
                "gen",
                pp_frame(&["bus", "p_mw"], json!([0]), json!([[0, 1.0]])),
            ),
            (
                "poly_cost",
                pp_frame(&["et", "cp1_eur_per_mw"], json!([0]), json!([["gen", 3.0]])),
            ),
        ]));
        assert!(
            msg.contains("`poly_cost` row 0: required column `element` is missing"),
            "{msg}"
        );
    }

    #[test]
    fn writer_does_not_warn_on_finite_loads() {
        // load `sn_mva` is null on purpose (pandapower's default is NaN);
        // a network of finite loads must not trip the non-finite warning.
        let mut net = test_net(vec![test_bus(1, BusType::Ref)]);
        net.loads_mut().push(Load {
            bus: BusId(1),
            p: 1.0,
            q: 0.5,
            voltage_model: None,
            in_service: true,
            uid: None,
            extras: Extras::default(),
        });
        let conv = write_pandapower_json(&net);
        assert!(
            !conv
                .render_diagnostics()
                .iter()
                .any(|w| w.contains("non-finite")),
            "{:?}",
            conv.render_diagnostics()
        );
    }

    #[test]
    fn writer_warns_on_non_finite_values() {
        let mut net = test_net(vec![test_bus(1, BusType::Ref)]);
        let mut g = test_gen(1, None);
        g.qmax = f64::INFINITY;
        g.qmin = f64::NEG_INFINITY;
        net.generators_mut().push(g);
        let conv = write_pandapower_json(&net);
        assert!(
            conv.diagnostics.iter().any(|d| d.message()
                == "`gen`: non-finite value(s) written as null in column(s) `min_q_mvar` (1), `max_q_mvar` (1); pandapower reads them as NaN"),
            "{:?}",
            conv.render_diagnostics()
        );
    }

    #[test]
    fn trafo_off_nominal_vn_adjusts_ratio_and_impedance() {
        // vn_lv_kv below the bus voltage: pandapower refers the impedance
        // through (vn_lv / vn_bus_lv)^2 and folds the off-nominal ratio into
        // the ppc tap. Buses are 110 kV (bus_table).
        let parsed = parse_pandapower_json(&trafo_net(
            &["hv_bus", "lv_bus", "vk_percent", "vn_hv_kv", "vn_lv_kv"],
            json!([0, 1, 10.0, 110.0, 104.5]),
        ))
        .unwrap();
        let br = &parsed.network.branches()[0];
        let k: f64 = 104.5 / 110.0;
        assert!((br.tap - 1.0 / k).abs() < 1e-12);
        assert!((br.x - 0.1 * k * k).abs() < 1e-12);
    }

    #[test]
    fn ignored_tables_warn_with_counts() {
        let one_row = || pp_frame(&["x"], json!([0]), json!([[1]]));
        let parsed = parse_pandapower_json(&pp_net(vec![
            bus_table(json!([0])),
            ("trafo3w", one_row()),
            ("ward", one_row()),
            ("xward", one_row()),
            ("impedance", one_row()),
            ("motor", one_row()),
            ("switch", one_row()),
        ]))
        .unwrap();
        for expected in [
            "`trafo3w` table ignored (1 rows): three winding transformers are not mapped",
            "`ward` table ignored (1 rows): Ward equivalents are not mapped",
            "`xward` table ignored (1 rows): extended Ward equivalents are not mapped",
            "`impedance` table ignored (1 rows): bus-to-bus impedance elements are not mapped",
            "`motor` table ignored (1 rows): motors are not mapped",
            "`switch` table ignored (1 rows): switches are not modeled; open switches are not applied",
        ] {
            assert!(
                parsed.diagnostics.iter().any(|d| d.message() == expected),
                "missing {expected:?} in {:?}",
                parsed.render_diagnostics()
            );
        }
    }

    #[test]
    fn poly_cost_cq_coefficients_warn() {
        let parsed = parse_pandapower_json(&pp_net(vec![
            bus_table(json!([0])),
            (
                "gen",
                pp_frame(&["bus", "p_mw"], json!([0]), json!([[0, 1.0]])),
            ),
            (
                "poly_cost",
                pp_frame(
                    &["et", "element", "cp1_eur_per_mw", "cq1_eur_per_mvar"],
                    json!([0]),
                    json!([["gen", 0, 2.5, 1.0]]),
                ),
            ),
        ]))
        .unwrap();
        let cost = parsed.network.generators()[0].cost.as_ref().expect("cost");
        assert_eq!(cost.coeffs, vec![0.0, 2.5, 0.0]);
        assert!(
            parsed.diagnostics.iter().any(|d| d.message()
                == "`poly_cost`: reactive cost coefficients (cq*) nonzero on 1 rows; only active power costs are read"),
            "{:?}",
            parsed.render_diagnostics()
        );
    }

    #[test]
    fn empty_switch_table_does_not_warn() {
        let parsed = parse_pandapower_json(&pp_net(vec![
            bus_table(json!([0])),
            ("switch", pp_frame(&["bus"], json!([]), json!([]))),
        ]))
        .unwrap();
        assert!(
            parsed.render_diagnostics().is_empty(),
            "{:?}",
            parsed.render_diagnostics()
        );
    }

    #[test]
    fn column_semantics_promote_typed_fields() {
        let parsed = parse_pandapower_json(&pp_net(vec![
            bus_table(json!([0, 1])),
            (
                "load",
                pp_frame(
                    &["bus", "p_mw", "const_z_percent", "const_i_percent"],
                    json!([0, 1]),
                    json!([[0, 1.0, 20.0, 0.0], [0, 1.0, 0.0, 0.0]]),
                ),
            ),
            (
                "line",
                pp_frame(
                    &["from_bus", "to_bus", "g_us_per_km"],
                    json!([0]),
                    json!([[0, 1, 1.0]]),
                ),
            ),
            (
                "trafo",
                pp_frame(
                    &["hv_bus", "lv_bus", "vk_percent", "i0_percent", "pfe_kw"],
                    json!([0]),
                    json!([[0, 1, 10.0, 0.1, 0.0]]),
                ),
            ),
        ]))
        .unwrap();
        assert!(
            parsed.render_diagnostics().is_empty(),
            "{:?}",
            parsed.render_diagnostics()
        );
        assert!(matches!(
            &parsed.network.loads()[0].voltage_model,
            Some(LoadVoltageModel::Zip { p_constant_impedance, .. }) if *p_constant_impedance == 0.2
        ));
        assert!(parsed.network.branches()[0].calc_terminal_charging().g_fr > 0.0);
        assert!(parsed.network.branches()[1].calc_terminal_charging().b_fr < 0.0);
    }

    #[test]
    fn zip_split_columns_become_typed_model() {
        // A file written by pandapower >= 3.2 carries only the four split names,
        // not the two aggregate names. The reader must detect the nonzero values
        // and still type the ZIP model.
        let parsed = parse_pandapower_json(&pp_net(vec![
            bus_table(json!([0])),
            (
                "load",
                pp_frame(
                    &[
                        "bus",
                        "p_mw",
                        "const_z_p_percent",
                        "const_i_p_percent",
                        "const_z_q_percent",
                        "const_i_q_percent",
                    ],
                    json!([0]),
                    json!([[0, 1.0, 10.0, 0.0, 0.0, 0.0]]),
                ),
            ),
        ]))
        .unwrap();
        assert!(
            parsed.render_diagnostics().is_empty(),
            "{:?}",
            parsed.render_diagnostics()
        );
        assert!(matches!(
            &parsed.network.loads()[0].voltage_model,
            Some(LoadVoltageModel::Zip { p_constant_impedance, .. }) if *p_constant_impedance == 0.1
        ));
    }

    // --- writer ---

    fn test_bus(id: usize, kind: BusType) -> Bus {
        Bus {
            id: BusId(id),
            kind,
            vm: 1.02,
            va: 3.0,
            base_kv: 110.0,
            vmax: 1.1,
            vmin: 0.9,
            evhi: None,
            evlo: None,
            area: 1,
            zone: 1,
            name: None,
            uid: None,
            location: None,
            extras: Extras::default(),
        }
    }

    fn test_net(buses: Vec<Bus>) -> BalancedNetwork {
        BalancedNetwork::from_tables(BalancedNetworkTables {
            name: "t".into(),
            base_mva: 100.0,
            base_frequency: crate::network::DEFAULT_BASE_FREQUENCY,
            geo: None,
            case_metadata: crate::network::CaseMetadata::default(),
            ac_dc_equivalent: None,
            detailed_connectivity: None,
            generated_uids: std::sync::Arc::default(),
            buses: buses.into(),
            loads: Vec::new().into(),
            shunts: Vec::new().into(),
            static_var_compensators: Vec::new().into(),
            branches: Vec::new().into(),
            switches: Vec::new().into(),
            generators: Vec::new().into(),
            storage: Vec::new().into(),
            hvdc: Vec::new().into(),
            transformers_3w: Vec::new().into(),
            areas: Vec::new().into(),
            solver: None,
            source_format: SourceFormat::InMemory,
        })
    }

    fn test_gen(bus: usize, cost: Option<GenCost>) -> Generator {
        Generator {
            bus: BusId(bus),
            energy_source: GeneratorEnergySource::default(),
            pg: 1.0,
            qg: 0.0,
            pmax: 2.0,
            pmin: 0.0,
            qmax: 1.0,
            qmin: -1.0,
            vg: 1.0,
            mbase: 100.0,
            in_service: true,
            cost,
            caps: [None; crate::network::GEN_EXTRA_KEYS.len()],
            voltage_regulation_on: true,
            regulating_terminal: None,
            regulated_bus: None,
            active_power_control: None,
            uid: None,
        }
    }

    fn test_branch(from: usize, to: usize, tap: f64) -> Branch {
        Branch {
            name: None,
            from: BusId(from),
            to: BusId(to),
            r: 0.01,
            x: 0.1,
            b: 0.0,
            charging: None,
            rate_a: f64::INFINITY,
            rate_b: f64::INFINITY,
            rate_c: f64::INFINITY,
            rating_sets: Vec::new(),
            current_ratings: None,
            tap,
            shift: 0.0,
            in_service: true,
            angmin: -360.0,
            angmax: 360.0,
            control: None,
            solution: None,
            uid: None,
            route: None,
            extras: Extras::default(),
        }
    }

    fn poly(coeffs: Vec<f64>) -> GenCost {
        GenCost {
            model: 2,
            startup: 0.0,
            shutdown: 0.0,
            ncost: coeffs.len(),
            coeffs,
        }
    }

    /// Decode a frame back out of written JSON via the reader codec.
    fn written_frame(text: &str, table: &str) -> DataFrame {
        let root: Value = serde_json::from_str(text).unwrap();
        let obj = root["_object"].as_object().unwrap();
        read_frame(obj, table).unwrap().unwrap()
    }

    fn col(frame: &DataFrame, key: &str) -> Vec<Value> {
        let c = frame.col(key).unwrap();
        frame.data.iter().map(|r| r[c].clone()).collect()
    }

    #[test]
    fn writer_emits_zero_based_frames() {
        let mut net = test_net(vec![
            test_bus(1, BusType::Pq),
            test_bus(2, BusType::Pq),
            test_bus(3, BusType::Ref),
        ]);
        net.loads_mut().push(Load {
            bus: BusId(2),
            p: 1.0,
            q: 0.0,
            voltage_model: None,
            in_service: true,
            uid: None,
            extras: Extras::default(),
        });
        net.generators_mut().push(test_gen(3, None));
        // Interleave: line, trafo, line — per table indices must stay contiguous.
        net.branches_mut().push(test_branch(1, 2, 0.0));
        net.branches_mut().push(test_branch(2, 3, 1.05));
        net.branches_mut().push(test_branch(1, 3, 0.0));
        let conv = write_pandapower_json(&net);

        let bus = written_frame(&conv.text, "bus");
        assert_eq!(bus.index, vec![json!(0), json!(1), json!(2)]);
        let load = written_frame(&conv.text, "load");
        assert_eq!(load.index, vec![json!(0)]);
        assert_eq!(col(&load, "bus"), vec![json!(1)]);
        let gen_tbl = written_frame(&conv.text, "gen");
        assert_eq!(gen_tbl.index, vec![json!(0)]);
        assert_eq!(col(&gen_tbl, "bus"), vec![json!(2)]);
        let line = written_frame(&conv.text, "line");
        assert_eq!(line.index, vec![json!(0), json!(1)]);
        assert_eq!(col(&line, "from_bus"), vec![json!(0), json!(0)]);
        assert_eq!(col(&line, "to_bus"), vec![json!(1), json!(2)]);
        let trafo = written_frame(&conv.text, "trafo");
        assert_eq!(trafo.index, vec![json!(0)]);
        assert_eq!(col(&trafo, "hv_bus"), vec![json!(1)]);
        assert_eq!(col(&trafo, "lv_bus"), vec![json!(2)]);
    }

    #[test]
    fn writer_tapped_trafo_carries_ratio_tap_changer_type() {
        let mut net = test_net(vec![test_bus(1, BusType::Ref), test_bus(2, BusType::Pq)]);
        net.branches_mut().push(test_branch(1, 2, 1.05));
        let conv = write_pandapower_json(&net);
        let trafo = written_frame(&conv.text, "trafo");
        assert_eq!(col(&trafo, "tap_changer_type"), vec![json!("Ratio")]);
        // pandapower 3.0 warns when the column is missing.
        assert_eq!(col(&trafo, "tap_dependency_table"), vec![json!(false)]);
        let rt = parse_pandapower_json(&conv.text).unwrap();
        assert!((rt.network.branches()[0].tap - 1.05).abs() < 1e-12);
    }

    #[test]
    fn writer_zip_load_columns_round_trip() {
        let mut net = test_net(vec![test_bus(1, BusType::Ref)]);
        net.buses_mut()[0].vm = 1.0;
        net.buses_mut()[0].va = 0.0;
        net.generators_mut().push(test_gen(1, None));
        net.loads_mut().push(Load {
            bus: BusId(1),
            p: 10.0,
            q: 5.0,
            voltage_model: Some(LoadVoltageModel::Zip {
                p_constant_power: 5.0,
                q_constant_power: 1.0,
                p_constant_current: 2.0,
                q_constant_current: 1.5,
                p_constant_impedance: 3.0,
                q_constant_impedance: 2.5,
                v_nom: None,
                load_type: None,
                scaling: Some(0.5),
            }),
            in_service: true,
            uid: None,
            extras: Extras::default(),
        });

        let conv = write_pandapower_json(&net);
        assert!(
            conv.render_diagnostics().is_empty(),
            "{:?}",
            conv.render_diagnostics()
        );
        let load = written_frame(&conv.text, "load");
        let root: Value = serde_json::from_str(&conv.text).unwrap();
        assert_eq!(root["_object"]["version"], "3.2.1");
        assert_eq!(root["_object"]["format_version"], "3.1.0");
        assert!(load.col("const_z_percent").is_none());
        assert!(load.col("const_i_percent").is_none());
        assert_eq!(col(&load, "p_mw"), vec![json!(20.0)]);
        assert_eq!(col(&load, "q_mvar"), vec![json!(10.0)]);
        assert_eq!(col(&load, "scaling"), vec![json!(0.5)]);
        assert_eq!(col(&load, "const_z_p_percent"), vec![json!(30.0)]);
        assert_eq!(col(&load, "const_i_p_percent"), vec![json!(20.0)]);
        assert_eq!(col(&load, "const_z_q_percent"), vec![json!(50.0)]);
        assert_eq!(col(&load, "const_i_q_percent"), vec![json!(30.0)]);

        let back = parse_pandapower_json(&conv.text).unwrap().network;
        let Some(LoadVoltageModel::Zip {
            p_constant_current,
            q_constant_impedance,
            scaling,
            ..
        }) = &back.loads()[0].voltage_model
        else {
            panic!("missing ZIP load after write/read");
        };
        assert!((*p_constant_current - 2.0).abs() < 1e-12);
        assert!((*q_constant_impedance - 2.5).abs() < 1e-12);
        assert_eq!(*scaling, Some(0.5));
    }

    #[test]
    fn writer_trafo_charging_rides_as_bus_shunts() {
        // pandapower's trafo magnetizing branch is inductive only, so the
        // MATPOWER charging b of a trafo-written branch lands as one bus
        // shunt per terminal, the from side rebased by tap².
        let mut net = test_net(vec![test_bus(1, BusType::Ref), test_bus(2, BusType::Pq)]);
        let mut br = test_branch(1, 2, 1.05);
        br.b = 0.04;
        net.branches_mut().push(br);
        let conv = write_pandapower_json(&net);
        assert!(
            conv.diagnostics.iter().any(|d| d
                .message()
                .starts_with("1 transformer terminal charging shunt(s) written into `shunt`")
                || d.message()
                    .starts_with("2 transformer terminal charging shunt(s) written into `shunt`")),
            "{:?}",
            conv.render_diagnostics()
        );
        let shunt = written_frame(&conv.text, "shunt");
        assert_eq!(shunt.data.len(), 2);
        let rt = parse_pandapower_json(&conv.text).unwrap();
        assert_eq!(rt.network.shunts().len(), 2);
        let total_b: f64 = rt.network.shunts().iter().map(|s| s.b).sum();
        // Shunt b is MVAr at v = 1 pu (the MATPOWER Bs convention), so the
        // per unit halves scale by base_mva.
        let want = (0.04 / 2.0 / (1.05 * 1.05) + 0.04 / 2.0) * 100.0;
        assert!((total_b - want).abs() < 1e-12, "{total_b}");
        assert_eq!(rt.network.branches()[0].b, 0.0);
    }

    #[test]
    fn writer_substitutes_one_kv_for_zero_base_kv() {
        let mut net = test_net(vec![test_bus(1, BusType::Ref), test_bus(2, BusType::Pq)]);
        net.buses_mut()[0].base_kv = 0.0;
        net.buses_mut()[1].base_kv = 0.0;
        net.branches_mut().push(test_branch(1, 2, 0.0));
        let conv = write_pandapower_json(&net);
        let bus = written_frame(&conv.text, "bus");
        assert_eq!(col(&bus, "vn_kv"), vec![json!(1.0), json!(1.0)]);
        assert!(
            conv.diagnostics.iter().any(|d| d
                .message()
                .starts_with("2 bus(es) carry no base_kv; written with vn_kv = 1")),
            "{:?}",
            conv.render_diagnostics()
        );
        let rt = parse_pandapower_json(&conv.text).unwrap();
        let b = &rt.network.branches()[0];
        assert!((b.r - 0.01).abs() < 1e-12);
        assert!((b.x - 0.1).abs() < 1e-12);
    }

    #[test]
    fn writer_cross_voltage_level_branch_becomes_trafo() {
        // A pandapower line lives on one voltage level, so a tap-less branch
        // across two levels must be written as a trafo to keep its ohms on
        // the right vn; the electrical values round trip.
        let mut net = test_net(vec![test_bus(1, BusType::Ref), test_bus(2, BusType::Pq)]);
        net.buses_mut()[0].base_kv = 380.0;
        net.buses_mut()[1].base_kv = 150.0;
        let mut br = test_branch(1, 2, 0.0);
        br.rate_a = 100.0;
        net.branches_mut().push(br);
        let conv = write_pandapower_json(&net);
        assert_eq!(
            written_frame(&conv.text, "line").data.as_slice(),
            [] as [Vec<serde_json::Value>; 0]
        );
        assert_eq!(written_frame(&conv.text, "trafo").data.len(), 1);
        let rt = parse_pandapower_json(&conv.text).unwrap();
        let b = &rt.network.branches()[0];
        assert!((b.r - 0.01).abs() < 1e-12);
        assert!((b.x - 0.1).abs() < 1e-12);
        assert!((b.rate_a - 100.0).abs() < 1e-9);
    }

    #[test]
    fn writer_preserves_voltage_states_and_reports_unrated_transformer_substitution() {
        let mut net = test_net(vec![test_bus(1, BusType::Ref), test_bus(2, BusType::Pq)]);
        net.buses_mut()[0].vm = 1.06;
        net.buses_mut()[1].va = -5.0;
        net.branches_mut().push(test_branch(1, 2, 1.05));
        let emitted = write_pandapower_json(&net);
        assert!(emitted.diagnostics.iter().any(|finding| {
            finding.code() == F.value_substituted.code
                && finding.message().contains(
                    "sn_mva = 100 substituted for 1 transformer(s) with no positive rate_a (1-2)",
                )
        }));
        assert!(
            !emitted
                .diagnostics
                .iter()
                .any(|finding| finding.message().contains("bus voltage state(s)"))
        );
        let restored = parse_pandapower_json(&emitted.text).unwrap();
        assert_eq!(
            (
                restored.network.buses()[0].vm,
                restored.network.buses()[0].va
            ),
            (1.06, 3.0)
        );
        assert_eq!(
            (
                restored.network.buses()[1].vm,
                restored.network.buses()[1].va
            ),
            (1.02, -5.0)
        );
        assert!((restored.network.branches()[0].rate_a - 100.0).abs() < 1e-12);
    }

    #[test]
    fn writer_aggregates_unrated_transformer_substitutions() {
        let buses = (1..=8)
            .map(|id| test_bus(id, if id == 1 { BusType::Ref } else { BusType::Pq }))
            .collect();
        let mut net = test_net(buses);
        for from in 1..=7 {
            net.branches_mut().push(test_branch(from, from + 1, 1.05));
        }

        let emitted = write_pandapower_json(&net);
        let findings: Vec<_> = emitted
            .diagnostics
            .iter()
            .filter(|finding| finding.code() == F.value_substituted.code)
            .collect();
        assert_eq!(findings.len(), 1, "{:?}", emitted.render_diagnostics());
        let message = findings[0].message();
        assert!(
            message
                .contains("sn_mva = 100 substituted for 7 transformer(s) with no positive rate_a",)
        );
        for pair in ["1-2", "2-3", "3-4", "4-5", "5-6"] {
            assert!(message.contains(pair), "missing {pair} in {message}");
        }
        assert!(
            !message.contains("6-7"),
            "unexpected extra example: {message}"
        );
        assert!(message.contains("and 2 more"), "{message}");

        let trafo = written_frame(&emitted.text, "trafo");
        assert_eq!(trafo.data.len(), 7);
        assert!(
            col(&trafo, "sn_mva")
                .iter()
                .all(|value| value.as_f64() == Some(100.0))
        );
    }

    #[test]
    fn writer_reports_nonfinite_bus_results() {
        let mut net = test_net(vec![test_bus(1, BusType::Pq)]);
        net.buses_mut()[0].vm = f64::NAN;
        net.buses_mut()[0].va = f64::INFINITY;
        let emitted = write_pandapower_json(&net);
        assert!(emitted.diagnostics.iter().any(|finding| {
            finding.code() == F.not_a_number.code
                && finding.message().contains("`res_bus`")
                && finding.message().contains("`vm_pu` (1), `va_degree` (1)")
        }));
    }

    #[test]
    fn writer_reports_secondary_ratings_even_when_equal_to_rate_a() {
        let mut net = test_net(vec![test_bus(1, BusType::Ref), test_bus(2, BusType::Pq)]);
        let mut branch = test_branch(1, 2, 0.0);
        branch.rate_a = 250.0;
        branch.rate_b = 250.0;
        branch.rate_c = 250.0;
        net.branches_mut().push(branch);
        let emitted = write_pandapower_json(&net);
        assert!(
            emitted.diagnostics.iter().any(|finding| {
                finding.code() == F.field_dropped.code
                    && finding.message().contains("rate_b/rate_c")
            }),
            "{:?}",
            emitted.render_diagnostics()
        );
        let restored = parse_pandapower_json(&emitted.text).unwrap();
        let branch = &restored.network.branches()[0];
        assert!((branch.rate_a - 250.0).abs() < 1e-9);
        assert_eq!(branch.rate_b, f64::INFINITY);
        assert_eq!(branch.rate_c, f64::INFINITY);
    }

    /// Bus 0 and bus 1 both write index label 0. The map still names each
    /// row, keys neither, and the emission does not fail on a shared key.
    #[test]
    fn element_map_leaves_a_shared_bus_label_unkeyed() {
        let net = test_net(vec![
            test_bus(0, BusType::Pq),
            test_bus(1, BusType::Pq),
            test_bus(3, BusType::Pq),
        ]);
        let emitted = write_pandapower_json(&net);
        let mut diagnostics = Vec::new();
        let map = element_map::finish(emitted.element_map, &mut diagnostics)
            .unwrap()
            .unwrap();
        let rows: Vec<(usize, Option<&str>)> = map
            .bus()
            .map(|(_, row)| {
                let row = row.unwrap();
                assert_eq!(row.table, "bus");
                (row.index, row.key.as_deref())
            })
            .collect();
        assert_eq!(rows, vec![(0, None), (1, None), (2, Some("2"))]);
    }

    #[test]
    fn writer_ext_grid_row_for_generator_less_ref_bus() {
        let mut net = test_net(vec![test_bus(1, BusType::Pq), test_bus(2, BusType::Ref)]);
        net.buses_mut()[1].name = Some("slack".into());
        let conv = write_pandapower_json(&net);
        let eg = written_frame(&conv.text, "ext_grid");
        assert_eq!(eg.index, vec![json!(0)]);
        assert_eq!(
            eg.data[0],
            vec![
                json!("slack"),
                json!(1),
                json!(1.02),
                json!(3.0),
                json!(1.0),
                json!(true),
                json!(true),
            ]
        );
        assert!(conv.diagnostics.iter().any(|diagnostic| {
            diagnostic.code() == F.value_defaulted.code
                && diagnostic.message().contains("read back as generators")
        }));
    }

    #[test]
    fn writer_ext_grid_empty_when_ref_bus_has_generator() {
        let mut net = test_net(vec![test_bus(1, BusType::Ref)]);
        net.generators_mut().push(test_gen(1, None));
        let conv = write_pandapower_json(&net);
        let eg = written_frame(&conv.text, "ext_grid");
        assert_eq!(eg.data.as_slice(), [] as [Vec<serde_json::Value>; 0]);
        // The slack generator stays in the gen table.
        let gen_tbl = written_frame(&conv.text, "gen");
        assert_eq!(col(&gen_tbl, "slack"), vec![json!(true)]);
    }

    #[test]
    fn poly_cost_keeps_lowest_order_terms() {
        let mut net = test_net(vec![test_bus(1, BusType::Ref)]);
        net.generators_mut()
            .push(test_gen(1, Some(poly(vec![9.0, 3.0, 2.0, 1.0]))));
        let conv = write_pandapower_json(&net);
        let pc = written_frame(&conv.text, "poly_cost");
        assert_eq!(col(&pc, "cp0_eur"), vec![json!(1.0)]);
        assert_eq!(col(&pc, "cp1_eur_per_mw"), vec![json!(2.0)]);
        assert_eq!(col(&pc, "cp2_eur_per_mw2"), vec![json!(3.0)]);
        assert!(
            conv.diagnostics.iter().any(|d| d.message()
                == "1 generator costs truncated to quadratic: poly_cost carries cp0/cp1/cp2 only"),
            "{:?}",
            conv.render_diagnostics()
        );
    }

    #[test]
    fn poly_cost_warnings_and_zero_based_keys() {
        let mut net = test_net(vec![test_bus(1, BusType::Ref)]);
        let piecewise = GenCost {
            model: 1,
            startup: 0.0,
            shutdown: 0.0,
            ncost: 2,
            coeffs: vec![0.0, 0.0, 1.0, 1.0],
        };
        net.generators_mut().push(test_gen(1, Some(piecewise)));
        net.generators_mut()
            .push(test_gen(1, Some(poly(vec![4.0, 3.0, 2.0, 1.0]))));
        net.generators_mut()
            .push(test_gen(1, Some(poly(Vec::new()))));
        let conv = write_pandapower_json(&net);
        let pc = written_frame(&conv.text, "poly_cost");
        // gen 0 (piecewise) goes to pwl_cost; gens 1 and 2 written with
        // 0-based element = generator position and a contiguous 0-based
        // index.
        assert_eq!(pc.index, vec![json!(0), json!(1)]);
        assert_eq!(col(&pc, "element"), vec![json!(1), json!(2)]);
        let pwl = written_frame(&conv.text, "pwl_cost");
        assert_eq!(col(&pwl, "element"), vec![json!(0)]);
        for expected in [
            "1 generator costs truncated to quadratic: poly_cost carries cp0/cp1/cp2 only",
            "1 generator costs had no coefficients and were written as zero",
        ] {
            assert!(
                conv.diagnostics.iter().any(|d| d.message() == expected),
                "missing {expected:?} in {:?}",
                conv.render_diagnostics()
            );
        }
    }

    #[test]
    fn pwl_cost_nonzero_start_matches_native_objective() {
        for (start, expected) in [
            (10.0, vec![10.0, 50.0, 20.0, 100.0, 30.0, 180.0]),
            (-10.0, vec![-10.0, -50.0, 0.0, 0.0, 10.0, 80.0]),
        ] {
            let parsed = parse_pandapower_json(&pp_net(vec![
                bus_table(json!([0])),
                (
                    "gen",
                    pp_frame(
                        &["bus", "p_mw", "slack"],
                        json!([0]),
                        json!([[0, 10.0, true]]),
                    ),
                ),
                (
                    "pwl_cost",
                    pp_frame(
                        &["power_type", "element", "et", "points"],
                        json!([0]),
                        json!([[
                            "p",
                            0,
                            "gen",
                            [
                                [start, start + 10.0, 5.0],
                                [start + 10.0, start + 20.0, 8.0]
                            ]
                        ]]),
                    ),
                ),
            ]))
            .unwrap();
            assert_eq!(
                parsed.network.generators()[0].cost.as_ref().unwrap().coeffs,
                expected
            );
            let out = write_pandapower_json(&parsed.network);
            assert!(
                !out.diagnostics
                    .iter()
                    .any(|d| d.message().contains("absolute objective shifts"))
            );
            let again = parse_pandapower_json(&out.text).unwrap();
            assert_eq!(
                again.network.generators()[0].cost,
                parsed.network.generators()[0].cost
            );
        }
    }

    #[test]
    fn pwl_cost_anchor_rounding_is_not_a_lost_constant() {
        let mut net = test_net(vec![test_bus(1, BusType::Ref)]);
        let level = 0.1 * 0.9;
        net.generators_mut().push(test_gen(
            1,
            Some(GenCost {
                model: 1,
                startup: 0.0,
                shutdown: 0.0,
                ncost: 2,
                coeffs: vec![0.1, level, 0.4, level + (0.4 - 0.1) * 0.9],
            }),
        ));
        let out = write_pandapower_json(&net);
        assert!(
            !out.diagnostics
                .iter()
                .any(|d| d.message().contains("absolute objective shifts"))
        );
    }

    #[test]
    fn pwl_cost_zero_first_cost_can_shift_native_objective() {
        let mut net = test_net(vec![test_bus(1, BusType::Ref)]);
        net.generators_mut().push(test_gen(
            1,
            Some(GenCost {
                model: 1,
                startup: 0.0,
                shutdown: 0.0,
                ncost: 2,
                coeffs: vec![10.0, 0.0, 20.0, 50.0],
            }),
        ));
        let out = write_pandapower_json(&net);
        assert!(
            out.diagnostics
                .iter()
                .any(|d| d.message().contains("absolute objective shifts"))
        );
        let again = parse_pandapower_json(&out.text).unwrap();
        assert_eq!(
            again.network.generators()[0].cost.as_ref().unwrap().coeffs,
            vec![10.0, 50.0, 20.0, 100.0]
        );
    }

    #[test]
    fn pwl_cost_reads_breakpoints_from_zero_level() {
        let gen_frame = pp_frame(
            &["bus", "p_mw", "slack"],
            json!([0]),
            json!([[0, 10.0, true]]),
        );
        let pwl = pp_frame(
            &["power_type", "element", "et", "points"],
            json!([0]),
            json!([["p", 0, "gen", [[0.0, 10.0, 5.0], [10.0, 20.0, 8.0]]]]),
        );
        let parsed = parse_pandapower_json(&pp_net(vec![
            bus_table(json!([0])),
            ("gen", gen_frame),
            ("pwl_cost", pwl),
        ]))
        .unwrap();
        let cost = parsed.network.generators()[0].cost.as_ref().unwrap();
        assert_eq!(cost.model, 1);
        assert_eq!(cost.ncost, 3);
        assert_eq!(cost.coeffs, vec![0.0, 0.0, 10.0, 50.0, 20.0, 130.0]);
        assert_eq!(parsed.diagnostics.as_slice(), []);
    }

    #[test]
    fn pwl_cost_round_trips_through_the_writer() {
        let gen_frame = pp_frame(
            &["bus", "p_mw", "slack"],
            json!([0]),
            json!([[0, 10.0, true]]),
        );
        let pwl = pp_frame(
            &["power_type", "element", "et", "points"],
            json!([0]),
            json!([["p", 0, "gen", [[0.0, 10.0, 5.0], [10.0, 20.0, 8.0]]]]),
        );
        let parsed = parse_pandapower_json(&pp_net(vec![
            bus_table(json!([0])),
            ("gen", gen_frame),
            ("pwl_cost", pwl),
        ]))
        .unwrap();
        let out = write_pandapower_json(&parsed.network);
        let again = parse_pandapower_json(&out.text).unwrap();
        assert_eq!(
            again.network.generators()[0].cost,
            parsed.network.generators()[0].cost
        );
    }

    #[test]
    fn pwl_cost_writer_declares_a_nonzero_level() {
        let mut net = BalancedNetwork::in_memory(
            "pwl-level",
            100.0,
            vec![{
                let mut b = Bus::new(BusId(1), BusType::Ref, 110.0);
                b.vm = 1.0;
                b
            }],
            vec![],
        );
        let mut g = Generator::new(BusId(1));
        g.pg = 10.0;
        g.cost = Some(GenCost {
            model: 1,
            startup: 0.0,
            shutdown: 0.0,
            ncost: 2,
            coeffs: vec![0.0, 7.0, 20.0, 107.0],
        });
        net.generators_mut().push(g);
        let out = write_pandapower_json(&net);
        assert!(
            out.diagnostics
                .iter()
                .any(|d| d.message().contains("absolute objective shifts")),
            "{:?}",
            out.render_diagnostics()
        );
        // The shape survives; the level restarts at zero on read back.
        let again = parse_pandapower_json(&out.text).unwrap();
        let cost = again.network.generators()[0].cost.as_ref().unwrap();
        assert_eq!(cost.coeffs, vec![0.0, 0.0, 20.0, 100.0]);
    }
}
