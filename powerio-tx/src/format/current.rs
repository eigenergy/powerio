//! Current limits on fresh writes. Source numbers and their basis stay
//! paired in IR. Project only the affected tables for external writers.
use super::TargetFormat as T;
use crate::diagnostics::Diagnostics;
use crate::network::{
    BalancedNetwork, BranchCurrentRatings, BusId, CURRENT_BASE, CurrentBase, Extras, SourceFormat,
    ampere_source, current_base, uses_current_tags,
};
use serde_json::Value;
use std::sync::Arc;

pub(super) type Voltages = std::collections::HashMap<BusId, f64>;

fn voltages(net: &BalancedNetwork) -> Voltages {
    net.buses()
        .iter()
        .map(|bus| (bus.id, bus.base_kv))
        .collect()
}

pub(super) fn terminal_voltages(net: &BalancedNetwork) -> Voltages {
    let amps = |extras: &Extras| current_base(net, extras) == Some(CurrentBase::Amperes);
    if net
        .branches()
        .iter()
        .any(|br| br.current_ratings.is_some() && amps(&br.extras))
        || net
            .switches()
            .iter()
            .any(|sw| sw.current_rating.is_some() && amps(&sw.extras))
    {
        return voltages(net);
    }
    Voltages::default()
}

/// Branches and switches have one current per band. Unequal voltages
/// would require a different conversion at each terminal.
pub(super) fn mva_per_amp(kv: &Voltages, from: BusId, to: BusId) -> Option<f64> {
    let &nominal = kv.get(&from)?;
    (nominal.is_finite() && nominal > 0.0 && Some(&nominal) == kv.get(&to))
        .then(|| super::powsybl_psse::current_limit_mva(1.0, nominal))
}

pub(super) fn scaled(ratings: BranchCurrentRatings, scale: f64) -> BranchCurrentRatings {
    BranchCurrentRatings::new(
        ratings.c_rating_a * scale,
        ratings.c_rating_b * scale,
        ratings.c_rating_c * scale,
    )
}

/// A thermal limit does not impose a current bound at every voltage.
pub(super) fn storage_loss(net: &BalancedNetwork) -> Option<String> {
    let count = net
        .storage()
        .iter()
        .filter(|st| st.current_rating.is_some())
        .count();
    (count > 0).then(|| {
        format!("{count} storage current rating(s) omitted. This writer has no independent storage current limit.")
    })
}

/// Warn only when the device survives but the native writer cannot
/// state its independent current bound.
fn warn_omitted(net: &BalancedNetwork, format: T, warnings: &mut Diagnostics) {
    if matches!(
        format,
        T::Xiidm
            | T::Jiidm
            | T::Matpower
            | T::MatpowerAcDc
            | T::SiennaJson { .. }
            | T::PowerSystemsJson
    ) && let Some(message) = storage_loss(net)
    {
        warnings.push(&format.emit_family().field_dropped, message);
    }
    if matches!(format, T::SiennaJson { .. } | T::PowerSystemsJson) {
        let currents = net
            .branches()
            .iter()
            .filter(|b| b.current_ratings.is_some())
            .count();
        if currents > 0 {
            warnings.push(
                &format.emit_family().field_dropped,
                format!(
                    "{currents} branch current rating(s) omitted. The Sienna writer represents apparent power limits only."
                ),
            );
        }
    }
}

fn keep_surge_current(
    source: SourceFormat,
    extras: &Extras,
    field: &str,
    warnings: &mut Diagnostics,
) -> bool {
    let family = T::SurgeJson.emit_family();
    // Preserve an unqualified source extension or an unqualified value
    // supplied in memory. Never relabel a known unit as such an extension.
    if source == SourceFormat::SurgeJson
        || (source == SourceFormat::InMemory && !extras.contains_key(CURRENT_BASE))
    {
        warnings.push(&family.value_defaulted, format!(
            "{field} copied as supplied. No current unit was specified for Surge. Its native reader may ignore this extension."
        ));
        true
    } else {
        warnings.push(
            &family.field_dropped,
            format!("{field} omitted. The source and Surge current units cannot be matched."),
        );
        false
    }
}

