use powerio_gas::{
    CompressorReverse, Direction, Equipment, GasCase, Link, Node, Period, PeriodStart,
    PipeInventory, Receipt, Schedule, Withdrawal, diagnostics, read_json, write_json,
};

fn scheduled() -> GasCase {
    let mut gas = GasCase::new(vec![Node::new("a", 20., 60.), Node::new("b", 20., 60.)]);
    gas.links.push(Link::new(
        "p",
        "a",
        "b",
        -5.,
        6.,
        Equipment::Pipe { resistance: 0.1 },
    ));
    gas.links.push(Link::new(
        "c",
        "a",
        "b",
        -2.,
        3.,
        Equipment::Compressor {
            min_ratio: 1.,
            max_ratio: 1.5,
            reverse: CompressorReverse::Bypass,
            fuel_fraction: 0.,
            cost_per_kg: 0.,
            max_fuel_kg_s: Some(0.2),
        },
    ));
    gas.receipts.push(Receipt::new("r", "a", 0., 5., 2.));
    let mut first = Period::new("08:00", 1800.);
    first.withdrawals.insert("b".into(), 2.);
    first.nominations.insert("r".into(), 2.);
    first
        .device_directions
        .insert("c".into(), Direction::Forward);
    first.compressor_ratios.insert("c".into(), 1.2);
    first.compressor_fuel_kg_s.insert("c".into(), 0.1);
    let mut start = PeriodStart::default();
    start.pressures.insert("b".into(), 45.);
    start.flows.insert("p".into(), -1.);
    start.pipe_outlets.insert("p".into(), -0.9);
    start.receipts.insert("r".into(), 2.);
    first.start = Some(start);
    let mut schedule = Schedule::default();
    schedule.pipes.insert("p".into(), PipeInventory::new(5.));
    schedule.periods = vec![first, Period::new("08:30", 1800.)];
    gas.schedule = Some(schedule);
    gas
}

fn rejects(code: &str, edit: impl FnOnce(&mut Schedule)) {
    let mut gas = scheduled();
    edit(gas.schedule.as_mut().unwrap());
    let err = write_json(&gas).unwrap_err();
    assert_eq!(err.diagnostics()[0].code(), code, "{err}");
}

#[test]
fn external_construction_and_schedule_round_trip() {
    let mut gas = scheduled();
    gas.deliveries
        .push(Withdrawal::new("r", "b", 2., 3., 2., false));
    gas.transfers
        .push(Withdrawal::new("r", "b", -2., 3., -1., true));
    let encoded = write_json(&gas).unwrap();
    let parsed = read_json(encoded.clone()).unwrap();
    let source = parsed.source().unwrap().primary_buffer().unwrap();
    assert_eq!(source.content_bytes(), encoded);
    assert_eq!(parsed.value(), &gas);
    let findings = powerio_core::check_registry(diagnostics::registry());
    assert_eq!(findings, Vec::<String>::new());
}

#[test]
fn refuses_unknown_top_level_fields() {
    let mut json = serde_json::to_value(scheduled()).unwrap();
    json["schedules"] = serde_json::json!([]);
    let error = read_json(serde_json::to_vec(&json).unwrap()).unwrap_err();
    assert_eq!(error.diagnostics()[0].code(), "PARSE.GAS.JSON");
}

#[test]
fn reverse_flow_obeys_equipment_and_signed_bound() {
    let mut link = scheduled().links.remove(0);
    assert!(link.allows_reverse());
    link.equipment = Equipment::EqualPressure;
    assert!(link.allows_reverse());
    link.min_flow = None;
    assert!(link.allows_reverse());
    link.min_flow = Some(0.);
    assert!(!link.allows_reverse());
    link.min_flow = None;
    link.equipment = Equipment::Regulator {
        min_ratio: 0.8,
        max_ratio: 1.,
        outlet_pressure: None,
        reverse_bypass: false,
    };
    assert!(!link.allows_reverse());

    let mut gas = scheduled();
    let link = &mut gas.links[1];
    let Equipment::Compressor { min_ratio, .. } = &mut link.equipment else {
        unreachable!()
    };
    *min_ratio = 1.2;
    link.min_flow = None;
    assert!(!link.allows_reverse());
    gas.validate().unwrap();
    gas.links[1].min_flow = Some(-5.);
    let error = gas.validate().unwrap_err();
    assert_eq!(error.diagnostics()[0].code(), "VALIDATE.GAS.DIRECTION");
}

