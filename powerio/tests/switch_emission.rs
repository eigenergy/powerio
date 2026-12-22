//! A whole balanced switch can disappear even when its terminals survive.
mod common;

use common::element_map::{Written, case, emit, network, serialize};
use powerio::{Source, deserialize, parse};
use serde_json::{Value, json};

fn omitted(output: &Written) -> Vec<&str> {
    output
        .result
        .diagnostics()
        .iter()
        .filter(|d| d.code().ends_with(".RECORD_DROPPED") && d.message().contains("switch"))
        .map(powerio::Diagnostic::message)
        .collect()
}

#[test]
fn omitted_switches_are_counted_once_including_open_and_unavailable_devices() {
    let mut doc: Value = serde_json::from_str(emit(&case(), "powermodels-json").text()).unwrap();
    let read = |doc: &Value| {
        parse(Source::from_memory("switches.json", doc.to_string().into_bytes()).unwrap()).unwrap()
    };
    let control = read(&doc);
    assert_eq!(network(&control).switches().as_slice(), []);
    doc["switch"] = json!({
        "1":{"index":1,"uid":"closed","f_bus":10,"t_bus":20,"state":1,"status":1,"current_rating":0.4},
        "2":{"index":2,"uid":"open","f_bus":30,"t_bus":40,"state":0,"status":1},
        "3":{"index":3,"uid":"offline","f_bus":40,"t_bus":30,"state":0,"status":0}
    });
    let source = read(&doc);
    let replay = emit(&source, "powermodels-json");
    assert_eq!(replay.text(), doc.to_string());
    assert_eq!(omitted(&replay).as_slice(), &[] as &[&str]);
    let ir = serialize(&source);
    let restored = deserialize(
        Source::from_memory("switches.pio.json", ir.text().as_bytes().to_vec()).unwrap(),
    )
    .unwrap();
    for module in [&source, &restored] {
        assert_eq!(network(module).switches().len(), 3);
        for target in [
            "pandapower-json",
            "surge-json",
            "pslf",
            "powerworld",
            "pypsa-csv",
        ] {
            let bare = emit(&control, target);
            assert_eq!(omitted(&bare).as_slice(), &[] as &[&str], "{target}");
            let out = emit(module, target);
            assert!(
                out.artifacts == bare.artifacts,
                "{target} now writes switch data"
            );
            let messages = omitted(&out);
            assert_eq!(messages.len(), 1, "{target}: {messages:?}");
            assert!(messages[0].contains("3 switch"), "{target}");
        }
        for (target, file) in [
            ("xiidm", "case.xiidm"),
            ("jiidm", "case.jiidm"),
            ("psse35", "case.raw"),
            ("psse-rawx", "case.rawx"),
            ("powermodels-json", "case.json"),
        ] {
            let out = emit(module, target);
            assert_eq!(omitted(&out).as_slice(), &[] as &[&str], "{target}");
            let back =
                parse(Source::from_memory(file, out.text().as_bytes().to_vec()).unwrap()).unwrap();
            let n = network(&back);
            let devices = n.switches();
            if matches!(target, "xiidm" | "jiidm") {
                // The electrical bus view contracts the closed breaker.
                // The detailed view must still carry all three records.
                let switches = &n.detailed_connectivity().as_ref().unwrap().switches;
                let mut states: Vec<_> = switches
                    .iter()
                    .map(|s| (s.component.local_id(), s.open))
                    .collect();
                states.sort_unstable();
                assert_eq!(
                    states,
                    [("closed", false), ("offline", true), ("open", true)],
                    "{target}"
                );
                assert_eq!(n.buses().len(), 3, "{target}");
                assert_eq!(devices.len(), 2, "{target}");
                assert!(devices.iter().all(|s| !s.closed), "{target}");
                continue;
            }
            assert_eq!(devices.len(), 3, "{target}");
            let closed: Vec<_> = devices
                .iter()
                .filter(|s| s.closed)
                .map(|s| (s.from, s.to))
                .collect();
            assert_eq!(
                closed,
                [(powerio::BusId(10), powerio::BusId(20))],
                "{target}"
            );
        }
    }
}