/// Project currents for other writers. The source basis belongs in IR,
/// not in external row data or diagnostics about dropped source fields.
/// Use an emission-only view so neither the source nor the IR can be
/// scaled a second time. Never substitute a voltage from another bus.
pub(super) fn project(
    net: &BalancedNetwork,
    format: T,
    warnings: &mut Diagnostics,
) -> Option<BalancedNetwork> {
    warn_omitted(net, format, warnings);
    // PowerModels itself must still see the basis when scaling to per unit.
    if format == T::PowerModelsJson
        || (format != T::SurgeJson && ampere_source(net.source_format()))
    {
        return None;
    }
    let branch_units = matches!(
        format,
        T::Xiidm | T::Jiidm | T::Psse { .. } | T::PsseRawx | T::Ucte | T::SurgeJson
    ) && net.branches().iter().any(|br| br.current_ratings.is_some());
    let switch_units = matches!(format, T::Cgmes | T::Ucte)
        && net.switches().iter().any(|sw| sw.current_rating.is_some());
    let tagged = uses_current_tags(net.source_format());
    let marker =
        |extras: &Extras| extras.contains_key(CURRENT_BASE) && current_base(net, extras).is_some();
    let branches = branch_units || (tagged && net.branches().iter().any(|br| marker(&br.extras)));
    let switches = switch_units || (tagged && net.switches().iter().any(|sw| marker(&sw.extras)));
    let storage = (format == T::SurgeJson
        && net.storage().iter().any(|s| s.current_rating.is_some()))
        || (tagged && net.storage().iter().any(|s| marker(&s.extras)));
    if !branches && !switches && !storage {
        return None;
    }
    // Restore a same-named source field, if one was present. This also
    // keeps generic dropped-extras warnings about source data accurate.
    let restore = |extras: &mut Extras| {
        if tagged
            && marker(extras)
            && let Some(Value::Object(mut basis)) = extras.remove(CURRENT_BASE)
            && let Some(source) = basis.remove("source")
        {
            extras.insert(CURRENT_BASE.to_owned(), source);
        }
    };
    let kv = if format == T::SurgeJson || (!branch_units && !switch_units) {
        Voltages::default()
    } else {
        voltages(net)
    };
    let mut projected = net.clone();
    let mut amperes = |kind: &str, from: BusId, to: BusId, extras: &Extras| {
        if format == T::SurgeJson {
            return keep_surge_current(
                net.source_format(),
                extras,
                &format!("{kind} current rating from {from} to {to}"),
                warnings,
            )
            .then_some(1.0);
        }
        let scale = match current_base(net, extras) {
            Some(CurrentBase::Amperes) => Some(1.0),
            Some(CurrentBase::NominalMva(mva)) => mva_per_amp(&kv, from, to).map(|amp| mva / amp),
            None => None,
        };
        if scale.is_none() {
            warnings.push(&format.emit_family().field_dropped, format!(
                "{kind} current rating from {from} to {to} omitted. A single ampere rating requires a known current base and equal positive nominal voltages."
            ));
        }
        scale
    };
    let tables = projected.tables_mut();
    if branches {
        for br in Arc::make_mut(&mut tables.branches) {
            if branch_units {
                br.current_ratings = br
                    .current_ratings
                    .and_then(|r| Some(scaled(r, amperes("branch", br.from, br.to, &br.extras)?)));
            }
            restore(&mut br.extras);
        }
    }
    if switches {
        for sw in Arc::make_mut(&mut tables.switches) {
            if switch_units {
                sw.current_rating = sw
                    .current_rating
                    .and_then(|i| Some(i * amperes("switch", sw.from, sw.to, &sw.extras)?));
            }
            restore(&mut sw.extras);
        }
    }
    if storage {
        for row in Arc::make_mut(&mut tables.storage) {
            if format == T::SurgeJson
                && row.current_rating.is_some()
                && !keep_surge_current(
                    net.source_format(),
                    &row.extras,
                    &format!("storage current rating at bus {}", row.bus),
                    warnings,
                )
            {
                row.current_rating = None;
            }
            restore(&mut row.extras);
        }
    }
    Some(projected)
}
