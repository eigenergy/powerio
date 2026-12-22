//! IIDM positions are global within each element tag, across voltage levels.
mod common;

use common::element_map::{Kind, ReadBack, Written, check_format, check_retained_echo_has_no_map};
use powerio::RowRef;
use serde_json::Value;

fn read(kind: Kind, row: &RowRef, attribute: impl Fn(&str) -> String) -> ReadBack {
    let id = attribute("id");
    assert_eq!(row.key.as_deref(), Some(id.as_str()));
    let bus = |value: &str| value.strip_prefix('B').unwrap().parse().unwrap();
    match kind {
        Kind::Bus => {
            assert_eq!(row.table, "bus");
            ReadBack::Bus(bus(&id))
        }
        Kind::Generator => {
            assert_eq!(row.table, "generator");
            ReadBack::Generator(bus(&attribute("connectableBus")))
        }
        Kind::Branch => {
            assert!(matches!(
                row.table.as_str(),
                "line" | "twoWindingsTransformer"
            ));
            ReadBack::Branch(
                bus(&attribute("connectableBus1")),
                bus(&attribute("connectableBus2")),
            )
        }
    }
}

fn xml(written: &Written, kind: Kind, row: &RowRef) -> ReadBack {
    let tag = format!("<iidm:{} ", row.table);
    let record = written
        .text()
        .split(&tag)
        .nth(row.index + 1)
        .unwrap()
        .split('>')
        .next()
        .unwrap();
    read(kind, row, |key| {
        record
            .split_once(&format!("{key}=\""))
            .unwrap_or_else(|| panic!("no {key} in {record}"))
            .1
            .split('"')
            .next()
            .unwrap()
            .to_owned()
    })
}

fn collect<'a>(value: &'a Value, key: &str, rows: &mut Vec<&'a Value>) {
    match value {
        Value::Object(obj) => {
            for (name, child) in obj {
                if name == key {
                    rows.extend(child.as_array().unwrap());
                } else {
                    collect(child, key, rows);
                }
            }
        }
        Value::Array(items) => {
            for item in items {
                collect(item, key, rows);
            }
        }
        _ => {}
    }
}

fn json(written: &Written, kind: Kind, row: &RowRef) -> ReadBack {
    let doc: Value = serde_json::from_str(written.text()).unwrap();
    let key = if kind == Kind::Bus {
        "buses".to_owned()
    } else {
        format!("{}s", row.table)
    };
    let mut rows = Vec::new();
    collect(&doc, &key, &mut rows);
    let record = rows[row.index];
    read(kind, row, |name| {
        record[name]
            .as_str()
            .unwrap_or_else(|| panic!("no {name} in {record}"))
            .to_owned()
    })
}

#[test]
fn mapped_iidm_rows_are_the_actual_written_records() {
    for (target, reader) in [
        ("xiidm", xml as fn(&Written, Kind, &RowRef) -> ReadBack),
        ("jiidm", json),
    ] {
        let written = check_format(target, reader);
        let map = written.map();
        assert!(
            map.bus()
                .chain(map.generator())
                .chain(map.branch())
                .all(|(_, r)| r.is_some())
        );
        assert_eq!(
            map.branch()
                .filter(|(_, r)| r.unwrap().table == "twoWindingsTransformer")
                .count(),
            2
        );
        check_retained_echo_has_no_map(&written, target);
    }
}

/// Two configured buses on the same calculated bus have no unique row.
/// They still consume two positions before the unnamed node-breaker bus.
#[test]
fn ambiguous_and_unnamed_buses_do_not_shift_positions() {
    let xml = r#"<network xmlns="http://www.powsybl.org/schema/iidm/1_17" id="mixed"
        caseDate="2026-01-01T00:00:00Z" forecastDistance="0" sourceFormat="test" minimumValidationLevel="STEADY_STATE_HYPOTHESIS">
        <substation id="S">
          <voltageLevel id="V" nominalV="110" topologyKind="BUS_BREAKER">
            <busBreakerTopology>
              <bus id="A"/><bus id="B"/>
              <switch id="SW" kind="BREAKER" open="false" bus1="A" bus2="B"/>
            </busBreakerTopology>
            <load id="LA" p0="1" q0="0" bus="A" connectableBus="A"/>
            <load id="LB" p0="1" q0="0" bus="B" connectableBus="B"/>
          </voltageLevel>
          <voltageLevel id="W" nominalV="110" topologyKind="NODE_BREAKER">
            <nodeBreakerTopology>
              <bus nodes="0" v="110" angle="0"/><busbarSection id="BBS" node="0"/>
            </nodeBreakerTopology>
            <load id="LC" p0="1" q0="0" node="0"/>
          </voltageLevel>
        </substation>
    </network>"#;
    let source = powerio::Source::from_memory("mixed.xiidm", xml.as_bytes().to_vec()).unwrap();
    let module = powerio::parse(source).unwrap().sever_source();
    for target in ["xiidm", "jiidm"] {
        let written = common::element_map::emit(&module, target);
        let buses: Vec<_> = written.map().bus().map(|(_, row)| row).collect();
        assert_eq!(buses.len(), 2);
        assert_eq!(buses.iter().filter(|r| r.is_none()).count(), 1);
        let row = buses.into_iter().flatten().next().unwrap();
        assert_eq!(
            (row.table.as_str(), row.index, row.key.as_deref()),
            ("bus", 2, None)
        );
        assert_eq!(
            written
                .result
                .diagnostics()
                .iter()
                .filter(|d| d.code() == "EMIT.ELEMENT_MAP.UNMAPPED")
                .count(),
            1
        );
    }
}
