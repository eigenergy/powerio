use powerio::{Destination, EmittedOutput, PioModule, PioValue, Source};
use serde_json::{Value, json};

const PM: &str = "powermodels-json";
fn document(base: f64, per_unit: bool) -> Value {
    json!({"name":"currents","baseMVA":base, "per_unit":per_unit,
     "bus":{"1":{"index":1,"bus_i":1,"bus_type":3,"base_kv":100.0},"2":{"index":2,"bus_i":2,"bus_type":1,"base_kv":50.0}},
     "branch":{"1":{"index":1,"f_bus":1,"t_bus":2,"br_r":0.01,"br_x":0.1,"c_rating_a":50.0,
        "c_rating_b":0.0,"c_rating_c":70.0,"transformer":true,"tap":1.0,"rate_a":15.0}},
     "switch":{"1":{"index":1,"f_bus":1,"t_bus":2,"current_rating":40.0}},
     "storage":{"1":{"index":1,"storage_bus":2,"current_rating":20.0}},
     "gen":{},"shunt":{},"load":{},"dcline":{}})
}

fn bytes(result: powerio::EmitResult) -> Vec<u8> {
    let EmittedOutput::Memory { artifacts } = result.into_output() else {
        panic!("memory output")
    };
    artifacts[0].bytes().to_vec()
}

fn parse(doc: &Value) -> PioModule<PioValue> {
    powerio::parse(Source::from_memory("currents.json", doc.to_string().into_bytes()).unwrap())
        .unwrap()
}

fn restored(m: &PioModule<PioValue>) -> PioModule<PioValue> {
    let encoded =
        bytes(powerio::serialize(m, Destination::memory("case.pio.json").unwrap()).unwrap());
    powerio::deserialize(Source::from_memory("case.pio.json", encoded).unwrap()).unwrap()
}

fn emit(m: &PioModule<PioValue>, target: &str) -> powerio::EmitResult {
    powerio::emit(m, target, Destination::memory("currents").unwrap()).unwrap()
}

#[test]
fn fresh_current_ratings_follow_the_declared_system_base() {
    for base in [1.0, 100.0] {
        for per_unit in [false, true] {
            let doc = document(base, per_unit);
            let module = parse(&doc);
            assert_eq!(bytes(emit(&module, PM)), doc.to_string().as_bytes());
            let stored = restored(&module);
            let PioValue::BalancedNetwork(network) = stored.value() else {
                panic!("balanced")
            };
            // The 0.12 typed records still carry the source numbers.
            assert_eq!(
                network.branches()[0].current_ratings.unwrap().c_rating_a,
                50.0
            );
            assert_eq!(network.switches()[0].current_rating, Some(40.0));
            assert_eq!(network.storage()[0].current_rating, Some(20.0));
            let out: Value = serde_json::from_slice(&bytes(emit(&stored, PM))).unwrap();
            assert_eq!(out["per_unit"], true);
            let scale = if per_unit { 1.0 } else { base };
            let br = &out["branch"]["1"];
            for (value, want) in [
                (&br["c_rating_a"], 50.),
                (&br["c_rating_c"], 70.),
                (&br["rate_a"], 15.),
                (&out["switch"]["1"]["current_rating"], 40.),
                (&out["storage"]["1"]["current_rating"], 20.),
            ] {
                assert!(
                    (value.as_f64().unwrap() - want / scale).abs() < 1e-12,
                    "{base} {per_unit} {value} {want}"
                );
            }
            assert!(br.get("c_rating_b").is_none());
            let next: Value =
                serde_json::from_slice(&bytes(emit(&restored(&parse(&out)), PM))).unwrap();
            assert_eq!(next["branch"]["1"]["c_rating_a"], br["c_rating_a"]);
        }
    }
}

fn line() -> Value {
    let mut doc = document(100.0, false);
    doc["switch"] = json!({});
    doc["storage"] = json!({});
    doc["bus"]["2"]["base_kv"] = json!(100.0);
    doc["branch"]["1"]["transformer"] = json!(false);
    doc
}

fn chain(per_unit: bool) -> Value {
    let mut doc = line();
    doc["per_unit"] = json!(per_unit);
    doc["bus"]["3"] = json!({"index":3,"bus_i":3,"bus_type":1,"base_kv":100.0});
    doc["branch"]["2"] = json!({"index":2, "f_bus":2,"t_bus":3,
        "br_r":0.02, "br_x":0.1, "c_rating_a":30.0, "transformer":false,"tap":1.0});
    doc
}

