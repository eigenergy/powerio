use super::{
    CompressorReverse, Direction, Equipment, GasCase, Link, Node, Period, Receipt, Schedule,
};
use crate::diagnostics::codes::{
    BOUNDS, DIRECTION, DUPLICATE_ID, EMPTY, EMPTY_ID, FORMAT, INVENTORY, KIND, LOOP, UNKNOWN_LINK,
    UNKNOWN_NODE, UNKNOWN_RECEIPT, VALUE,
};
use powerio_core::{DiagnosticInfo, Error};
use std::collections::{HashMap, HashSet};

fn require(
    ok: bool,
    code: &'static DiagnosticInfo,
    message: impl FnOnce() -> String,
) -> Result<(), Error> {
    if ok {
        Ok(())
    } else {
        Err(Error::new(code, message()))
    }
}

fn value(ok: bool, id: &str, field: &str) -> Result<(), Error> {
    require(ok, &VALUE, || format!("{id}: invalid {field}"))
}

fn bounds(lo: f64, hi: f64, id: &str, field: &str) -> Result<(), Error> {
    require(
        lo.is_finite() && hi.is_finite() && lo <= hi,
        &BOUNDS,
        || format!("{id}: invalid {field} bounds [{lo}, {hi}]"),
    )
}

fn nonnegative(x: f64) -> bool {
    x.is_finite() && x >= 0.0
}
fn positive(x: f64) -> bool {
    x.is_finite() && x > 0.0
}

type Index<'a, T> = HashMap<&'a str, &'a T>;

fn index<'a, T>(
    items: &'a [T],
    kind: &str,
    id_of: impl Fn(&T) -> &str,
) -> Result<Index<'a, T>, Error> {
    let mut result = HashMap::new();
    for item in items {
        let id = id_of(item);
        require(!id.trim().is_empty(), &EMPTY_ID, || {
            format!("empty {kind} ID")
        })?;
        require(result.insert(id, item).is_none(), &DUPLICATE_ID, || {
            format!("duplicate {kind} {id}")
        })?;
    }
    Ok(result)
}

fn lookup<'a, T>(
    items: &Index<'a, T>,
    id: &str,
    code: &'static DiagnosticInfo,
    field: &str,
) -> Result<&'a T, Error> {
    items
        .get(id)
        .copied()
        .ok_or_else(|| Error::new(code, format!("{field}: unknown ID {id}")))
}

fn check_link(link: &Link) -> Result<(), Error> {
    let id = &link.id;
    value(link.min_flow.is_none_or(f64::is_finite), id, "min_flow")?;
    value(link.max_flow.is_none_or(f64::is_finite), id, "max_flow")?;
    if let (Some(lo), Some(hi)) = (link.min_flow, link.max_flow) {
        bounds(lo, hi, id, "flow")?;
    }
    match link.equipment {
        Equipment::Pipe { resistance } => value(positive(resistance), id, "pipe resistance"),
        Equipment::EqualPressure => Ok(()),
        Equipment::Compressor {
            min_ratio,
            max_ratio,
            fuel_fraction,
            cost_per_kg,
            reverse,
            max_fuel_kg_s,
        } => {
            bounds(min_ratio, max_ratio, id, "compressor ratio")?;
            value(min_ratio >= 1.0, id, "minimum compressor ratio")?;
            value((0.0..=1.0).contains(&fuel_fraction), id, "fuel_fraction")?;
            value(cost_per_kg.is_finite(), id, "cost_per_kg")?;
            value(max_fuel_kg_s.is_none_or(nonnegative), id, "max_fuel_kg_s")?;
            require(
                link.min_flow.is_none_or(|lo| lo >= 0.0)
                    || reverse == CompressorReverse::Boost
                    || (reverse == CompressorReverse::Bypass && min_ratio <= 1.0),
                &DIRECTION,
                || format!("{id}: reverse flow conflicts with compressor mode or pressure ratio"),
            )
        }
        Equipment::Regulator {
            min_ratio,
            max_ratio,
            outlet_pressure,
            reverse_bypass,
        } => {
            bounds(min_ratio, max_ratio, id, "regulator ratio")?;
            value(
                min_ratio >= 0.0 && max_ratio <= 1.0,
                id,
                "regulator ratio range",
            )?;
            value(outlet_pressure.is_none_or(positive), id, "outlet_pressure")?;
            require(
                link.min_flow.is_none_or(|lo| lo >= 0.0) || (reverse_bypass && max_ratio >= 1.0),
                &DIRECTION,
                || format!("{id}: reverse flow requires a unity-ratio regulator bypass"),
            )
        }
    }
}

