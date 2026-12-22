//! Typed model from the vendored fixtures, checked against the OpenDSS
//! engine's own bus and node sets (dumped with opendssdirect 0.9.4 via
//! `dss.Circuit.AllBusNames()` and `dss.Bus.Nodes()` per bus after a
//! Redirect; tools/solve_dss.py documents the staging to reuse when the
//! engine changes).

use std::collections::BTreeMap;
use std::path::PathBuf;

mod helpers;
use helpers::{emit_dss, parse_dss_file, parse_dss_file_with_root, parse_dss_str};
use powerio_dist::{
    Configuration, CoordinateSpace, DistCoordsKind, DistWindingConn, IbrPrimeMover, IbrTopology,
    MulticonductorNetwork, ReactivePowerReference, ReactivePowerUnit,
};

fn fixture(rel: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../tests/data/dist")
        .join(rel)
}

fn parse(rel: &str) -> helpers::Parsed {
    parse_dss_file(fixture(rel)).expect("fixture parses")
}

fn temp_case_dir(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("powerio-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

/// Bus id (lowercased) → phase terminal names, excluding the materialized
/// grounded neutral, matching what the engine reports as the bus's nodes.
fn phase_terminals(net: &MulticonductorNetwork) -> BTreeMap<String, Vec<String>> {
    net.buses()
        .iter()
        .filter(|b| !b.id.starts_with("_pio_vsource_"))
        .map(|b| {
            (
                b.id.to_ascii_lowercase(),
                b.terminals
                    .iter()
                    .filter(|t| !b.grounded.contains(t))
                    .cloned()
                    .collect(),
            )
        })
        .collect()
}

#[test]
fn buscoords_promote_to_locations_and_write_a_sidecar() {
    let dir = temp_case_dir("dss-geo");
    std::fs::write(
        dir.join("master.dss"),
        "\
New Circuit.geo basekv=12.47 pu=1 phases=3 bus1=a
New Line.l1 bus1=a.1.2.3 bus2=b.1.2.3 phases=3 r1=0.1 x1=0.2 length=1 units=km
New Load.ld bus1=b.1.2.3 phases=3 conn=wye kv=7.2 kw=10 kvar=1
Buscoords coords.csv
",
    )
    .unwrap();
    std::fs::write(dir.join("coords.csv"), "a,-80,35\nb,-80.5,35.25\n").unwrap();

    let net = parse_dss_file(dir.join("master.dss")).unwrap();
    let geo = net.geo().as_ref().expect("geo metadata");
    assert_eq!(geo.space, CoordinateSpace::Unknown);
    assert_eq!(geo.kind, Some(DistCoordsKind::Source));
    assert!(
        net.warnings
            .iter()
            .any(|w| w.contains("fit longitude/latitude ranges")),
        "{:?}",
        net.warnings
    );
    let a = net.buses().iter().find(|b| b.id == "a").unwrap();
    assert_eq!(a.location.unwrap().x.to_bits(), (-80.0f64).to_bits());
    assert_eq!(a.location.unwrap().y.to_bits(), 35.0f64.to_bits());
    assert!(!a.extras.contains_key("x"));
    assert!(!a.extras.contains_key("y"));

    let out = emit_dss(&net);
    assert!(out.text.contains("Buscoords buscoords.csv"), "{}", out.text);
    assert_eq!(out.sidecars.len(), 1);
    assert_eq!(out.sidecars[0].path, "buscoords.csv");
    assert!(out.sidecars[0].text.contains("a,-80,35"));
    assert!(out.sidecars[0].text.contains("b,-80.5,35.25"));

    let out_dir = temp_case_dir("dss-geo-out");
    std::fs::write(out_dir.join("master.dss"), &out.text).unwrap();
    for sidecar in &out.sidecars {
        std::fs::write(out_dir.join(&sidecar.path), &sidecar.text).unwrap();
    }
    let reparsed = parse_dss_file(out_dir.join("master.dss")).unwrap();
    let b = reparsed.buses().iter().find(|b| b.id == "b").unwrap();
    assert_eq!(b.location.unwrap().x.to_bits(), (-80.5f64).to_bits());
    assert_eq!(b.location.unwrap().y.to_bits(), 35.25f64.to_bits());
}

#[test]
fn ieee13_matches_the_engine_bus_map() {
    let net = parse("opendss/ieee13/IEEE13Nodeckt.dss");
    // dss.Circuit.AllBusNames() + dss.Bus.Nodes() on the same fixture.
    let expected: BTreeMap<String, Vec<String>> = [
        ("611", vec!["3"]),
        ("632", vec!["1", "2", "3"]),
        ("633", vec!["1", "2", "3"]),
        ("634", vec!["1", "2", "3"]),
        ("645", vec!["2", "3"]),
        ("646", vec!["2", "3"]),
        ("650", vec!["1", "2", "3"]),
        ("652", vec!["1"]),
        ("670", vec!["1", "2", "3"]),
        ("671", vec!["1", "2", "3"]),
        ("675", vec!["1", "2", "3"]),
        ("680", vec!["1", "2", "3"]),
        ("684", vec!["1", "3"]),
        ("692", vec!["1", "2", "3"]),
        ("rg60", vec!["1", "2", "3"]),
        ("sourcebus", vec!["1", "2", "3"]),
    ]
    .into_iter()
    .map(|(k, v)| (k.to_string(), v.into_iter().map(String::from).collect()))
    .collect();
    assert_eq!(phase_terminals(&net), expected);

    assert_eq!(net.name().as_deref(), Some("IEEE13Nodeckt"));
    assert_eq!(net.sources().len(), 1);
    assert_eq!(net.transformers().len(), 5);
    assert_eq!(net.loads().len(), 15);
    assert_eq!(net.switches().as_slice(), []);
    assert_eq!(net.shunts().len(), 2);
    assert_eq!(net.lines().len(), 13); // 12 native lines plus source impedance

    // Source: 115 kV, pu=1.0001, 30 degrees.
    let vs = &net.sources()[0];
    let source_impedance = net
        .lines()
        .iter()
        .find(|l| l.name == "_pio_vsource_source_impedance")
        .unwrap();
    assert_eq!(source_impedance.bus_from, vs.bus);
    assert_eq!(source_impedance.bus_to, "SourceBus");
    let vln = 115_000.0 / 3f64.sqrt() * 1.0001;
    assert!((vs.v_magnitude[0] - vln).abs() < 1e-6);
    assert!((vs.v_angle[0].sin() - (390.0_f64 / 57.295_779_51).sin()).abs() < 1e-12);
    assert!((vs.v_angle[1].sin() - (270.0_f64 / 57.295_779_51).sin()).abs() < 1e-12);

    // Line 650632: mtx601 (ohm per mile), 2000 ft. r11 = 0.3465/1609.344
    // ohm/m; length = 2000*0.3048 m. Product must match the engine.
    let line = net.lines().iter().find(|l| l.name == "650632").unwrap();
    assert!((line.length - 2000.0 * 0.3048).abs() < 1e-9);
    let code = net.linecode(&line.linecode).unwrap();
    let r11_total = code.r_series[0][0] * line.length;
    assert!((r11_total - 0.3465 * 2000.0 / 5280.0).abs() < 1e-9);

    // The switch line 671692 carries its ampacity.
    let sw = net.lines().iter().find(|l| l.name == "671692").unwrap();
    let code = net.linecode(&sw.linecode).unwrap();
    assert!(code.r_series[0][0] * sw.length > 0.0);

    // Bus coordinates promote out of extras into the typed field.
    let b = net.bus("611").unwrap();
    assert!(b.location.is_some());
    assert!(!b.extras.contains_key("x"));
    assert!(!b.extras.contains_key("y"));

    // Load 671 is 3 phase delta: 1155 kW total, 660 kvar.
    let l671 = net.loads().iter().find(|l| l.name == "671").unwrap();
    assert_eq!(l671.configuration, Configuration::Delta);
    assert_eq!(l671.terminal_map, vec!["1", "2", "3"]);
    let p: f64 = l671.p_nom.iter().sum();
    assert!((p - 1_155_000.0).abs() < 1e-6);

    // Load 611 is single phase wye on node 3 with grounded return.
    let l611 = net.loads().iter().find(|l| l.name == "611").unwrap();
    assert_eq!(l611.configuration, Configuration::SinglePhase);
    assert_eq!(l611.terminal_map, vec!["3", "4"]);
    let b611 = net.bus("611").unwrap();
    assert_eq!(b611.grounded, vec!["4"]);

    // Substation transformer: delta primary, wye secondary.
    let sub = net
        .transformers()
        .iter()
        .find(|t| t.name.eq_ignore_ascii_case("sub"))
        .unwrap();
    assert_eq!(sub.windings.len(), 2);
    assert_eq!(sub.windings[0].conn, DistWindingConn::Delta);
    assert_eq!(sub.windings[1].conn, DistWindingConn::Wye);
    assert!((sub.windings[0].v_ref - 115_000.0).abs() < 1e-9);
    assert!((sub.windings[1].v_ref - 4160.0).abs() < 1e-9);
}

#[test]
fn ieee34_and_ieee123_bus_counts_match_the_engine() {
    let net34 = parse("opendss/ieee34/ieee34Mod1.dss");
    assert_eq!(phase_terminals(&net34).len(), 37);
    let t34 = phase_terminals(&net34);
    assert_eq!(t34["810"], vec!["2"]);
    assert_eq!(t34["864"], vec!["1"]);
    assert_eq!(t34["890"], vec!["1", "2", "3"]);

    let net123 = parse("opendss/ieee123/IEEE123Master.dss");
    assert_eq!(phase_terminals(&net123).len(), 132);
    let t123 = phase_terminals(&net123);
    assert_eq!(t123["25r"], vec!["1", "3"]);
    assert_eq!(t123["36"], vec!["1", "2"]);
    assert_eq!(t123["94_open"], vec!["1"]);
    assert_eq!(net123.loads().len(), 91);
}

#[test]
fn defaults_materialize_with_provenance() {
    let net = parse("micro/defaults_degenerate.dss");

    // New Line.l_default bus1=sourcebus bus2=b2: every electrical value is
    // the constructor default, materialized and recorded.
    let line = net.lines().iter().find(|l| l.name == "l_default").unwrap();
    assert!((line.length - 1.0).abs() < 1e-12);
    let code = net.linecode(&line.linecode).unwrap();
    // Sequence defaults: diag (2*0.058 + 0.1784)/3, off diag (0.1784-0.058)/3.
    assert!((code.r_series[0][0] - 0.098_133_333_333_333_33).abs() < 1e-12);
    assert!((code.r_series[0][1] - 0.040_133_333_333_333_33).abs() < 1e-12);
    assert!((code.x_series[0][0] - 0.2153).abs() < 1e-12);
    let d = &net.defaulted()["line.l_default"];
    assert!(d.contains(&"length") && d.contains(&"r1"));

    // New Load.ld_default bus1=b2: kv, kw, pf all defaulted.
    let load = net.loads().iter().find(|l| l.name == "ld_default").unwrap();
    let p: f64 = load.p_nom.iter().sum();
    let q: f64 = load.q_nom.iter().sum();
    assert!((p - 10_000.0).abs() < 1e-9);
    // q = kw * tan(acos(0.88))
    assert!((q - 10_000.0 * 0.88f64.acos().tan()).abs() < 1e-6);
    let d = &net.defaulted()["load.ld_default"];
    assert!(d.contains(&"kv") && d.contains(&"kw") && d.contains(&"pf"));

    // New Transformer.t_default buses=(b2, b3): 12.47 kV / 1000 kVA wye-wye.
    let t = net
        .transformers()
        .iter()
        .find(|t| t.name == "t_default")
        .unwrap();
    assert_eq!(t.windings.len(), 2);
    assert!((t.windings[0].v_ref - 12_470.0).abs() < 1e-9);
    assert!((t.windings[0].s_rating - 1_000_000.0).abs() < 1e-9);
    assert_eq!(t.windings[0].conn, DistWindingConn::Wye);
    assert!((t.xsc_pct[0] - 7.0).abs() < 1e-12);
    let d = &net.defaulted()["transformer.t_default"];
    assert!(d.contains(&"kv") && d.contains(&"kva") && d.contains(&"xhl"));

    // The default circuit source.
    let vs = &net.sources()[0];
    assert!((vs.v_magnitude[0] - 115_000.0 / 3f64.sqrt()).abs() < 1e-9);
    assert_eq!(
        net.lines()
            .iter()
            .find(|l| l.bus_from == vs.bus)
            .unwrap()
            .bus_to,
        "sourcebus"
    );
}

#[test]
fn transformer_xscarray_preserves_every_pair_after_mutation() {
    for (count, array) in [(2, "8"), (3, "8 9 6"), (4, "8 9 10 6 7 4")] {
        let source = format!(
            "New Circuit.test basekv=115\nNew Transformer.t phases=3 windings={count} xscarray=[{array}]"
        );
        let mut parsed = parse_dss_str(&source);
        let expected: Vec<f64> = array
            .split_whitespace()
            .map(|v| v.parse().unwrap())
            .collect();
        assert_eq!(parsed.transformers()[0].xsc_pct, expected);
        assert!(!parsed.transformers()[0].extras.contains_key("xscarray"));
        parsed.transformers_mut()[0].xsc_pct[0] = 11.0;
        let emitted = emit_dss(&parsed);
        let restored = parse_dss_str(&emitted.text);
        let mut changed = expected;
        changed[0] = 11.0;
        assert_eq!(restored.transformers()[0].xsc_pct, changed);
    }
}

#[test]
fn transformer_reactances_follow_opendss_edit_boundaries() {
    let cases = [
        ("windings=3 xscarray=[8 9 6] xhl=11", vec![11.0, 35.0, 30.0]),
        ("windings=3 xhl=11 xscarray=[8 9 6]", vec![11.0, 35.0, 30.0]),
        (
            "windings=3 xhl=11\nEdit Transformer.t xscarray=[8 9 6]",
            vec![8.0, 9.0, 6.0],
        ),
        (
            "windings=3 xscarray=[8 9 6]\nEdit Transformer.t xhl=11",
            vec![11.0, 35.0, 30.0],
        ),
        (
            "windings=4 xscarray=[8 9 10 6 7 4]\nEdit Transformer.t xhl=11",
            vec![8.0, 9.0, 10.0, 6.0, 7.0, 4.0],
        ),
        ("windings=4", vec![7.0, 30.0, 30.0, 30.0, 30.0, 30.0]),
        ("windings=3", vec![7.0, 30.0, 30.0]),
        (
            "windings=4 xscarray=[8 9 10 6 7 4] windings=3",
            vec![8.0, 9.0, 10.0],
        ),
    ];
    for (properties, expected) in cases {
        let parsed = parse_dss_str(&format!("New Circuit.test\nNew Transformer.t {properties}"));
        assert_eq!(parsed.transformers()[0].xsc_pct, expected, "{properties}");
    }
}

#[test]
fn three_winding_zero_leakage_pairs_survive_a_typed_edit_through_xscarray() {
    // The reader raises a scalar zero xhl, xht or xlt to the OpenDSS defaults
    // (7, 35 and 30 percent), so a zero pair must go out in the array form.
    let source =
        "New Circuit.test basekv=115\nNew Transformer.t phases=3 windings=3 xscarray=[8 9 6]";
    for leakage in [
        [0.0, 0.0, 1.0],
        [0.0, 5.0, 6.0],
        [4.0, 0.0, 6.0],
        [4.0, 5.0, 0.0],
    ] {
        let mut parsed = parse_dss_str(source);
        parsed.transformers_mut()[0].xsc_pct = leakage.to_vec();
        let emitted = emit_dss(&parsed);
        assert!(
            emitted.text.contains("xscarray=(") && !emitted.text.contains("xhl="),
            "{leakage:?}: {}",
            emitted.text
        );
        let restored = parse_dss_str(&emitted.text);
        assert_eq!(restored.transformers()[0].xsc_pct, leakage, "{leakage:?}");
    }
    // Without a zero pair the scalar spelling is unchanged.
    let mut parsed = parse_dss_str(source);
    parsed.transformers_mut()[0].xsc_pct = vec![4.0, 5.0, 6.0];
    let emitted = emit_dss(&parsed);
    assert!(
        emitted.text.contains("xhl=4 xht=5 xlt=6"),
        "{}",
        emitted.text
    );
}

#[test]
fn transformer_xscarray_wrong_dimensions_report_defaulting() {
    let parsed = parse_dss_str("New Circuit.test\nNew Transformer.t windings=4 xscarray=[8 8 8]");
    assert!(
        parsed
            .diagnostics
            .iter()
            .any(|d| d.message().contains("xscarray has 3 values; expected 6"))
    );
}

#[test]
fn micro_transformers_type_correctly() {
    let net = parse("micro/xfmr_center_tap.dss");
    let t = net.transformers().iter().find(|t| t.name == "t1").unwrap();
    assert_eq!(t.windings.len(), 3);
    assert_eq!(t.phases, 1);
    assert!((t.windings[0].v_ref - 7200.0).abs() < 1e-9);
    assert!((t.windings[1].v_ref - 120.0).abs() < 1e-9);
    // Winding 2 is secondary.1.0, winding 3 is secondary.0.2 (reversed).
    assert_eq!(t.windings[1].terminal_map, vec!["1", "4"]);
    assert_eq!(t.windings[2].terminal_map, vec!["4", "2"]);
    assert_eq!(t.xsc_pct.len(), 3);

    let net = parse("micro/xfmr_wye_delta.dss");
    let t = net.transformers().iter().find(|t| t.name == "t1").unwrap();
    assert_eq!(t.windings[0].conn, DistWindingConn::Wye);
    assert_eq!(t.windings[1].conn, DistWindingConn::Delta);
    // Delta side lists only the phase conductors.
    assert_eq!(t.windings[1].terminal_map, vec!["1", "2", "3"]);
    // Wye side default neutral is grounded.
    assert_eq!(t.windings[0].terminal_map, vec!["1", "2", "3", "4"]);
}

#[test]
fn switch_control_actions_remain_excluded_from_the_fixed_circuit() {
    let net = parse("micro/switch.dss");
    assert_eq!(net.switches().as_slice(), []);
    for name in ["sw_closed", "sw_open"] {
        let line = net.lines().iter().find(|l| l.name == name).unwrap();
        assert!(net.linecode(&line.linecode).unwrap().r_series[0][0] > 0.0);
    }
    assert!(
        net.warnings
            .iter()
            .any(|w| w.contains("active control execution is excluded"))
    );
}

#[test]
fn explicit_switch_state_is_not_silently_replaced_by_control_action() {
    for props in [
        "action=close state=open",
        "state=open action=close",
        "state=closed",
        "state=open enabled=no",
        "enabled=no state=open",
        "state=open\ndisable swtcontrol.s1",
    ] {
        let text = format!(
            "New Circuit.c\nNew Line.sw bus1=sourcebus bus2=b2 switch=y\nNew SwtControl.s1 SwitchedObj=Line.sw {props}"
        );
        let error = powerio_dist::parse(
            powerio_core::Source::from_memory("state.dss", text.into_bytes()).unwrap(),
        )
        .unwrap_err();
        assert!(
            error
                .diagnostics()
                .iter()
                .any(|d| d.code() == "READ.DSS.LINE_UNRESOLVED")
        );
    }
}

#[test]
#[allow(clippy::float_cmp)]
fn four_wire_line_keeps_the_neutral() {
    let net = parse("micro/fourwire_linecode.dss");
    let line = net.lines().iter().find(|l| l.name == "l1").unwrap();
    assert_eq!(line.terminal_map_from, vec!["1", "2", "3", "4"]);
    assert_eq!(line.terminal_map_to, vec!["1", "2", "3", "4"]);
    let code = net.linecode(&line.linecode).unwrap();
    assert_eq!(code.n_conductors, 4);
    // km units: 0.211 ohm/km = 2.11e-4 ohm/m on the diagonal.
    assert!((code.r_series[0][0] - 0.211e-3).abs() < 1e-12);
    assert_eq!(line.i_max.as_ref().unwrap()[0], 240.0);
    // The load on phase 1 returns through terminal 4, not ground.
    let la = net.loads().iter().find(|l| l.name == "la").unwrap();
    assert_eq!(la.terminal_map, vec!["1", "4"]);
}

/// BMOPFTools#332: a line without `phases=` takes its conductor count from
/// the referenced linecode (FetchLineCode assigns NPhases), so a 4-wire bus
/// list keeps the neutral and the map length matches the 4x4 matrices.
#[test]
fn line_conductor_count_follows_linecode() {
    use crate::helpers::parse_dss_str;
    let base = "Clear\n\
                New Circuit.c basekv=0.4 pu=1.0 phases=3 bus1=src\n\
                New Linecode.4w nphases=4 units=m\n\
                ~ rmatrix=[0.5|0.02 0.5|0.02 0.02 0.5|0.02 0.02 0.02 0.5]\n";

    let net = parse_dss_str(&format!(
        "{base}New Line.l1 bus1=src.1.2.3.4 bus2=lb.1.2.3.4 linecode=4w length=500 units=m\n"
    ));
    let l = &net.lines()[0];
    assert_eq!(l.terminal_map_from, vec!["1", "2", "3", "4"]);
    assert_eq!(l.terminal_map_to, vec!["1", "2", "3", "4"]);
    let lb = net.buses().iter().find(|b| b.id == "lb").unwrap();
    assert_eq!(lb.terminals, vec!["1", "2", "3", "4"]);

    // No bus dot list: all four conductors default to nodes 1..=4.
    let net = parse_dss_str(&format!(
        "{base}New Line.l1 bus1=src bus2=lb linecode=4w length=500 units=m\n"
    ));
    assert_eq!(net.lines()[0].terminal_map_to, vec!["1", "2", "3", "4"]);

    // Native error 18101 refuses resizing a matrix line after LineCode.
    let invalid = format!(
        "{base}New Line.l1 bus1=src.1.2.3.4 bus2=lb.1.2.3.4 linecode=4w phases=3 length=500 units=m\n"
    );
    let error = powerio_dist::parse(
        powerio_core::Source::from_memory("invalid.dss", invalid.into_bytes()).unwrap(),
    )
    .unwrap_err();
    assert!(
        error
            .diagnostics()
            .iter()
            .any(|d| d.code() == "READ.DSS.LINE_UNRESOLVED")
    );
    // A later LineCode assignment supplies its own conductor count.
    let net = parse_dss_str(&format!(
        "{base}New Line.l1 bus1=src.1.2.3.4 bus2=lb.1.2.3.4 phases=3 linecode=4w length=500 units=m\n"
    ));
    assert_eq!(net.lines()[0].terminal_map_to, vec!["1", "2", "3", "4"]);

    // A switch's linecode is ignored for impedance yet still fixes the
    // conductor count. The unrated linecode declares no emergency rating,
    // and switch status does not declare one either (#762).
    let net = parse_dss_str(&format!(
        "{base}New Line.s1 bus1=src.1.2.3.4 bus2=lb.1.2.3.4 linecode=4w switch=yes\n"
    ));
    let switch_line = net.lines().iter().find(|l| l.name == "s1").unwrap();
    assert_eq!(switch_line.terminal_map_to, vec!["1", "2", "3", "4"]);
    assert_eq!(switch_line.i_max, None);
}

#[test]
fn pvsystem_and_invcontrol_type_to_ibr_profile() {
    use crate::helpers::parse_dss_str;
    let net = parse_dss_str(
        "New Circuit.c basekv=0.416 phases=3 bus1=sourcebus\n\
         New PVSystem.pv1 bus1=loadbus.1.2.3.4 phases=3 conn=wye kv=0.416 kva=30 pmpp=24 \
             irradiance=1 %pmpp=100 kvarMax=12 kvarMaxAbs=9 WattPriority=No \
             VarFollowInverter=Yes %PminNoVars=10 %PminkvarMax=50\n\
         New XYcurve.vv npts=4 Xarray=[0.92 0.98 1.02 1.08] Yarray=[0.44 0 0 -0.44]\n\
         New InvControl.ivc DERList=[PVSystem.pv1] mode=VOLTVAR vvc_curve1=vv \
             RefReactivePower=VARMAX voltage_curvex_ref=rated monVoltageCalc=AVG\n",
    );

    assert_eq!(net.ibrs().len(), 1, "{:?}", net.warnings);
    assert_eq!(net.control_profiles().len(), 1);
    let ibr = &net.ibrs()[0];
    assert_eq!(ibr.name, "pv1");
    assert_eq!(ibr.bus, "loadbus");
    assert_eq!(ibr.terminal_map, vec!["1", "2", "3", "4"]);
    assert_eq!(ibr.topology, IbrTopology::FourLeg);
    assert_eq!(ibr.prime_mover, IbrPrimeMover::Pv);
    assert_eq!(ibr.s_max, vec![10_000.0; 3]);
    assert_eq!(ibr.p_avail, Some(24_000.0));
    assert_eq!(ibr.p_max.as_deref(), Some(&[8_000.0, 8_000.0, 8_000.0][..]));
    assert_eq!(ibr.q_max.as_deref(), Some(&[4_000.0, 4_000.0, 4_000.0][..]));
    assert_eq!(
        ibr.q_min.as_deref(),
        Some(&[-3_000.0, -3_000.0, -3_000.0][..])
    );
    assert_eq!(ibr.control_profile.as_deref(), Some("ivc"));
    assert!(!ibr.extras.contains_key("%pminnovars"));
    assert!(!ibr.extras.contains_key("%pminkvarmax"));

    let profile = &net.control_profiles()[0];
    let vv = profile.volt_var.as_ref().expect("volt var profile");
    let base_v = 416.0 / 3f64.sqrt();
    let expected = [0.92, 0.98, 1.02, 1.08].map(|v| v * base_v);
    for (actual, expected) in vv.breakpoints.iter().zip(expected) {
        assert!((actual - expected).abs() < 1e-9, "{actual} != {expected}");
    }
    assert_eq!(vv.q_limits, vec![-0.44, 0.44]);
    assert_eq!(vv.q_unit, Some(ReactivePowerUnit::VaFraction));
    assert_eq!(vv.q_ref, Some(ReactivePowerReference::VarMax));
    assert_eq!(vv.p_min_for_q, Some(10.0));
    assert_eq!(vv.p_min_for_q_max, Some(50.0));
    assert!(
        net.untyped_objects()
            .iter()
            .all(|o| !matches!(o.class.as_str(), "pvsystem" | "xycurve" | "invcontrol")),
        "{:?}",
        net.untyped_objects()
    );
}

#[test]
fn ten_conductor_linecode_types() {
    let net = parse("micro/linecode_10x10.dss");
    let line = net.lines().iter().find(|l| l.name == "l10").unwrap();
    let code = net.linecode(&line.linecode).unwrap();
    assert_eq!(code.n_conductors, 10);
    assert_eq!(code.r_series.len(), 10);
    assert!((code.r_series[9][9] - 0.25e-3).abs() < 1e-12);
    let line = net.lines().iter().find(|l| l.name == "l10").unwrap();
    assert_eq!(line.terminal_map_to.len(), 10);
}

#[test]
#[allow(clippy::float_cmp)]
fn grounding_reactor_types_as_an_inductive_shunt() {
    use crate::helpers::parse_dss_str;
    let net = parse_dss_str(
        "New Circuit.c basekv=4.16\n\
         New Reactor.rx bus1=b2 phases=3 kvar=900 kv=4.16\n",
    );
    let sh = net
        .shunts()
        .iter()
        .find(|s| s.name.eq_ignore_ascii_case("rx"))
        .expect("reactor typed as a shunt");
    // Inductive: the diagonal susceptance is negative, the capacitor's mirror.
    let v_phase = 4.16e3 / 3f64.sqrt();
    let expected = -900e3 / 3.0 / (v_phase * v_phase);
    assert!((sh.b[0][0] - expected).abs() < 1e-12, "{}", sh.b[0][0]);
    assert_eq!(sh.g[0][0], 0.0);
    // No silent loss: nothing falls through to the untyped layer.
    assert!(
        net.untyped_objects().is_empty(),
        "{:?}",
        net.untyped_objects()
    );
}

#[test]
fn reactor_defaults_are_materialized_and_recorded() {
    use crate::helpers::parse_dss_str;
    let net = parse_dss_str("New Circuit.c basekv=12.47\nNew Reactor.rd bus1=b2\n");
    assert!(
        net.shunts()
            .iter()
            .any(|s| s.name.eq_ignore_ascii_case("rd"))
    );
    let recorded = net
        .defaulted()
        .iter()
        .find(|(k, _)| k.eq_ignore_ascii_case("reactor.rd"))
        .map(|(_, v)| v)
        .expect("defaults recorded for the reactor");
    assert!(recorded.contains(&"kvar"), "{recorded:?}");
    assert!(recorded.contains(&"kv"), "{recorded:?}");
}

#[test]
#[allow(clippy::float_cmp)]
fn grounding_impedance_reactors_type_as_conductive_shunts() {
    use crate::helpers::parse_dss_str;
    let net = parse_dss_str(
        "New Circuit.c basekv=0.4\n\
         New Reactor.tx_busgrounding_B179 phases=1 bus1=B179.4 bus2=B179.0 r=0.3 x=0.0\n\
         New Reactor.loadbusgrounding_B3230 phases=1 bus1=B3230.4 bus2=B3230.0 r=10.0 x=0.0\n\
         New Reactor.loadbusgrounding_B2656 phases=1 bus1=B2656.4 bus2=B2656.0 r=10.0 x=0.0\n",
    );
    assert_eq!(net.shunts().len(), 3, "{:?}", net.warnings);
    assert!(
        net.untyped_objects()
            .iter()
            .all(|o| !o.class.eq_ignore_ascii_case("reactor"))
    );
    let first = net
        .shunts()
        .iter()
        .find(|s| s.name == "tx_busgrounding_B179")
        .unwrap();
    assert_eq!(first.bus, "B179");
    assert_eq!(first.terminal_map, vec!["4"]);
    assert_eq!(first.g[0][0], 1.0 / 0.3);
    assert_eq!(first.b[0][0], 0.0);
    let second = net
        .shunts()
        .iter()
        .find(|s| s.name == "loadbusgrounding_B3230")
        .unwrap();
    assert_eq!(second.terminal_map, vec!["4"]);
    assert_eq!(second.g[0][0], 0.1);
    assert_eq!(second.b[0][0], 0.0);
}

#[test]
fn grounding_reactor_with_rx_uses_admittance_inverse() {
    use crate::helpers::parse_dss_str;
    let net = parse_dss_str(
        "New Circuit.c basekv=4.16\nNew Reactor.rz bus1=b2.1 bus2=b2.0 phases=1 r=3 x=4\n",
    );
    let sh = net.shunts().iter().find(|s| s.name == "rz").unwrap();
    assert!((sh.g[0][0] - 0.12).abs() < 1e-12, "{}", sh.g[0][0]);
    assert!((sh.b[0][0] + 0.16).abs() < 1e-12, "{}", sh.b[0][0]);
}

#[test]
fn grounding_reactor_bus2_uses_the_dss_fill_rule() {
    use crate::helpers::parse_dss_str;
    let net = parse_dss_str(
        "New Circuit.c basekv=4.16\n\
         New Reactor.rz bus1=b2.1.2.3 bus2=b2.0 phases=3 r=3 x=4\n",
    );
    // Only the first return is ground: native fills the remaining entries
    // with phases 2 and 3, so this is a series-port equivalent, not a bank of
    // three grounding shunts.
    let line = net
        .lines()
        .iter()
        .find(|line| line.name == "_pio_reactor_rz")
        .unwrap();
    assert_eq!(line.bus_from, "b2");
    assert_eq!(line.bus_to, "b2");
    assert_eq!(line.terminal_map_from, ["1", "2", "3"]);
    assert_eq!(line.terminal_map_to, ["4", "2", "3"]);
    assert!(net.shunts().iter().all(|s| s.name != "rz"));

    let net = parse_dss_str(
        "New Circuit.c basekv=4.16\n\
         New Reactor.rz bus1=b2.1.2.3 bus2=b2.0.0.0 phases=3 r=3 x=4\n",
    );
    let sh = net.shunts().iter().find(|s| s.name == "rz").unwrap();
    assert_eq!(sh.terminal_map, vec!["1", "2", "3"]);
}

#[test]
#[allow(clippy::float_cmp)]
fn default_phase_single_terminal_reactor_preserves_physical_neutral() {
    let net = parse("micro/neutral_grounding_reactor.dss");
    assert!(
        net.untyped_objects()
            .iter()
            .all(|o| !o.name.eq_ignore_ascii_case("source_neutral")),
        "{:?}",
        net.warnings
    );

    let source = net
        .buses()
        .iter()
        .find(|b| b.id.eq_ignore_ascii_case("sourcebus"))
        .unwrap();
    assert_eq!(source.terminals, vec!["1", "2", "3", "4", "5"]);
    assert_eq!(source.grounded, vec!["5"]);

    let vs = &net.sources()[0];
    assert_eq!(vs.terminal_map, vec!["1", "2", "3"]);
    assert_ne!(vs.bus, source.id);
    assert!(vs.reference_terminal.is_none());

    let line = net.lines().iter().find(|l| l.name == "l1").unwrap();
    assert_eq!(line.terminal_map_from, vec!["1", "2", "3", "4"]);

    let sh = net
        .shunts()
        .iter()
        .find(|s| s.name == "source_neutral")
        .unwrap();
    assert_eq!(sh.terminal_map, vec!["4"]);
    assert!((sh.g[0][0] - 1000.0).abs() < 1e-9, "{}", sh.g[0][0]);
    assert_eq!(sh.b[0][0], 0.0);

    let out = emit_dss(&net);
    assert!(
        !out.warnings.iter().any(|w| w.contains("source_neutral")),
        "{:?}",
        out.warnings
    );
    assert!(out.text.contains("New Line.l1 bus1=sourcebus.1.2.3.4"));
    assert!(
        out.text
            .contains("New Reactor.source_neutral bus1=sourcebus.4 bus2=sourcebus.0 phases=1"),
        "{}",
        out.text
    );
}

#[test]
fn zero_impedance_grounding_reactor_stays_untyped() {
    use crate::helpers::parse_dss_str;
    let net = parse_dss_str(
        "New Circuit.c basekv=4.16\nNew Reactor.rz bus1=b2.1 bus2=b2.0 phases=1 r=0 x=0\n",
    );
    assert!(net.untyped_objects().iter().any(|o| o.name == "rz"));
    assert!(net.shunts().iter().all(|s| s.name != "rz"));
    assert!(net.warnings.iter().any(|w| w.contains("zero impedance")));
}

#[test]
fn grounding_reactor_with_unparseable_rx_stays_untyped() {
    use crate::helpers::parse_dss_str;
    // A non-numeric `r` fails to evaluate; substituting 0 would emit a lossless
    // grounding reactor, so the object stays untyped with a warning instead.
    let net = parse_dss_str(
        "New Circuit.c basekv=4.16\n\
         New Reactor.rz bus1=b2.1 bus2=b2.0 phases=1 r=notanumber x=4\n",
    );
    assert!(net.untyped_objects().iter().any(|o| o.name == "rz"));
    assert!(net.shunts().iter().all(|s| s.name != "rz"));
    assert!(
        net.warnings
            .iter()
            .any(|w| w.contains("reactor rz") && w.contains("does not evaluate"))
    );
}

#[test]
fn delta_capacitor_and_reactor_type_as_shunt_matrices() {
    use crate::helpers::parse_dss_str;
    let net = parse_dss_str(
        "New Circuit.c basekv=4.16\n\
         New Capacitor.capd bus1=b2.1.2.3 phases=3 conn=delta kvar=900 kv=4.16\n\
         New Reactor.rxd bus1=b3.1.2.3 phases=3 conn=delta kvar=600 kv=4.16\n",
    );
    assert_eq!(net.shunts().len(), 2, "{:?}", net.warnings);
    assert!(
        net.untyped_objects()
            .iter()
            .all(|o| o.name != "capd" && o.name != "rxd")
    );
    let cap = net.shunts().iter().find(|s| s.name == "capd").unwrap();
    assert_eq!(cap.terminal_map, vec!["1", "2", "3"]);
    assert!(cap.b[0][0] > 0.0, "{:?}", cap.b);
    assert!(cap.b[0][1] < 0.0, "{:?}", cap.b);
    assert!((cap.b[0][0] + cap.b[0][1] + cap.b[0][2]).abs() < 1e-12);
    let rx = net.shunts().iter().find(|s| s.name == "rxd").unwrap();
    assert!(rx.b[0][0] < 0.0, "{:?}", rx.b);
    assert!(rx.b[0][1] > 0.0, "{:?}", rx.b);
}

#[test]
fn series_and_non_ground_impedance_reactors_stay_untyped() {
    use crate::helpers::parse_dss_str;
    // Series reactor (bus2): deferred, like the series capacitor.
    let net = parse_dss_str(
        "New Circuit.c basekv=4.16\nNew Reactor.rs bus1=b2 bus2=b3 phases=3 kvar=900 kv=4.16\n",
    );
    assert!(net.untyped_objects().iter().any(|o| o.name == "rs"));
    assert!(net.shunts().iter().all(|s| s.name != "rs"));
    assert!(
        net.warnings
            .iter()
            .any(|w| w.contains("reactor rs") && w.contains("series"))
    );
    // Impedance form without an explicit ground return is not a shunt.
    let net =
        parse_dss_str("New Circuit.c basekv=4.16\nNew Reactor.rz bus1=b2 phases=3 r=0.1 x=5\n");
    assert!(net.untyped_objects().iter().any(|o| o.name == "rz"));
    assert!(
        net.warnings
            .iter()
            .any(|w| w.contains("reactor rz") && w.contains("impedance form"))
    );
    // `parallel` and `rp` are modifiers, not an impedance SpecType: a kvar
    // reactor that also sets them still types as an inductive shunt.
    let net = parse_dss_str(
        "New Circuit.c basekv=4.16\n\
         New Reactor.rmod bus1=b2 phases=3 kvar=900 kv=4.16 parallel=yes rp=1000\n",
    );
    assert!(net.shunts().iter().any(|s| s.name == "rmod"));
    assert!(net.untyped_objects().iter().all(|o| o.name != "rmod"));
}

/// A case whose include redirects to itself twice expands into a binary tree
/// of the depth limit: bounded per branch, unbounded in total. The reader stops
/// at the include budget and says so, rather than running until the process is
/// killed. This is the confined file path, which is the reachable one.
#[test]
fn a_self_redirecting_case_file_returns() {
    let dir = temp_case_dir("dss-include-bomb");
    std::fs::write(dir.join("a.dss"), "Redirect a.dss\nRedirect a.dss\n").unwrap();
    std::fs::write(dir.join("root.dss"), "New Circuit.bomb\nRedirect a.dss\n").unwrap();

    let error =
        powerio_dist::parse(powerio_core::Source::open(dir.join("root.dss")).unwrap()).unwrap_err();
    assert!(
        error
            .diagnostics()
            .iter()
            .any(|w| w.message().contains("include budget")),
        "{:?}",
        error.diagnostics()
    );
    assert_eq!(
        error
            .diagnostics()
            .iter()
            .filter(|d| d.code() == "READ.DSS.INCLUDE_BUDGET")
            .count(),
        1
    );
}

/// `Clear` resets the findings along with the objects, so a case that spends
/// the include budget and then clears must restate the refusal: the counters
/// live on the executor and keep refusing every later include, so without it
/// the reader returns a network missing everything those includes carried, with
/// nothing in `warnings` and nothing for `powerio package` to lift into an
/// `Error` finding.
#[test]
fn a_clear_after_the_include_budget_does_not_erase_the_refusal() {
    let dir = temp_case_dir("dss-include-bomb-clear");
    std::fs::write(dir.join("a.dss"), "Redirect a.dss\nRedirect a.dss\n").unwrap();
    std::fs::write(dir.join("lines.dss"), "New Line.after bus1=b1 bus2=b2\n").unwrap();
    std::fs::write(
        dir.join("root.dss"),
        "New Circuit.bomb\nRedirect a.dss\nClear\nNew Circuit.after\nRedirect lines.dss\n",
    )
    .unwrap();

    let error =
        powerio_dist::parse(powerio_core::Source::open(dir.join("root.dss")).unwrap()).unwrap_err();
    assert!(
        error
            .diagnostics()
            .iter()
            .any(|w| w.message().contains("include budget")),
        "the refusal survives the Clear: {:?}",
        error.diagnostics()
    );
    assert_eq!(
        error
            .diagnostics()
            .iter()
            .filter(|d| d.code() == "READ.DSS.INCLUDE_BUDGET")
            .count(),
        1,
        "restated once, not once per refused include"
    );
}

const FEEDER_DECK: &str = "\
New Circuit.split basekv=12.47 pu=1 phases=3 bus1=a
Redirect ../shared/linecodes.dss
New Line.l1 bus1=a.1.2.3 bus2=b.1.2.3 phases=3 linecode=lc1 length=1 units=km
";

const SHARED_LINECODES: &str = "New Linecode.lc1 nphases=3 r1=0.1 x1=0.2\n";

/// A case split across a feeder directory and a shared component directory
/// parses under an include root at their shared parent, and reads the same as
/// the merged deck.
#[test]
fn a_widened_include_root_admits_a_shared_sibling_include() {
    let root = temp_case_dir("dss-include-root");
    std::fs::create_dir_all(root.join("feeder")).unwrap();
    std::fs::create_dir_all(root.join("shared")).unwrap();
    std::fs::write(root.join("feeder/f.dss"), FEEDER_DECK).unwrap();
    std::fs::write(root.join("shared/linecodes.dss"), SHARED_LINECODES).unwrap();

    let net = parse_dss_file_with_root(root.join("feeder/f.dss"), &root).unwrap();
    assert!(
        !net.diagnostics
            .iter()
            .any(|d| d.severity() == powerio_core::DiagnosticSeverity::Error),
        "{:?}",
        net.diagnostics
    );

    let merged = crate::helpers::parse_dss_str(&FEEDER_DECK.replace(
        "Redirect ../shared/linecodes.dss",
        SHARED_LINECODES.trim_end(),
    ));
    assert_eq!(
        net.emit_value(powerio_dist::DistTargetFormat::Dss).text,
        merged.emit_value(powerio_dist::DistTargetFormat::Dss).text
    );
}

/// The widened root is still a boundary: an include that climbs past it is
/// refused, and the refusal names the boundary in force.
#[test]
fn a_widened_include_root_still_refuses_escapes_past_it() {
    let outer = temp_case_dir("dss-include-root-escape");
    let root = outer.join("root");
    std::fs::create_dir_all(root.join("feeder")).unwrap();
    std::fs::write(outer.join("secret.dss"), "New Line.leaked bus1=x bus2=y\n").unwrap();
    std::fs::write(
        root.join("feeder/f.dss"),
        "New Circuit.esc\nRedirect ../../secret.dss\n",
    )
    .unwrap();

    let error = powerio_dist::parse(
        powerio_core::Source::open(root.join("feeder/f.dss"))
            .unwrap()
            .with_acquisition_root(&root)
            .unwrap(),
    )
    .unwrap_err();
    assert!(
        error
            .diagnostics()
            .iter()
            .any(|w| w.message().contains("escapes the include root")),
        "{:?}",
        error.diagnostics()
    );
    assert_eq!(
        error
            .diagnostics()
            .iter()
            .filter(|d| d.code() == "READ.DSS.INCLUDE_REFUSED")
            .count(),
        1
    );
}

/// A symlink planted under the widened root pointing outside it is refused:
/// canonicalization still runs against the root.
#[cfg(unix)]
#[test]
fn a_widened_include_root_still_refuses_symlink_escapes() {
    let outer = temp_case_dir("dss-include-root-symlink");
    let root = outer.join("root");
    std::fs::create_dir_all(root.join("feeder")).unwrap();
    std::fs::write(outer.join("secret.dss"), "New Line.leaked bus1=x bus2=y\n").unwrap();
    std::fs::write(
        root.join("feeder/f.dss"),
        "New Circuit.esc\nRedirect linked.dss\n",
    )
    .unwrap();
    std::os::unix::fs::symlink(outer.join("secret.dss"), root.join("feeder/linked.dss")).unwrap();

    let error = powerio_dist::parse(
        powerio_core::Source::open(root.join("feeder/f.dss"))
            .unwrap()
            .with_acquisition_root(&root)
            .unwrap(),
    )
    .unwrap_err();
    assert!(
        error
            .diagnostics()
            .iter()
            .any(|w| w.message().contains("symbolic link")),
        "{:?}",
        error.diagnostics()
    );
}

/// The case file itself must sit under the widened root.
#[test]
fn a_case_file_outside_the_widened_root_is_refused() {
    let outer = temp_case_dir("dss-include-root-outside");
    let root = outer.join("root");
    std::fs::create_dir_all(&root).unwrap();
    std::fs::create_dir_all(outer.join("elsewhere")).unwrap();
    std::fs::write(outer.join("elsewhere/f.dss"), "New Circuit.out\n").unwrap();

    let err = parse_dss_file_with_root(outer.join("elsewhere/f.dss"), &root)
        .expect_err("the case file is outside the include root");
    assert!(
        err.to_string()
            .contains("outside the requested acquisition root"),
        "{err}"
    );
}

#[test]
fn regcontrol_warns_and_keeps_taps() {
    let net = parse("opendss/ieee13/IEEE13Nodeckt.dss");
    assert!(
        net.warnings
            .iter()
            .any(|w| w.contains("regcontrol") && w.contains("Reg1"))
    );
    let reg1 = net
        .transformers()
        .iter()
        .find(|t| t.name.eq_ignore_ascii_case("reg1"))
        .unwrap();
    assert_eq!(reg1.phases, 1);
}

#[test]
fn setbusxy_promotes_to_locations_like_buscoords() {
    let text = "\
New Circuit.geo basekv=12.47 pu=1 phases=3 bus1=a
New Line.l1 bus1=a.1.2.3 bus2=b.1.2.3 phases=3 r1=0.1 x1=0.2 length=1 units=km
New Load.ld bus1=b.1.2.3 phases=3 conn=wye kv=7.2 kw=10 kvar=1
SetBusXY bus=a x=-80 y=35
SetBusXY b -80.5 35.25
";
    let net = helpers::parse_str(text, "dss").unwrap();
    let a = net.buses().iter().find(|b| b.id == "a").unwrap();
    assert_eq!(a.location.unwrap().x.to_bits(), (-80.0f64).to_bits());
    assert_eq!(a.location.unwrap().y.to_bits(), 35.0f64.to_bits());
    let b = net.buses().iter().find(|b| b.id == "b").unwrap();
    assert_eq!(b.location.unwrap().x.to_bits(), (-80.5f64).to_bits());
    assert_eq!(b.location.unwrap().y.to_bits(), 35.25f64.to_bits());
}

#[test]
fn a_short_setbusxy_is_a_declared_malformation() {
    let text = "\
New Circuit.geo basekv=12.47 pu=1 phases=3 bus1=a
SetBusXY bus=a x=-80
";
    let net = helpers::parse_str(text, "dss").unwrap();
    assert!(
        net.warnings
            .iter()
            .any(|w| w.contains("setbusxy needs a bus and numeric x and y")),
        "{:?}",
        net.warnings
    );
}

/// Regular schedules expose their multipliers. Monitoring requests remain
/// outside the static model, and parsing preserves the solve command.
#[test]
fn calculation_constructs_are_named_outside_the_static_profile() {
    let dss = "Clear\nNew Circuit.profile basekv=4.16 pu=1.0 phases=3 bus1=sb.1.2.3\n\
               New Loadshape.daily npts=2 interval=1 mult=(0.5 1.0)\n\
               New Loadshape.evening npts=2 interval=1 mult=(0.2 0.9)\n\
               New Monitor.m1 element=Line.x terminal=1\n\
               Solve\n";
    let parsed = parse_dss_str(dss);
    let rendered = &parsed.warnings;
    let shapes: Vec<_> = parsed
        .untyped_objects()
        .iter()
        .filter_map(powerio_dist::UntypedObject::regular_load_shape)
        .collect();
    assert_eq!(shapes.len(), 2);
    assert!(
        !rendered
            .iter()
            .any(|w| w.contains("loadshape") && w.contains("source-only"))
    );
    assert!(
        rendered
            .iter()
            .any(|w| w.contains("1 `monitor` object(s) are outside the static circuit profile")),
        "{rendered:?}"
    );
    // Definitions survive for exact writing; no time-series execution occurs.
    assert_eq!(parsed.untyped_objects().len(), 3);
    // The solve command is preserved without execution.
    assert!(parsed.commands().iter().any(|(verb, _)| verb == "solve"));
}

#[test]
fn generator_voltage_law_defaults_survive_typed_emission() {
    for (source, lo, hi) in [("", "0.9", "1.1"), ("vminpu=0.7 vmaxpu=1.4", "0.7", "1.4")] {
        let net = parse_dss_str(&format!(
            "new circuit.c basekv=12.47\nnew generator.g bus1=sourcebus kw=10 kvar=2 {source}"
        ));
        let emitted = emit_dss(&net);
        let line = emitted
            .text
            .lines()
            .find(|l| l.starts_with("New Generator.g "))
            .unwrap();
        assert!(line.contains(&format!("vminpu={lo}")), "{line}");
        assert!(line.contains(&format!("vmaxpu={hi}")), "{line}");
        let restored = parse_dss_str(&emitted.text);
        assert_eq!(
            net.generators()[0].extras["vminpu"],
            restored.generators()[0].extras["vminpu"]
        );
        assert_eq!(
            net.generators()[0].extras["vmaxpu"],
            restored.generators()[0].extras["vmaxpu"]
        );
    }
}

#[test]
fn static_load_emission_diagnoses_omitted_harmonic_spectrum_reference() {
    let net = parse_dss_str(
        "new circuit.c basekv=12.47\nnew spectrum.third numharm=1 harmonic=[3] %mag=[8] angle=[0]\nnew load.l bus1=sourcebus kv=12.47 kw=10 spectrum=third",
    );
    assert_eq!(net.loads()[0].extras["spectrum"], "third");
    assert!(net.untyped_objects().iter().any(|o| o.class == "spectrum"));
    let emitted = emit_dss(&net);
    assert!(!emitted.text.to_ascii_lowercase().contains("spectrum="));
    assert!(
        emitted
            .warnings
            .iter()
            .any(|w| w.contains("harmonic spectrum reference omitted"))
    );
    let restored = parse_dss_str(&emitted.text);
    assert_eq!(net.loads()[0].p_nom, restored.loads()[0].p_nom);
    assert_eq!(net.loads()[0].q_nom, restored.loads()[0].q_nom);
}
