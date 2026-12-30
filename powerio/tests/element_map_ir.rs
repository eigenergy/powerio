//! PowerIO IR identity element map (eigenergy/powerio#916, rule 7).

mod common;

use common::element_map::{Kind, ReadBack, Written, case, check_map, network, serialize};
use powerio::RowRef;
use serde_json::Value;

#[allow(clippy::cast_possible_truncation)]
fn read(written: &Written, kind: Kind, row: &RowRef) -> ReadBack {
    let document: Value = serde_json::from_str(written.text()).unwrap();
    let network = &document["value"]["data"];
    let record = &network[row.table.as_str()][row.index];
    let number = |field: &str| record[field].as_u64().unwrap() as usize;
    match kind {
        Kind::Bus => ReadBack::Bus(number("id")),
        Kind::Branch => ReadBack::Branch(number("from"), number("to")),
        Kind::Generator => ReadBack::Generator(number("bus")),
    }
}

#[test]
fn serialize_returns_the_identity_map() {
    let module = case();
    let written = serialize(&module);
    check_map(network(&module), &written, "pio-ir", read);
    let map = written.map();
    for (position, (_, row)) in map.branch().enumerate() {
        let row = row.unwrap();
        assert_eq!((row.table.as_str(), row.index), ("branches", position));
    }
    assert_eq!(
        serialize(&module).map().to_json(),
        map.to_json(),
        "the identity map is deterministic"
    );
}

#[test]
fn compact_ir_preserves_strings_generated_ids_and_indented_input() {
    let mut module = case();
    let powerio::PioValue::BalancedNetwork(net) = module.value_mut() else {
        unreachable!()
    };
    net.branches_mut()[0].uid = None;
    let retained = serde_json::json!({"label": "a  b\n\"c\""});
    module
        .insert_extension("test.example", retained.clone())
        .unwrap();
    let written = serialize(&module);
    let text = written.text();
    assert!(!text.contains('\n'));
    assert!(text.starts_with(r#"{"schema":"pio-ir","#));
    let doc: Value = serde_json::from_str(text).unwrap();
    let uid = written.map().branch().next().unwrap().0;
    assert_eq!(doc["value"]["data"]["branches"][0]["uid"], uid);
    assert!(network(&module).branches()[0].uid.is_none());
    let indented = serde_json::to_vec_pretty(&doc).unwrap();
    assert!(text.len() < indented.len());
    for bytes in [text.as_bytes(), &indented] {
        let restored = powerio::deserialize(bytes).unwrap();
        assert_eq!(restored.extensions()["test.example"], retained);
        assert_eq!(
            serialize(&restored).map().to_json(),
            written.map().to_json()
        );
    }
}