#[test]
fn folding_line_sections_preserves_the_binding_current_basis() {
    for (per_unit, expected) in [(true, 30.0), (false, 0.3)] {
        for both in [true, false] {
            let mut doc = chain(per_unit);
            if !both {
                let first = doc["branch"]["1"].as_object_mut().unwrap();
                first.retain(|name, _| !name.starts_with("c_rating_"));
            }
            let mut module = parse(&doc);
            let PioValue::BalancedNetwork(net) = module.value_mut() else {
                panic!()
            };
            assert_eq!(net.reduce_passthrough_buses(), 1);
            let output: Value =
                serde_json::from_slice(&bytes(emit(&restored(&module), PM))).unwrap();
            assert_eq!(output["branch"]["1"]["c_rating_a"], expected);
        }
    }
}

#[test]
fn a_passthrough_cannot_compare_currents_on_different_bases() {
    let mut a = parse(&chain(false));
    let b = parse(&chain(true));
    let PioValue::BalancedNetwork(left) = a.value_mut() else {
        panic!()
    };
    let PioValue::BalancedNetwork(right) = b.value() else {
        panic!()
    };
    left.branches_mut()[1] = right.branches()[1].clone();
    assert_eq!(left.reduce_passthrough_buses(), 0);
    assert_eq!(left.branches().len(), 2);

    // Older IR has the two source numbers but cannot tell which axis
    // either one uses. Missing on both sides is not evidence of a match.
    left.branches_mut()[0].extras.clear();
    assert_eq!(left.reduce_passthrough_buses(), 0);
    left.branches_mut()[1].extras.clear();
    assert_eq!(left.reduce_passthrough_buses(), 0);
}

#[test]
fn current_limits_move_between_amperes_and_per_unit_at_equal_nominal_voltages() {
    let m = restored(&parse(&line()));
    for target in ["xiidm", "jiidm"] {
        let out = emit(&m, target);
        let native =
            powerio::parse(Source::from_memory(format!("case.{target}"), bytes(out)).unwrap())
                .unwrap();
        let PioValue::BalancedNetwork(net) = native.value() else {
            panic!("balanced")
        };
        let amps = net.branches()[0].current_ratings.unwrap().c_rating_a;
        let expected = 50_000.0 / (3.0_f64.sqrt() * 100.);
        assert!((amps - expected).abs() < 1e-9, "{target} {amps}");
        let back: Value = serde_json::from_slice(&bytes(emit(&restored(&native), PM))).unwrap();
        let rating = back["branch"]["1"]["c_rating_a"].as_f64().unwrap();
        assert!((rating - 0.5).abs() < 1e-12, "{target} {rating}");
    }
    let untouched: Value = serde_json::from_slice(&bytes(emit(&m, PM))).unwrap();
    assert_eq!(untouched["branch"]["1"]["c_rating_a"], 0.5);
}

#[test]
fn a_single_ampere_limit_cannot_describe_unequal_voltage_bases() {
    let mut input = line();
    input["branch"]["1"]["transformer"] = json!(true);
    input["bus"]["2"]["base_kv"] = json!(50.);
    let m = restored(&parse(&input));
    let out = emit(&m, "xiidm");
    assert!(
        out.diagnostics()
            .iter()
            .any(|d| d.message().contains("equal positive nominal voltages"))
    );
    let xml = String::from_utf8(bytes(out)).unwrap();
    assert!(!xml.contains(":currentLimits"));
    assert!(xml.contains("apparentPowerLimits"));
}

#[test]
fn a_tagged_current_cannot_be_copied_to_an_unqualified_surge_field() {
    let m = restored(&parse(&line()));
    let out = emit(&m, "surge-json");
    assert!(
        out.diagnostics()
            .iter()
            .any(|d| d.message().contains("Surge current units"))
    );
    assert!(
        !String::from_utf8(bytes(out))
            .unwrap()
            .contains("current_rating_a")
    );
}

#[test]
fn a_foreign_extension_cannot_supply_the_electrical_base() {
    const KEY: &str = "org.eigenergy.powerio.powermodels.current";
    let mut input = line();
    let foreign = json!({"mva":9999.0,"source":"raw"});
    input["branch"]["1"][KEY] = foreign.clone();
    let m = restored(&parse(&input));
    let doc: Value = serde_json::from_slice(&bytes(emit(&m, PM))).unwrap();
    assert_eq!(doc["branch"]["1"]["c_rating_a"], 0.5);
    assert_eq!(doc["branch"]["1"][KEY], foreign);
}