impl GasCase {
    /// Check network references, physical domains and scheduled overrides.
    pub fn validate(&self) -> Result<(), Error> {
        require(self.format == crate::FORMAT, &FORMAT, || {
            format!("unknown gas format {}", self.format)
        })?;
        require(!self.nodes.is_empty(), &EMPTY, || {
            "gas network needs a node".into()
        })?;
        let nodes = index(&self.nodes, "node", |n| &n.id)?;
        let links = index(&self.links, "link", |l| &l.id)?;
        let receipts = index(&self.receipts, "receipt", |r| &r.id)?;
        for n in &self.nodes {
            bounds(n.min_pressure, n.max_pressure, &n.id, "pressure")?;
            value(n.min_pressure > 0.0, &n.id, "minimum absolute pressure")?;
            value(nonnegative(n.withdrawal), &n.id, "withdrawal")?;
            for (field, p) in [
                ("initial_pressure", n.initial_pressure),
                ("fixed_pressure", n.fixed_pressure),
            ] {
                value(
                    p.is_none_or(|p| (n.min_pressure..=n.max_pressure).contains(&p)),
                    &n.id,
                    field,
                )?;
            }
        }
        for link in &self.links {
            lookup(&nodes, &link.from, &UNKNOWN_NODE, &link.id)?;
            lookup(&nodes, &link.to, &UNKNOWN_NODE, &link.id)?;
            require(link.from != link.to, &LOOP, || {
                format!("{}: both endpoints are {}", link.id, link.from)
            })?;
            check_link(link)?;
        }
        for r in &self.receipts {
            lookup(&nodes, &r.node, &UNKNOWN_NODE, &r.id)?;
            bounds(r.min_flow, r.max_flow, &r.id, "receipt flow")?;
            value(r.min_flow >= 0.0, &r.id, "minimum receipt rate")?;
            value(
                (r.min_flow..=r.max_flow).contains(&r.nomination),
                &r.id,
                "nomination",
            )?;
            value(
                r.cost_per_kg.is_none_or(f64::is_finite),
                &r.id,
                "cost_per_kg",
            )?;
        }
        for (kind, rows) in [
            ("delivery", &self.deliveries),
            ("transfer", &self.transfers),
        ] {
            index(rows, kind, |r| &r.id)?;
            for r in rows {
                lookup(&nodes, &r.node, &UNKNOWN_NODE, &r.id)?;
                bounds(r.min_flow, r.max_flow, &r.id, "terminal flow")?;
                value(
                    kind == "transfer" || r.min_flow >= 0.0,
                    &r.id,
                    "minimum delivery flow",
                )?;
                value(
                    (r.min_flow..=r.max_flow).contains(&r.nomination),
                    &r.id,
                    "nomination",
                )?;
                value(
                    r.bid_per_kg.is_none_or(f64::is_finite)
                        && r.offer_per_kg.is_none_or(f64::is_finite),
                    &r.id,
                    "terminal price",
                )?;
            }
        }
        if let Some(s) = &self.schedule {
            s.check(&nodes, &links, &receipts)?;
        }
        Ok(())
    }
}

impl Schedule {
    fn check(
        &self,
        nodes: &Index<Node>,
        links: &Index<Link>,
        receipts: &Index<Receipt>,
    ) -> Result<(), Error> {
        require(!self.periods.is_empty(), &EMPTY, || {
            "schedule has no periods".into()
        })?;
        value(
            nonnegative(self.smoothing_cost_per_kg),
            "schedule",
            "smoothing_cost_per_kg",
        )?;
        value(
            self.initial_total_kg.is_none_or(nonnegative),
            "schedule",
            "initial_total_kg",
        )?;
        require(
            !self.initial_total_at_first_end || self.initial_total_kg.is_some(),
            &INVENTORY,
            || "first-end inventory anchor requires initial_total_kg".into(),
        )?;
        for (id, p) in &self.pipes {
            let l = lookup(links, id, &UNKNOWN_LINK, "schedule.pipes")?;
            require(matches!(l.equipment, Equipment::Pipe { .. }), &KIND, || {
                format!("schedule.pipes: {id} is not a pipe")
            })?;
            value(positive(p.kg_per_bar), id, "kg_per_bar")?;
            for (field, x) in [
                ("min_kg", p.min_kg),
                ("max_kg", p.max_kg),
                ("initial_kg", p.initial_kg),
            ] {
                value(x.is_none_or(nonnegative), id, field)?;
            }
            let range = p.min_kg.unwrap_or(0.0)..=p.max_kg.unwrap_or(f64::MAX);
            require(!range.is_empty(), &BOUNDS, || {
                format!("{id}: inverted inventory bounds")
            })?;
            value(
                p.initial_kg.is_none_or(|x| range.contains(&x)),
                id,
                "initial inventory within bounds",
            )?;
        }
        let mut labels = HashSet::new();
        for p in &self.periods {
            require(!p.label.trim().is_empty(), &EMPTY_ID, || {
                "empty period label".into()
            })?;
            require(labels.insert(&p.label), &DUPLICATE_ID, || {
                format!("duplicate period {}", p.label)
            })?;
            p.check(self, nodes, links, receipts)?;
        }
        Ok(())
    }
}

