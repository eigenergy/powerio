mod helpers;
use helpers::{emit_bmopf_json, parse_bmopf_str, parse_dss_str};

const HEAD: &str = "clear\nnew circuit.c basekv=.4 phases=3 bus1=b\n";

#[test]
fn shunt_names_from_distinct_dss_classes_cannot_replace_a_row() {
    let cap = "new capacitor.x phases=3 bus1=b kv=.4 kvar=5";
    let reactor = "new reactor.x phases=1 bus1=b.1 bus2=b.0 r=5 x=0";
    let occupied = "new reactor.x__2 phases=1 bus1=b.2 bus2=b.0 r=10 x=0";
    for rows in [[cap, reactor, occupied], [occupied, reactor, cap]] {
        let text = format!("{HEAD}{}\n", rows.join("\n"));
        let module = parse_dss_str(&text);
        let out = emit_bmopf_json(&module);
        let doc: serde_json::Value = serde_json::from_str(&out.text).unwrap();
        let shunts = doc["shunt"].as_object().unwrap();
        assert_eq!(shunts.len(), 3);
        assert!((shunts["x"]["B_1_1"].as_f64().unwrap() - 0.03125).abs() < 1e-12);
        for (name, want) in [("x__2", 0.1), ("x__3", 0.2)] {
            assert!((shunts[name]["G_1_1"].as_f64().unwrap() - want).abs() < 1e-12);
        }
        assert!(
            out.diagnostics.iter().any(|d| d.code() == "EMIT.BMOPF.VALUE_SUBSTITUTED"
                && d.message().contains("x__3"))
        );
        let back = parse_bmopf_str(&out.text).unwrap();
        assert_eq!(back.shunts().len(), 3);
        assert_eq!(module.shunts().iter().filter(|s| s.name == "x").count(), 2);
    }
}

#[test]
fn generated_winding_names_cannot_shadow_an_original_transformer() {
    let bank = "new transformer.x phases=3 windings=2 buses=[b out] kvs=[.4 .4] kvas=[30 30] conns=[wye wye] xhl=5";
    let spare = "new transformer.x_1 phases=1 windings=2 buses=[b.1.0 out2.1.0] kvs=[.23 .23] kvas=[5 5] xhl=6";
    let occupied = "new transformer.x_1__2 phases=1 windings=2 buses=[b.2.0 out3.1.0] kvs=[.23 .23] kvas=[6 6] xhl=6";
    for rows in [[bank, spare, occupied], [occupied, spare, bank]] {
        let module = parse_dss_str(&format!("{HEAD}{}\n", rows.join("\n")));
        let out = emit_bmopf_json(&module);
        let doc: serde_json::Value = serde_json::from_str(&out.text).unwrap();
        let coils = doc["transformer"]["single_phase"].as_object().unwrap();
        assert_eq!(coils.len(), 5);
        for (name, to, rating) in [
            ("x_1", "out2", 5000.),
            ("x_1__2", "out3", 6000.),
            ("x_1__3", "out", 10000.),
            ("x_2", "out", 10000.),
            ("x_3", "out", 10000.),
        ] {
            assert_eq!(coils[name]["bus_to"], to);
            assert_eq!(coils[name]["s_rating"], rating);
        }
        assert_eq!(coils["x_1__3"]["terminal_map_from"][0], "1");
        assert!(
            out.diagnostics
                .iter()
                .any(|d| d.code() == "EMIT.BMOPF.VALUE_SUBSTITUTED"
                    && d.message().contains("x_1__3"))
        );
        let back = parse_bmopf_str(&out.text).unwrap();
        assert_eq!(back.transformers().len(), 5);
    }
}