#[test]
fn an_old_current_without_a_basis_is_readable_and_not_relabelled() {
    let mut old = restored(&parse(&line()));
    let PioValue::BalancedNetwork(net) = old.value_mut() else {
        panic!("balanced")
    };
    net.branches_mut()[0].extras.clear();
    let m = restored(&old);
    let PioValue::BalancedNetwork(network) = m.value() else {
        panic!("balanced")
    };
    assert!(network.branches()[0].current_ratings.is_some());
    let out = emit(&m, PM);
    assert!(
        out.diagnostics()
            .iter()
            .any(|d| d.message().contains("known current base"))
    );
    let doc: Value = serde_json::from_slice(&bytes(out)).unwrap();
    assert!(doc["branch"]["1"].get("c_rating_a").is_none());
    assert_eq!(doc["branch"]["1"]["rate_a"], 0.15);
}

fn normalized(module: &PioModule<PioValue>) -> PioModule<PioValue> {
    let PioValue::BalancedNetwork(n) = module.value() else {
        panic!("balanced")
    };
    restored(&PioModule::new(PioValue::BalancedNetwork(
        n.to_normalized().unwrap(),
    )))
}

fn with_generator(mut doc: Value) -> Value {
    doc["gen"]["1"] = json!({"index":1,"gen_bus":1,"pmax":100,"pmin":0,"gen_status":1});
    doc
}

#[test]
fn normalized_currents_keep_their_source_basis_through_ir_and_fresh_writes() {
    for per_unit in [false, true] {
        let mut doc = with_generator(document(100., per_unit));
        doc["switch"]["1"]["state"] = json!(0);
        let m = normalized(&parse(&doc));
        let out = emit(&m, PM);
        let output: Value = serde_json::from_slice(&bytes(out)).unwrap();
        let scale = if per_unit { 1. } else { 100. };
        let br = &output["branch"]["1"];
        for (actual, expected) in [
            (&br["c_rating_a"], 50.0),
            (&br["c_rating_c"], 70.0),
            (&br["rate_a"], 15.0),
            (&output["switch"]["1"]["current_rating"], 40.0),
            (&output["storage"]["1"]["current_rating"], 20.0),
        ] {
            assert!(
                actual
                    .as_f64()
                    .is_some_and(|value| (value - expected / scale).abs() < 1e-12),
                "{per_unit} {actual} {expected}"
            );
        }
        assert!(
            !output
                .to_string()
                .contains("org.eigenergy.powerio.powermodels.current")
        );
    }
}

#[test]
fn normalized_power_models_and_iidm_agree_on_line_amperes() {
    let m = normalized(&parse(&with_generator(line())));
    for target in ["xiidm", "jiidm"] {
        let native = powerio::parse(
            Source::from_memory(format!("case.{target}"), bytes(emit(&m, target))).unwrap(),
        )
        .unwrap();
        let PioValue::BalancedNetwork(n) = native.value() else {
            panic!("balanced")
        };
        let expected = 50_000. / (3f64.sqrt() * 100.);
        let amps = n.branches()[0].current_ratings.unwrap().c_rating_a;
        assert!((amps - expected).abs() < 1e-9, "{target} {amps}");
        let again = normalized(&normalized(&native));
        let back: Value = serde_json::from_slice(&bytes(emit(&again, PM))).unwrap();
        assert!(
            back["branch"]["1"]["c_rating_a"]
                .as_f64()
                .is_some_and(|r| (r - 0.5).abs() < 1e-12),
            "{target} {}",
            back["branch"]["1"]
        );
        assert!(
            !back
                .to_string()
                .contains("org.eigenergy.powerio.powermodels.current")
        );
    }
}

#[test]
fn legacy_normalized_currents_are_not_written_as_amperes() {
    let mut m = normalized(&parse(&with_generator(line())));
    let PioValue::BalancedNetwork(n) = m.value_mut() else {
        panic!("balanced")
    };
    n.branches_mut()[0].extras.clear();
    let out = emit(&restored(&m), "xiidm");
    assert!(
        out.diagnostics()
            .iter()
            .any(|d| d.message().contains("known current base"))
    );
    assert!(
        !String::from_utf8(bytes(out))
            .unwrap()
            .contains(":currentLimits")
    );
}

