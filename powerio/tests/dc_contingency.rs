use powerio::{AcBusSpecification, AcPfInstance, Switch, UnresolvedReason};

// Exercise the same code as cargo run, including during a plain cargo test.
include!("../examples/dc_contingency.rs");

#[test]
fn prepare_the_batch() -> Result<()> {
    main()
}

#[test]
fn reader_notes_survive_ir() -> Result<()> {
    let mon = selection("partial.mon", "MONITOR FLOWS ON EVERYTHING\nEND")?;
    assert_eq!(
        mon.diagnostics()[0].code(),
        "READ.MON.STATEMENT_UNRECOGNIZED"
    );
    Ok(())
}

#[test]
fn replay_changes_only_one_status_on_each_fresh_input() -> Result<()> {
    let module = base_case(107.0, 85.0)?;
    let PioValue::DcPfInstance(base) = module.value() else {
        unreachable!()
    };
    let net = base.network();
    assert_eq!(
        net.loads().iter().find(|l| l.bus == BusId(5)).unwrap().p,
        107.0
    );
    let before = serde_json::to_value(net)?;
    let index = PsseEquipmentIndex::new(net);
    let PioValue::ContingencySet(cases) = selection("cases.con", CON)?.into_value() else {
        unreachable!()
    };
    let PioValue::SubsystemSet(areas) = selection("area.sub", SUB)?.into_value() else {
        unreachable!()
    };
    let PioValue::MonitoredSet(mon) = selection("flow.mon", MON)?.into_value() else {
        unreachable!()
    };
    let monitors = mon.resolve_with(&index, &areas);
    let transfer = &monitors.interfaces[0];
    assert_eq!(transfer.rating_mw, Some(100.0));
    let member = transfer.members[0];
    assert!(!member.reversed);
    assert!(monitors.branch_rows.contains(&member.row));
    assert_eq!(net.branches()[member.row].rate_a, 150.0);
    let resolved = cases.resolve_with(&index);
    assert_eq!(resolved.cases.len(), 4);
    assert_eq!(resolved.cases[0].name, resolved.cases[1].name);
    assert_eq!(
        resolved.cases[3].unresolved[0].reason,
        UnresolvedReason::NoSuchBranch
    );
    assert_eq!(
        resolved.diagnostics()[0].code(),
        "BUILD.CON.CASE_UNRESOLVED"
    );
    for (case, bound) in cases.cases.iter().zip(&resolved.cases[..3]) {
        let input = replay(base, opening(net, case, bound)?)?;
        let mut expected = net.clone();
        expected.branches_mut()[bound.components[0].row].in_service = false;
        assert_eq!(
            serde_json::to_value(input.network())?,
            serde_json::to_value(expected)?
        );
        assert_eq!(base.specifications(), input.specifications());
        assert_eq!(
            base.branch_susceptance_formula(),
            input.branch_susceptance_formula()
        );
        assert_eq!(serde_json::to_value(base.network())?, before);
    }
    Ok(())
}

#[test]
fn expansion_and_ambiguous_or_unsupported_actions_keep_their_sources() -> Result<()> {
    let module = base_case(90.0, 85.0)?;
    let PioValue::DcPfInstance(base) = module.value() else {
        unreachable!()
    };
    let mut net = base.network().clone();
    // Switches allocate circuit IDs per ordered pair and resolve in either direction.
    for (a, b) in [(1, 2), (2, 1)] {
        net.switches_mut()
            .push(Switch::new(BusId(a), BusId(b), true));
    }
    net.assign_missing_component_ids();
    let index = PsseEquipmentIndex::new(&net);
    let con = selection(
        "expand.con",
        "\
CONTINGENCY 'ambiguous'
OPEN LINE FROM BUS 1 TO BUS 2 CIRCUIT 1
END
CONTINGENCY 'pair'
OPEN LINE FROM BUS 4 TO BUS 5 CIRCUIT 1
OPEN LINE FROM BUS 7 TO BUS 8 CIRCUIT 1
END
SINGLE BRANCH IN SUBSYSTEM 'central'
DOUBLE BRANCH IN SUBSYSTEM 'central'
END",
    )?;
    let PioValue::ContingencySet(cases) = con.value() else {
        unreachable!()
    };
    let PioValue::SubsystemSet(areas) = selection("area.sub", SUB)?.into_value() else {
        unreachable!()
    };
    let expanded = cases.expand_with(&index, &areas);
    assert_eq!(cases.automatic.len(), 2);
    assert_eq!(
        expanded.diagnostics[0].code(),
        "BUILD.CON.SPECIFICATION_EMPTY"
    );
    let resolved = expanded.set.resolve_with(&index);
    assert_eq!(resolved.cases.len(), 3);
    assert_eq!(
        resolved.cases[0].unresolved[0].reason,
        UnresolvedReason::AmbiguousBranch { matches: 2 }
    );
    assert!(resolved.diagnostics()[0].message().contains("ambiguous"));
    let rows = &expanded.set.cases;
    assert!(opening(&net, &rows[1], &resolved.cases[1]).is_err());
    assert_eq!(
        opening(&net, &rows[2], &resolved.cases[2])?,
        branch_id(
            &net,
            *index.branch_rows(BusId(5), BusId(6), "1").first().unwrap()
        )?
    );
    Ok(())
}

#[test]
fn dc_ir_rejects_an_override_before_replay_can_replace_it() -> Result<()> {
    let ac = powerio::to_ac_pf_instance(&parse(CASE)?)?.into_value();
    let mut specs = ac.specifications().to_vec();
    let row = ac
        .network()
        .buses()
        .iter()
        .position(|b| b.id == BusId(5))
        .unwrap();
    specs[row] = AcBusSpecification::Pq {
        p: -107.0,
        q: -30.0,
    };
    let (dc, _) = AcPfInstance::new(ac.network().clone(), specs)?.to_dc_pf();
    let module = PioModule::new(PioValue::DcPfInstance(dc.clone()));
    assert!(
        round_trip(&module)
            .err()
            .unwrap()
            .to_string()
            .contains("bus specification")
    );
    // A network replacement derives -90 MW from the original equipment.
    let id = branch_id(dc.network(), 0)?;
    let rebuilt = replay(&dc, id)?;
    assert_eq!(
        dc.specifications()[row],
        powerio::DcBusSpecification::NetActivePower { p_mw: -107.0 }
    );
    assert_eq!(
        rebuilt.specifications()[row],
        powerio::DcBusSpecification::NetActivePower { p_mw: -90.0 }
    );
    Ok(())
}
