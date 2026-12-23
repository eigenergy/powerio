mod helpers;
use helpers::{emit_bmopf_json, emit_dss, parse_dss_str};

const FEEDER: &str = "clear\nnew circuit.c basekv=.4 phases=3 bus1=src\n\
new line.main bus1=src.1.2.3 bus2=lb.1.2.3 phases=3 r1=.1 x1=.1 r0=.1 x0=.1 c1=0 c0=0 length=1\n";

const DEVICES: &[(&str, &str)] = &[
    ("load", "phases=1 bus1=lb.1 kv=0.23 kw=6 pf=0.9"),
    ("generator", "phases=1 bus1=lb.1 kv=0.23 kw=3 kvar=1"),
    ("pvsystem", "phases=1 bus1=lb.1 kv=0.23 kva=5 pmpp=3"),
    ("capacitor", "phases=1 bus1=lb.1 kv=0.23 kvar=5"),
    ("reactor", "phases=1 bus1=lb.1 kv=0.23 kvar=5"),
    (
        "transformer",
        "phases=3 windings=2 buses=[src end] conns=[wye wye] kvs=[.4 .4] kvas=[25 25] xhl=5",
    ),
    ("storage", "phases=3 bus1=lb kv=.4 kwrated=15 state=idling"),
];

fn active_count(net: &powerio_dist::MulticonductorNetwork) -> usize {
    net.loads().len()
        + net.generators().len()
        + net.ibrs().len()
        + net.shunts().len()
        + net.capacitors().len()
        + net.transformers().len()
}

#[test]
fn a_disabled_device_does_not_energize_an_element_or_add_a_bus() {
    for (class, props) in DEVICES {
        for state in [
            "enabled=no",
            "enabled=1",
            "\ndisable C.x",
            "enabled=yes\ndisable C.*",
            "\nenable C.x\nedit C.x enabled=no",
        ] {
            let deck = format!(
                "{FEEDER}new {class}.x {props} {}\n",
                state.replace("C.", &format!("{class}."))
            );
            let net = parse_dss_str(&deck);
            assert_eq!(active_count(&net), 0, "{deck}");
            assert!(net.bus("end").is_none(), "{deck}");
            let inactive = net
                .untyped_objects()
                .iter()
                .find(|o| o.class == *class && o.name == "x")
                .unwrap();
            let (key, val) = inactive.props.last().unwrap();
            assert_eq!((key.as_deref(), val.as_str()), (Some("enabled"), "no"));
            assert!(
                net.warnings
                    .iter()
                    .any(|s| s.contains(&format!("{class}.x")) && s.contains("disabled")),
                "{deck} {:?}",
                net.warnings
            );
            assert!(
                powerio_dist::audit_electrical_readiness(&net).is_ready(),
                "{deck}"
            );
            let bmopf = emit_bmopf_json(&net);
            assert!(
                bmopf
                    .warnings
                    .iter()
                    .any(|s| s.contains(&format!("{class}.x")) && s.contains("disabled")),
                "{deck} {:?}",
                bmopf.warnings
            );
            let out: serde_json::Value = serde_json::from_str(&bmopf.text).unwrap();
            for table in [
                "load",
                "generator",
                "ibr",
                "shunt",
                "capacitor",
                "transformer",
            ] {
                assert!(
                    out[table].as_object().is_none_or(serde_json::Map::is_empty),
                    "{class} {table} {}",
                    out[table]
                );
            }
            assert_eq!(active_count(&parse_dss_str(&emit_dss(&net).text)), 0);
        }
    }
}

#[test]
fn enable_disable_and_like_resolve_in_source_order() {
    for (class, props) in DEVICES {
        for state in [
            "enabled=t",
            "enabled=no\nenable C.x",
            "enabled=no\nenable C.*",
            "\ndisable C.x\nedit C.x enabled=yes",
            "enabled=no\nnew C.y like=x",
        ] {
            let deck = format!(
                "{FEEDER}new {class}.x {props} {}\n",
                state.replace("C.", &format!("{class}."))
            );
            if *class == "storage" && state.contains("like=") {
                // Storage copies keep hidden inverter state and remain source-only.
                continue;
            }
            let net = parse_dss_str(&deck);
            assert_eq!(active_count(&net), 1, "{deck} {:?}", net.warnings);
            if state.contains("like=") {
                assert!(
                    net.untyped_objects()
                        .iter()
                        .any(|o| o.class == *class && o.name == "x")
                );
            }
            let fresh = emit_dss(&net);
            assert_eq!(
                active_count(&parse_dss_str(&fresh.text)),
                1,
                "{deck} {}",
                fresh.text
            );
        }
    }
}

#[test]
fn inactive_volt_var_control_does_not_target_a_live_inverter() {
    let deck = format!(
        "{FEEDER}new pvsystem.pv bus1=lb phases=3 conn=wye kv=.4 kva=30 pmpp=24\n\
        new xycurve.vv npts=4 xarray=[.92 .98 1.02 1.08] yarray=[.44 0 0 -.44]\n\
        new invcontrol.ivc derlist=[pvsystem.pv] mode=voltvar vvc_curve1=vv\n"
    );
    let active = parse_dss_str(&deck);
    assert_eq!(active.ibrs()[0].control_profile.as_deref(), Some("ivc"));
    for tail in ["disable invcontrol.ivc", "edit invcontrol.ivc enabled=no"] {
        let net = parse_dss_str(&format!("{deck}{tail}\n"));
        assert_eq!(net.control_profiles().as_slice(), []);
        assert!(net.ibrs()[0].control_profile.is_none());
    }
}

#[test]
fn wildcard_targets_only_existing_elements_of_its_class() {
    let net = parse_dss_str(&format!(
        "{FEEDER}new load.a bus1=lb kw=4\nnew load.b bus1=lb kw=5\n\
        new generator.a bus1=lb kw=1\ndisable load.*\nnew load.c bus1=lb kw=3\nenable load.a\n"
    ));
    assert_eq!(
        net.loads()
            .iter()
            .map(|l| l.name.as_str())
            .collect::<Vec<_>>(),
        ["a", "c"]
    );
    assert_eq!(net.generators().len(), 1);
}