#[test]
fn rejects_invalid_rates_and_inventory_before_json_encoding() {
    for q in [f64::NAN, f64::INFINITY, -1.] {
        rejects("VALIDATE.GAS.VALUE", |s| {
            s.periods[0].withdrawals.insert("a".into(), q);
        });
    }
    rejects("VALIDATE.GAS.VALUE", |s| {
        s.periods[0].nominations.insert("r".into(), 6.);
    });
    rejects("VALIDATE.GAS.VALUE", |s| {
        s.pipes.get_mut("p").unwrap().kg_per_bar = -1.;
    });
    rejects("VALIDATE.GAS.BOUNDS", |s| {
        let p = s.pipes.get_mut("p").unwrap();
        p.min_kg = Some(3.);
        p.max_kg = Some(2.);
    });
    rejects("VALIDATE.GAS.VALUE", |s| {
        s.periods[0].compressor_fuel_kg_s.insert("c".into(), 0.21);
    });
    rejects("VALIDATE.GAS.VALUE", |s| {
        s.periods[0].observed_linepack_kg = Some(f64::NAN);
    });
    rejects("VALIDATE.GAS.VALUE", |s| {
        s.periods[0]
            .start
            .as_mut()
            .unwrap()
            .flows
            .insert("p".into(), f64::NEG_INFINITY);
    });
}

#[test]
fn distinguishes_missing_ids_wrong_equipment_and_duplicate_labels() {
    rejects("VALIDATE.GAS.UNKNOWN_LINK", |s| {
        s.pipes.insert("absent".into(), PipeInventory::new(1.));
    });
    rejects("VALIDATE.GAS.UNKNOWN_LINK", |s| {
        s.periods[0]
            .device_directions
            .insert("absent".into(), Direction::Reverse);
    });
    rejects("VALIDATE.GAS.EQUIPMENT_KIND", |s| {
        s.periods[0].compressor_ratios.insert("p".into(), 1.2);
    });
    rejects("VALIDATE.GAS.EQUIPMENT_KIND", |s| {
        s.periods[0]
            .device_directions
            .insert("p".into(), Direction::Forward);
    });
    rejects("VALIDATE.GAS.EQUIPMENT_KIND", |s| {
        s.pipes.insert("c".into(), PipeInventory::new(1.));
    });
    rejects("VALIDATE.GAS.INVENTORY", |s| {
        s.periods[0]
            .start
            .as_mut()
            .unwrap()
            .pipe_outlets
            .insert("c".into(), 1.);
    });
    rejects("VALIDATE.GAS.DUPLICATE_ID", |s| {
        s.periods[1].label = "08:00".into();
    });
}

#[test]
fn scheduled_ratios_respect_compressor_limits_and_reverse_bypass() {
    let mut gas = scheduled();
    let p = &mut gas.schedule.as_mut().unwrap().periods[0];
    p.device_directions.insert("c".into(), Direction::Reverse);
    p.compressor_ratios.insert("c".into(), 1.);
    assert!(gas.validate().is_ok());
    rejects("VALIDATE.GAS.VALUE", |s| {
        s.periods[0]
            .device_directions
            .insert("c".into(), Direction::Reverse);
    });
    rejects("VALIDATE.GAS.VALUE", |s| {
        s.periods[0].compressor_ratios.insert("c".into(), 1.51);
    });
}

#[test]
fn json_reader_reports_the_invalid_reference() {
    let mut json = serde_json::to_value(scheduled()).unwrap();
    json["schedule"]["periods"][0]["nominations"]["missing"] = 2.into();
    let err = read_json(serde_json::to_vec(&json).unwrap()).unwrap_err();
    assert_eq!(err.diagnostics()[0].code(), "VALIDATE.GAS.UNKNOWN_RECEIPT");
    assert!(err.to_string().contains("missing"));
}

#[test]
fn inventory_anchor_and_initial_mass_are_consistent() {
    rejects("VALIDATE.GAS.INVENTORY", |s| {
        s.initial_total_at_first_end = true;
    });
    rejects("VALIDATE.GAS.VALUE", |s| {
        let pipe = s.pipes.get_mut("p").unwrap();
        pipe.initial_kg = Some(21.);
        pipe.max_kg = Some(20.);
    });
}
