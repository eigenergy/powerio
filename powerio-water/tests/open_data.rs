//! Every vendored open network reads, echoes its bytes, round trips through
//! the canonical writer, and builds a snapshot. See the `README.md` beside
//! each data directory for provenance and licences.

use powerio_core::Source;
use powerio_water::hydraulics::{HydraulicSnapshot, ResistanceOptions};
use powerio_water::inp::{read_inp, write_inp};
use powerio_water::{emit_inp, parse};

fn data(dir: &str) -> std::path::PathBuf {
    std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/data")
        .join(dir)
}

/// Every `.inp` under `dir`, recursively, sorted.
fn networks(dir: &str) -> Vec<std::path::PathBuf> {
    fn walk(p: &std::path::Path, out: &mut Vec<std::path::PathBuf>) {
        for e in std::fs::read_dir(p).unwrap() {
            let path = e.unwrap().path();
            if path.is_dir() {
                walk(&path, out);
            } else if path.extension().is_some_and(|x| x == "inp") {
                out.push(path);
            }
        }
    }
    let mut out = Vec::new();
    walk(&data(dir), &mut out);
    out.sort();
    out
}

#[test]
fn every_open_network_reads_round_trips_and_builds() {
    let all: Vec<_> = networks("epanet-examples")
        .into_iter()
        .chain(networks("watermodels"))
        .collect();
    assert_eq!(all.len(), 38, "{all:#?}");
    for path in &all {
        let name = path.display();
        let text = std::fs::read_to_string(path).unwrap();
        let module = parse(Source::open(path).unwrap()).unwrap_or_else(|e| panic!("{name}: {e}"));
        assert_eq!(emit_inp(&module), text, "{name}: same-format echo");
        let net = read_inp(&text).unwrap().network;
        let again = read_inp(&write_inp(&net)).unwrap().network;
        assert_eq!(net, again, "{name}: canonical round trip");
        let snap = HydraulicSnapshot::build(&net, 0, ResistanceOptions::default())
            .unwrap_or_else(|e| panic!("{name}: {e}"));
        assert_eq!(snap.nodes.len(), net.node_count(), "{name}");
        assert_eq!(snap.links.len(), net.link_count(), "{name}");
        net.energy().unwrap_or_else(|e| panic!("{name}: {e}"));
    }
}

/// The EPANET examples are typed as the manual describes them.
#[test]
fn epanet_examples_have_their_stated_elements() {
    let count = |name: &str| {
        let net = read_inp(&std::fs::read_to_string(data("epanet-examples").join(name)).unwrap())
            .unwrap()
            .network;
        (
            net.junctions.len(),
            net.reservoirs.len(),
            net.tanks.len(),
            net.pipes.len(),
            net.pumps.len(),
            net.valves.len(),
        )
    };
    assert_eq!(count("Net1.inp"), (9, 1, 1, 12, 1, 0));
    assert_eq!(count("Net2.inp"), (35, 0, 1, 40, 0, 0));
    assert_eq!(count("Net3.inp"), (92, 2, 3, 117, 2, 0));
}

/// WaterModels' reader edge cases: a section EPANET does not define is kept
/// and reported, a data line before any section is ignored and reported,
/// and a leading comment is no data at all.
#[test]
fn watermodels_reader_edge_cases() {
    let read = |name: &str| {
        read_inp(&std::fs::read_to_string(data("watermodels/snapshot").join(name)).unwrap())
            .unwrap()
    };
    let codes = |name: &str| -> Vec<String> {
        read(name)
            .diagnostics
            .iter()
            .map(|d| d.code().to_string())
            .collect()
    };
    assert_eq!(codes("error-section.inp"), ["READ.INP.SECTION_RETAINED"]);
    assert_eq!(read("error-section.inp").network.retained[0].name, "ERROR");
    assert_eq!(codes("no-sections.inp"), ["READ.INP.LINE_OUTSIDE_SECTION"]);
    let top = codes("top-comment.inp");
    assert!(top.is_empty(), "{top:?}");
    assert_eq!(
        read("top-comment.inp").network.title,
        ["This is a valid section title."]
    );
}