impl Period {
    fn check(
        &self,
        schedule: &Schedule,
        nodes: &Index<Node>,
        links: &Index<Link>,
        receipts: &Index<Receipt>,
    ) -> Result<(), Error> {
        let label = &self.label;
        value(positive(self.duration_seconds), label, "duration_seconds")?;
        value(
            self.observed_linepack_kg.is_none_or(nonnegative),
            label,
            "observed_linepack_kg",
        )?;
        for (id, &q) in &self.withdrawals {
            lookup(nodes, id, &UNKNOWN_NODE, label)?;
            value(nonnegative(q), id, "period withdrawal")?;
        }
        for (id, &q) in &self.nominations {
            let r = lookup(receipts, id, &UNKNOWN_RECEIPT, label)?;
            value(
                (r.min_flow..=r.max_flow).contains(&q),
                id,
                "period nomination",
            )?;
        }
        for (id, &dir) in &self.device_directions {
            let l = lookup(links, id, &UNKNOWN_LINK, label)?;
            require(
                matches!(
                    l.equipment,
                    Equipment::Compressor { .. } | Equipment::Regulator { .. }
                ),
                &KIND,
                || format!("{label}: device direction for passive link {id}"),
            )?;
            require(
                match dir {
                    Direction::Forward => l.max_flow.is_none_or(|hi| hi >= 0.0),
                    Direction::Reverse => l.allows_reverse(),
                },
                &DIRECTION,
                || format!("{label}: unsupported {dir:?} direction for {id}"),
            )?;
        }
        for (id, &ratio) in &self.compressor_ratios {
            let l = lookup(links, id, &UNKNOWN_LINK, label)?;
            let Equipment::Compressor {
                min_ratio,
                max_ratio,
                reverse,
                ..
            } = l.equipment
            else {
                return Err(Error::new(
                    &KIND,
                    format!("{label}: compressor ratio for non-compressor {id}"),
                ));
            };
            value(
                (min_ratio..=max_ratio).contains(&ratio),
                id,
                "compressor ratio",
            )?;
            if self.device_directions.get(id) == Some(&Direction::Reverse)
                && reverse == CompressorReverse::Bypass
            {
                value(ratio <= 1.0, id, "reverse bypass ratio")?;
            }
        }
        for (id, &q) in &self.compressor_fuel_kg_s {
            let l = lookup(links, id, &UNKNOWN_LINK, label)?;
            let limit = match l.equipment {
                Equipment::Compressor { max_fuel_kg_s, .. } => max_fuel_kg_s,
                Equipment::EqualPressure => None, // A station can be represented by its bypass.
                _ => {
                    return Err(Error::new(
                        &KIND,
                        format!("{label}: fuel for non-station link {id}"),
                    ));
                }
            };
            value(
                nonnegative(q) && limit.is_none_or(|max| q <= max),
                id,
                "station fuel rate",
            )?;
        }
        if let Some(start) = &self.start {
            start.check(label, schedule, nodes, links, receipts)?;
        }
        Ok(())
    }
}

impl super::PeriodStart {
    fn check(
        &self,
        label: &str,
        schedule: &Schedule,
        nodes: &Index<Node>,
        links: &Index<Link>,
        receipts: &Index<Receipt>,
    ) -> Result<(), Error> {
        for (id, &p) in &self.pressures {
            lookup(nodes, id, &UNKNOWN_NODE, label)?;
            value(positive(p), id, "starting absolute pressure")?;
        }
        for (id, &q) in &self.flows {
            lookup(links, id, &UNKNOWN_LINK, label)?;
            value(q.is_finite(), id, "starting link flow")?;
        }
        for (id, &q) in &self.pipe_outlets {
            require(schedule.pipes.contains_key(id), &INVENTORY, || {
                format!("{label}: no inventory pipe for outlet {id}")
            })?;
            value(q.is_finite(), id, "starting pipe outlet flow")?;
        }
        for (id, &q) in &self.receipts {
            lookup(receipts, id, &UNKNOWN_RECEIPT, label)?;
            value(nonnegative(q), id, "starting receipt rate")?;
        }
        Ok(())
    }
}
