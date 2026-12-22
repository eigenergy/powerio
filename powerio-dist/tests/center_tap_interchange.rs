//! One two-wire primary and an explicit shared secondary neutral (#835).
mod helpers;

use helpers::{emit_bmopf_json, emit_value, parse_dss_str, parse_str};
use powerio_dist::{DistTargetFormat, DistWindingConn};

fn deck(primary: &str) -> String {
    format!(
        "Clear\nNew Circuit.t basekv=4.8 phases=3 bus1=src.1.2.3\n\
         New Transformer.t0 phases=1 windings=3\n\
         ~ wdg=1 bus=src.{primary} kv=4.8 kva=10 conn=wye %R=0.55\n\
         ~ wdg=2 bus=sec.1.4 kv=0.12 kva=10 conn=wye %R=1.1\n\
         ~ wdg=3 bus=sec.4.2 kv=0.12 kva=10 conn=wye %R=1.1\n\
         ~ xhl=1.9 xht=1.9 xlt=1.267 %noloadloss=0.35 %imag=1\n\
         New Reactor.ground phases=1 bus1=sec.4 bus2=sec.0 r=10 x=0\n\
         New Load.service bus1=sec.1.4 phases=1 kv=0.12 kw=2 kvar=0.5 model=1\n"
    )
}

fn check(target: DistTargetFormat, token: &str) {
    for primary in ["2.3", "3.1"] {
        let input = parse_dss_str(&deck(primary));
        let out = emit_value(&input, target);
        let recovered = parse_str(&out.text, token).unwrap();
        let t = &recovered.transformers()[0];
        assert_eq!(t.phases, 1, "{token} {primary}");
        assert_eq!(t.windings.len(), 3);
        for (got, want) in t.windings.iter().zip(&input.transformers()[0].windings) {
            assert_eq!(got.terminal_map, want.terminal_map, "{token} {primary}");
            assert_eq!(got.conn, DistWindingConn::Wye);
            assert!(
                (got.s_rating - want.s_rating).abs() < 1e-8,
                "{token} {:?}",
                got.s_rating
            );
            assert!((got.r_pct - want.r_pct).abs() < 1e-10);
            assert!((got.v_ref - want.v_ref).abs() < 1e-10);
        }
        assert_eq!(recovered.bus("sec").unwrap().grounded, [] as [String; 0]);
        for (got, want) in t.xsc_pct.iter().zip([1.9, 1.9, 1.267]) {
            assert!((got - want).abs() < 1e-10);
        }
        let bm: serde_json::Value =
            serde_json::from_str(&emit_bmopf_json(&recovered).text).unwrap();
        let ct = &bm["transformer"]["center_tap"]["t0"];
        assert!(ct.is_object(), "{token} {}", bm["transformer"]);
        assert!((ct["s_rating"].as_f64().unwrap() - 10_000.).abs() < 1e-8);
    }
}

#[test]
fn pmd_keeps_coil_orientation_and_nameplate() {
    check(DistTargetFormat::PmdMathJson, "pmd-math-json");
}

#[test]
fn ravens_keeps_coil_orientation_and_nameplate() {
    check(DistTargetFormat::RavensJson, "ravens-json");
}

#[test]
fn cim_keeps_coil_orientation_and_nameplate() {
    check(DistTargetFormat::CimDist, "cim-dist");
}

#[test]
fn pmd_keeps_each_nominal_base_independent_of_the_emergency_limit() {
    let input = parse_dss_str(
        &deck("2.3")
            .replace("bus=sec.1.4 kv=0.12 kva=10", "bus=sec.1.4 kv=0.12 kva=12")
            .replace("bus=sec.4.2 kv=0.12 kva=10", "bus=sec.4.2 kv=0.12 kva=8")
            .replace("xhl=1.9", "emerghkva=20 xhl=1.9"),
    );
    let out = emit_value(&input, DistTargetFormat::PmdMathJson);
    let recovered = parse_str(&out.text, "pmd-math-json").unwrap();
    for (a, b) in input.transformers()[0]
        .windings
        .iter()
        .zip(&recovered.transformers()[0].windings)
    {
        assert!((a.s_rating - b.s_rating).abs() < 1e-8, "{a:?} {b:?}");
        assert!((a.r_pct - b.r_pct).abs() < 1e-10);
    }
    let mut legacy: serde_json::Value = serde_json::from_str(&out.text).unwrap();
    for unit in legacy["transformer"].as_object_mut().unwrap().values_mut() {
        unit.as_object_mut().unwrap().remove("sm_nom");
    }
    let old = parse_str(&legacy.to_string(), "pmd-math-json").unwrap();
    assert!(old.warnings.iter().any(|s| s.contains("sm_ub")));
    assert!((old.transformers()[0].windings[0].s_rating - 20_000.).abs() < 1e-8);
}

#[test]
fn unequal_tests_stay_in_the_pair_table() {
    for (left, right) in [(1.9, 1.900_001), (0.0, 1e-18)] {
        let mut net = (*parse_dss_str(&deck("2.3"))).clone();
        net.transformers_mut()[0].xsc_pct[..2].copy_from_slice(&[left, right]);
        let bm: serde_json::Value = serde_json::from_str(&emit_bmopf_json(&net).text).unwrap();
        assert!(bm["transformer"]["n_winding"]["t0"].is_object());
    }
}

#[test]
fn unsupported_leg_names_and_inconsistent_clocks_are_reported() {
    let input = parse_dss_str(&deck("3.1").replace("sec.4.2", "sec.4.3"));
    let out = emit_value(&input, DistTargetFormat::CimDist);
    assert!(
        out.warnings
            .iter()
            .any(|w| w.contains("center-tap") && w.contains("polarity"))
    );
    let input = parse_dss_str(&deck("2.3"));
    let out = emit_value(&input, DistTargetFormat::CimDist);
    let broken = out.text.replace(
        "PowerTransformerEnd.phaseAngleClock>6<",
        "PowerTransformerEnd.phaseAngleClock>1<",
    );
    assert!(parse_str(&broken, "cim-dist").is_err());
}
