//! PowerModels status controls availability. State specifies the contact position.
mod common;
use common::element_map::{case, emit, network, serialize};
use powerio::{PioModule, PioValue, Source, deserialize, parse};
use serde_json::{Value, json};

fn document(status: Option<i32>, state: Option<i32>) -> Value {
    let mut doc: Value = serde_json::from_str(emit(&case(), "powermodels-json").text()).unwrap();
    let mut sw = json!({"index":1,"f_bus":10,"t_bus":20,"current_rating":0.4});
    if let Some(value) = status {
        sw["status"] = json!(value);
    }
    if let Some(value) = state {
        sw["state"] = json!(value);
    }
    doc["switch"]["1"] = sw;
    doc
}

fn read(input: &Value) -> PioModule<PioValue> {
    parse(Source::from_memory("case.json", input.to_string().into_bytes()).unwrap()).unwrap()
}

fn restored(input: &PioModule<PioValue>) -> PioModule<PioValue> {
    deserialize(
        Source::from_memory("case.pio.json", serialize(input).text().as_bytes().to_vec()).unwrap(),
    )
    .unwrap()
}

fn flags(m: &PioModule<PioValue>) -> (i64, i64) {
    let out = emit(m, "powermodels-json");
    let doc: Value = serde_json::from_str(out.text()).unwrap();
    let row = &doc["switch"]["1"];
    assert_eq!(row["current_rating"], 0.4);
    (
        row["status"].as_i64().unwrap(),
        row["state"].as_i64().unwrap(),
    )
}

#[test]
fn unavailable_switches_never_join_buses_but_retain_their_position() {
    for (status, state) in [(0, 1), (0, 0), (1, 0), (1, 1)] {
        let input = document(Some(status), Some(state));
        let m = read(&input);
        assert_eq!(emit(&m, "powermodels-json").text(), input.to_string());
        let closed = status == 1 && state == 1;
        let fresh = restored(&m);
        assert_eq!(network(&fresh).switches()[0].closed, closed);
        assert_eq!(flags(&fresh), (status.into(), state.into()));
        let n = network(&fresh).to_normalized().unwrap();
        assert_eq!(n.buses().len(), if closed { 3 } else { 4 });
        if !closed {
            let norm = restored(&PioModule::new(PioValue::BalancedNetwork(n)));
            assert_eq!(flags(&norm), flags(&fresh));
        }
        for fmt in [
            "xiidm",
            "jiidm",
            "cgmes",
            "ucte",
            "psse34",
            "psse35",
            "psse-rawx",
        ] {
            let out = emit(&fresh, fmt);
            let loss = out
                .result
                .diagnostics()
                .iter()
                .any(|d| d.message().contains("unavailable PowerModels switch"));
            assert_eq!(loss, status == 0, "{fmt} status {status}, state {state}");
            if !matches!(fmt, "xiidm" | "jiidm") {
                continue;
            }
            let back = parse(
                Source::from_memory(format!("case.{fmt}"), out.text().as_bytes().to_vec()).unwrap(),
            )
            .unwrap();
            let net = network(&back);
            assert_eq!(net.buses().len(), if closed { 3 } else { 4 });
            let detail = &net.detailed_connectivity().as_ref().unwrap().switches;
            assert_eq!(detail.len(), 1);
            assert_eq!(detail[0].open, !closed);
        }
    }
}

#[test]
fn missing_flags_and_explicit_edits_have_unambiguous_fresh_status() {
    for (status, state, expected) in [
        (None, Some(0), (1, 0)),
        (None, Some(1), (1, 1)),
        (Some(0), None, (0, 0)),
        (Some(1), None, (1, 1)),
        (None, None, (1, 1)),
    ] {
        let m = restored(&read(&document(status, state)));
        assert_eq!(flags(&m), expected);
    }
    let mut edited = read(&document(Some(0), Some(0)));
    let PioValue::BalancedNetwork(n) = edited.value_mut() else {
        panic!("balanced")
    };
    n.switches_mut()[0].closed = true;
    assert_eq!(flags(&restored(&edited)), (1, 1));
}