#[test]
fn a_network_cut_keeps_both_current_conventions() {
    let original = parse(&with_generator(line()));
    let native =
        powerio::parse(Source::from_memory("case.xiidm", bytes(emit(&original, "xiidm"))).unwrap())
            .unwrap();
    for module in [&original, &native] {
        let PioValue::BalancedNetwork(n) = module.value() else {
            panic!("balanced")
        };
        let selected = n.buses().iter().map(|b| b.id).collect();
        let cut = PioModule::new(PioValue::BalancedNetwork(n.subset_buses(&selected).network));
        for source in [restored(&cut), normalized(&cut)] {
            let output: Value = serde_json::from_slice(&bytes(emit(&source, PM))).unwrap();
            assert!(
                output["branch"]["1"]["c_rating_a"]
                    .as_f64()
                    .is_some_and(|r| (r - 0.5).abs() < 1e-12)
            );
        }
    }
}

#[test]
fn surge_extensions_cannot_supply_a_native_ampere_rating() {
    let base = parse(&with_generator(line()));
    let unrated = bytes(emit(&base, "surge-json"));
    let bare =
        powerio::parse(Source::from_memory("case.surge.json", unrated.clone()).unwrap()).unwrap();
    let mut doc: Value = serde_json::from_slice(&unrated).unwrap();
    doc["network"]["branches"][0]["current_rating_a"] = json!(0.5);
    let source = doc.to_string().into_bytes();
    let m =
        powerio::parse(Source::from_memory("case.surge.json", source.clone()).unwrap()).unwrap();
    assert_eq!(bytes(emit(&m, "surge-json")), source);
    let saved = restored(&m);
    let out = emit(&saved, "surge-json");
    assert!(
        out.diagnostics()
            .iter()
            .any(|d| d.message().contains("No current unit was specified"))
    );
    let fresh: Value = serde_json::from_slice(&bytes(out)).unwrap();
    assert_eq!(fresh["network"]["branches"][0]["current_rating_a"], 0.5);
    // Compare like representations. Normalizing the zero tap changes
    // the UCTE row from a line to a unity-ratio transformer.
    for (value, control, normalized_tap) in [
        (&saved, &bare, false),
        (&normalized(&saved), &normalized(&bare), true),
    ] {
        // 15 MVA at 100 kV gives 86.6 A. UCTE rounds to whole amperes.
        let ucte = emit(value, "ucte");
        assert!(
            ucte.diagnostics()
                .iter()
                .any(|d| d.message().contains("known current base"))
        );
        let relabeled = ucte
            .diagnostics()
            .iter()
            .any(|d| d.code().ends_with(".ELEMENT_RELABELED"));
        assert_eq!(relabeled, normalized_tap);
        let text = String::from_utf8(bytes(ucte)).unwrap();
        assert_eq!(text.as_bytes(), bytes(emit(control, "ucte")));
        assert!(text.lines().any(|row| row.ends_with(" 87")), "{text}");
        for target in ["xiidm", "jiidm"] {
            let out = emit(value, target);
            assert!(
                out.diagnostics()
                    .iter()
                    .any(|d| d.message().contains("known current base")),
                "{target}"
            );
            let text = String::from_utf8(bytes(out)).unwrap();
            assert!(!text.contains("currentLimits"), "{target}");
            assert!(text.contains("apparentPowerLimits"), "{target}");
        }
    }
}

#[test]
fn iidm_amperes_do_not_become_unqualified_surge_extensions() {
    let base = parse(&with_generator(line()));
    for target in ["xiidm", "jiidm"] {
        let iidm = powerio::parse(
            Source::from_memory(format!("case.{target}"), bytes(emit(&base, target))).unwrap(),
        )
        .unwrap();
        for value in [&iidm, &normalized(&iidm)] {
            let out = emit(value, "surge-json");
            assert!(
                out.diagnostics()
                    .iter()
                    .any(|d| d.message().contains("Surge current units")),
                "{target}"
            );
            let doc: Value = serde_json::from_slice(&bytes(out)).unwrap();
            let line = &doc["network"]["branches"][0];
            assert!(line.get("current_rating_a").is_none(), "{target}");
            assert_eq!(line["rating_a_mva"], 15.0);
        }
    }
}

