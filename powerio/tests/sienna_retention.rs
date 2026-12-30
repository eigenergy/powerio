//! Historical full documents and newly parsed overlays must agree after edits.
use powerio::{Destination, EmittedOutput, FormatId, PioModule, PioValue, Source};
use serde_json::{Value, json};

type Module = PioModule<PioValue>;

fn content(result: powerio::EmitResult) -> Vec<u8> {
    let EmittedOutput::Memory { mut artifacts } = result.into_output() else {
        panic!("expected in-memory output")
    };
    artifacts.pop().unwrap().into_bytes()
}

fn restore(bytes: Vec<u8>) -> Module {
    powerio::deserialize(Source::from_memory("case.pio.json", bytes).unwrap()).unwrap()
}

fn write(module: &Module, format: &str) -> Vec<u8> {
    content(powerio::emit(module, format, Destination::memory("case.json").unwrap()).unwrap())
}

fn component<'a>(doc: &'a Value, kind: &str) -> &'a Value {
    if let Some(rows) = doc["data"]["components"].as_array() {
        rows.iter()
            .find(|row| row["__metadata__"]["type"] == kind)
            .unwrap()
    } else {
        &doc["components"][kind][0]
    }
}

fn edit(module: &mut Module) {
    let PioValue::BalancedNetwork(net) = module.value_mut() else {
        panic!("expected balanced network")
    };
    net.loads_mut()[0].p = 7.5;
    net.generators_mut()[0].pg = 8.0;
    net.branches_mut()[0].x = 0.25;
}

fn check_retained_fields(doc: &Value, retained: &Value, name: &str) {
    for kind in ["PowerLoad", "ThermalStandard"] {
        assert!(component(doc, kind).get("active_power").is_some());
        assert!(component(retained, kind).get("active_power").is_none());
    }
    let generator = component(retained, "ThermalStandard");
    assert_eq!(generator["name"], "Coastal turbine");
    assert_eq!(generator["fuel"], "NATURAL_GAS");
    assert_eq!(generator["vendor"], json!({"model":"X","history":[3,5]}));
    if name == "sienna" {
        assert_eq!(
            retained["service_associations"],
            doc["service_associations"]
        );
        assert_eq!(
            retained["components"]["ExtraDevice"],
            doc["components"]["ExtraDevice"]
        );
    } else {
        assert_eq!(retained["data"]["subsystems"], doc["data"]["subsystems"]);
        assert_eq!(
            generator["internal"]["uuid"],
            component(doc, "ThermalStandard")["internal"]["uuid"]
        );
    }
    let load = component(retained, "PowerLoad");
    assert_eq!(
        load["max_active_power"],
        component(doc, "PowerLoad")["max_active_power"]
    );
    assert!(load.get("max_reactive_power").is_none());
}

#[test]
fn full_retention_and_sparse_overlays_survive_ir_and_edits() {
    for (name, format) in [
        ("sienna", "sienna-0-4-json"),
        ("powersystems", "powersystems-json"),
    ] {
        let path = format!(
            "{}/../tests/data/pio-ir/0.12.9/{name}.pio.json",
            env!("CARGO_MANIFEST_DIR")
        );
        let mut historical = restore(std::fs::read(path).unwrap());
        let key = format!("org.eigenergy.powerio.{name}");
        let doc = &historical.extensions()[&key];
        let bytes = serde_json::to_vec(doc).unwrap();
        let source = Source::from_memory("case.json", bytes.clone())
            .unwrap()
            .with_format(FormatId::new(format).unwrap());
        let parsed = powerio::parse(source).unwrap();
        assert_eq!(write(&parsed, format), bytes);
        let ir = content(
            powerio::serialize(&parsed, Destination::memory("case.json").unwrap()).unwrap(),
        );
        let mut compact = restore(ir);
        let doc = doc.clone();
        let retained = &compact.extensions()[&key];
        assert_eq!(retained, &parsed.extensions()[&key]);
        check_retained_fields(&doc, retained, name);
        assert_eq!(write(&historical, format), write(&compact, format));
        edit(&mut historical);
        edit(&mut compact);
        let edited = write(&compact, format);
        assert_eq!(edited, write(&historical, format));
        let output: Value = serde_json::from_slice(&edited).unwrap();
        assert_eq!(
            component(&output, "PowerLoad")["source_note"],
            "keep this load"
        );
        assert_eq!(
            component(&output, "ThermalStandard")["vendor"]["model"],
            "X"
        );
        let generator = component(&output, "ThermalStandard");
        for field in ["active_power_limits", "reactive_power_limits"] {
            assert_eq!(generator[field]["vendor"]["serial"], 42);
        }
        let load = component(&output, "PowerLoad");
        assert_eq!(load["name"], "Dock pumps");
        assert_eq!(
            load["max_active_power"],
            component(&doc, "PowerLoad")["max_active_power"]
        );
        assert_eq!(
            component(&output, "ACBus")["voltage_limits"]["vendor"],
            "dispatch"
        );
        let back = powerio::parse(Source::from_memory("edited.json", edited).unwrap()).unwrap();
        let PioValue::BalancedNetwork(net) = back.value() else {
            panic!("expected balanced network")
        };
        assert!((net.loads()[0].p - 7.5).abs() < 1e-10);
        assert!((net.generators()[0].pg - 8.0).abs() < 1e-10);
        assert!((net.branches()[0].x - 0.25).abs() < 1e-10);
        let PioValue::BalancedNetwork(net) = compact.value_mut() else {
            unreachable!()
        };
        net.generators_mut().clear();
        let pruned: Value = serde_json::from_slice(&write(&compact, format)).unwrap();
        if name == "sienna" {
            assert_eq!(pruned["service_associations"], json!([]));
            assert!(pruned["components"].get("ThermalStandard").is_none());
        } else {
            assert!(
                pruned["data"]["components"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .all(|r| r["__metadata__"]["type"] != "ThermalStandard")
            );
        }
    }
}
