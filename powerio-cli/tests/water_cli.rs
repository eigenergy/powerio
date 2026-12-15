//! `powerio summary` and `powerio convert` on EPANET `.inp` water networks.

use std::path::{Path, PathBuf};
use std::process::{Command, Output};

fn bin() -> &'static str {
    env!("CARGO_BIN_EXE_powerio")
}

fn fixture(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../powerio-water/tests/data")
        .join(name)
}

fn run(args: &[&str]) -> Output {
    Command::new(bin()).args(args).output().unwrap()
}

#[test]
fn summary_counts_a_water_network() {
    let input = fixture("epanet-examples/Net1.inp");
    let out = run(&["summary", input.to_str().unwrap()]);
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let v: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(v["kind"], "water");
    assert_eq!(v["junctions"], 9);
    assert_eq!(v["pipes"], 12);
    assert_eq!(v["pumps"], 1);
    assert_eq!(v["flow_units"], "GPM");
    assert_eq!(v["duration_s"], 86_400);
}

#[test]
fn convert_echoes_epanet_and_refuses_crossing_families() {
    let input = fixture("two_loop.inp");
    let dir = std::env::temp_dir().join(format!("powerio-water-cli-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let output = dir.join("out.inp");
    let _ = std::fs::remove_file(&output);
    let out = run(&[
        "convert",
        input.to_str().unwrap(),
        "--to",
        "inp",
        "-o",
        output.to_str().unwrap(),
    ]);
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert_eq!(
        std::fs::read(&output).unwrap(),
        std::fs::read(&input).unwrap()
    );

    // A water network has no grid form, and a grid case no water form.
    let out = run(&["convert", input.to_str().unwrap(), "--to", "matpower"]);
    assert!(!out.status.success());
    assert!(String::from_utf8_lossy(&out.stderr).contains("epanet-inp"));
    let case9 = Path::new(env!("CARGO_MANIFEST_DIR")).join("../tests/data/case9.m");
    let out = run(&["convert", case9.to_str().unwrap(), "--to", "epanet-inp"]);
    assert!(!out.status.success());
    assert!(String::from_utf8_lossy(&out.stderr).contains("has no water form"));
    let _ = std::fs::remove_dir_all(&dir);
}