#[test]
fn the_current_basis_is_internal_and_source_extras_are_still_public() {
    const KEY: &str = "org.eigenergy.powerio.powermodels.current";
    let source = restored(&parse(&with_generator(line())));
    for value in [&source, &normalized(&source)] {
        for format in [
            "egret-json",
            "sienna-json",
            "powersystems-json",
            "psse",
            "ucte",
            "matpower",
            "ravens-json",
        ] {
            let out = emit(value, format);
            assert!(
                !out.diagnostics().iter().any(|d| d.message().contains(KEY)),
                "{format}"
            );
            assert!(
                !String::from_utf8(bytes(out)).unwrap().contains(KEY),
                "{format}"
            );
        }
        let fresh: Value = serde_json::from_slice(&bytes(emit(value, PM))).unwrap();
        assert_eq!(fresh["branch"]["1"]["c_rating_a"], 0.5);
    }
    // The same name on a genuine source extension must still be reported
    // or carried, including when a writer has no native current slot.
    let mut doc = with_generator(line());
    let foreign = json!({"mva":9999.0,"source":"raw"});
    doc["branch"]["1"][KEY] = foreign.clone();
    let value = restored(&parse(&doc));
    let out: Value = serde_json::from_slice(&bytes(emit(&value, "egret-json"))).unwrap();
    assert_eq!(
        out["elements"]["branch"]
            .as_object()
            .unwrap()
            .values()
            .next()
            .unwrap()[KEY],
        foreign
    );
    assert!(
        emit(&value, "matpower")
            .diagnostics()
            .iter()
            .any(|d| d.message().contains(KEY))
    );
}

#[test]
fn switch_current_converts_to_amperes_on_the_cgmes_directory_path() {
    let mut input = with_generator(line());
    input["switch"]["1"] =
        json!({"index":1,"f_bus":1,"t_bus":2,"current_rating":2.0,"state":0,"status":1});
    let source = restored(&parse(&input));
    for value in [&source, &normalized(&source)] {
        let out = emit(value, "cgmes");
        let EmittedOutput::Memory { artifacts } = out.output() else {
            panic!("CGMES documents")
        };
        let currents: Vec<f64> = artifacts
            .iter()
            .flat_map(|a| std::str::from_utf8(a.bytes()).unwrap().lines())
            .filter_map(|line| {
                line.trim()
                    .strip_prefix("<cim:Switch.ratedCurrent>")?
                    .strip_suffix("</cim:Switch.ratedCurrent>")?
                    .parse()
                    .ok()
            })
            .collect();
        assert_eq!(currents.len(), 1);
        assert!((currents[0] - 2000.0 / (3.0_f64.sqrt() * 100.0)).abs() < 1e-10);
    }
}

#[test]
fn current_omissions_are_distinct_from_thermal_or_whole_record_losses() {
    for rating in [None, Some(0.), Some(2.)] {
        let mut input = with_generator(line());
        input["storage"]["1"] = json!({"index":1,"storage_bus":2,"thermal_rating":10.0,"charge_rating":3.0,"discharge_rating":7.0,
          "energy_rating":5.0,"energy":2.0,"charge_efficiency":0.8,"discharge_efficiency":0.9,"qmin":-3.0,"qmax":3.0});
        if let Some(number) = rating {
            input["storage"]["1"]["current_rating"] = json!(number);
        } else {
            for field in ["c_rating_a", "c_rating_b", "c_rating_c"] {
                input["branch"]["1"].as_object_mut().unwrap().remove(field);
            }
        }
        let source = restored(&parse(&input));
        for value in [&source, &normalized(&source)] {
            for fmt in [
                "surge-json",
                "matpower",
                "xiidm",
                "jiidm",
                "powersystems-json",
                "sienna-json",
                "pypsa-csv",
            ] {
                let out = emit(value, fmt);
                let losses = |kind: &str| {
                    out.diagnostics()
                        .iter()
                        .filter(|d| {
                            d.code().ends_with(".FIELD_DROPPED") && d.message().contains(kind)
                        })
                        .count()
                };
                assert_eq!(
                    losses("storage current rating"),
                    usize::from(rating.is_some()),
                    "{fmt}"
                );
                if matches!(fmt, "sienna-json" | "powersystems-json") {
                    assert_eq!(
                        losses("branch current rating"),
                        usize::from(rating.is_some()),
                        "{fmt}"
                    );
                }
                if fmt == "surge-json" {
                    assert!(
                        !String::from_utf8(bytes(out))
                            .unwrap()
                            .contains("\"current_rating\"")
                    );
                }
            }
            let out = emit(value, "pandapower-json");
            assert!(
                out.diagnostics()
                    .iter()
                    .any(|d| d.message().contains("storage unit(s) dropped"))
            );
            assert!(
                !out.diagnostics()
                    .iter()
                    .any(|d| d.message().contains("storage current rating"))
            );
            let pm: Value = serde_json::from_slice(&bytes(emit(value, PM))).unwrap();
            let row = &pm["storage"]["1"];
            assert_eq!(row["thermal_rating"], 0.1);
            assert_eq!(
                row.get("current_rating").and_then(Value::as_f64),
                rating.map(|r| r / 100.)
            );
        }
    }
}
