//! `[CONTROLS]` as typed data, and snapshots under an operating state.

use powerio_water::controls::{Control, ControlCondition};
use powerio_water::hydraulics::{HydraulicSnapshot, LinkLaw, OperatingState, ResistanceOptions};
use powerio_water::inp::{read_inp, write_inp};
use powerio_water::model::{LinkStatus, StatusOverride};

fn read(name: &str) -> powerio_water::WaterNetwork {
    let path = format!("{}/tests/data/{name}", env!("CARGO_MANIFEST_DIR"));
    read_inp(&std::fs::read_to_string(path).unwrap())
        .unwrap()
        .network
}

fn open() -> StatusOverride {
    StatusOverride::Status(LinkStatus::Open)
}

fn closed() -> StatusOverride {
    StatusOverride::Status(LinkStatus::Closed)
}

#[test]
fn net1_and_net3_controls_read_as_stated() {
    let net1 = read("epanet-examples/Net1.inp");
    assert_eq!(
        net1.controls().unwrap(),
        [
            Control {
                link: "9".into(),
                action: open(),
                condition: ControlCondition::Below {
                    node: "2".into(),
                    value: 110.0
                }
            },
            Control {
                link: "9".into(),
                action: closed(),
                condition: ControlCondition::Above {
                    node: "2".into(),
                    value: 140.0
                }
            },
        ]
    );
    let net3 = read("epanet-examples/Net3.inp").controls().unwrap();
    assert_eq!(net3.len(), 6);
    assert_eq!(net3[0].condition, ControlCondition::Time(3_600));
    assert_eq!(net3[1].condition, ControlCondition::Time(15 * 3_600));
    assert_eq!(net3[4].link, "330");
    assert_eq!(net3[4].action, closed());
    // Controls stay verbatim for writing.
    let text = write_inp(&read("epanet-examples/Net1.inp"));
    assert!(text.contains("LINK 9 OPEN IF NODE 2 BELOW 110"));
}

#[test]
fn clock_times_and_settings() {
    let mut net = read("epanet-examples/Net1.inp");
    net.retained.retain(|s| s.name != "CONTROLS");
    net.retained.push(powerio_water::model::RetainedSection {
        name: "CONTROLS".into(),
        lines: vec![
            "Link 9 0.8 AT CLOCKTIME 6 AM".into(),
            "link 9 open at clocktime 1:30 pm".into(),
            "LINK 9 CLOSED AT CLOCKTIME 12 AM".into(),
            "LINK 9 1.2 AT TIME 90 MIN".into(),
            "LINK 9 OPEN AT CLOCKTIME 13:00".into(),
        ],
    });
    let c = net.controls().unwrap();
    assert_eq!(c[0].action, StatusOverride::Setting(0.8));
    assert_eq!(c[0].condition, ControlCondition::ClockTime(6 * 3_600));
    assert_eq!(
        c[1].condition,
        ControlCondition::ClockTime(13 * 3_600 + 1_800)
    );
    assert_eq!(c[2].condition, ControlCondition::ClockTime(0));
    assert_eq!(c[3].condition, ControlCondition::Time(5_400));
    assert_eq!(c[4].condition, ControlCondition::ClockTime(13 * 3_600));
    assert_eq!(net.start_clock_time(), 0);
    assert_eq!(
        read("epanet-examples/Net2.inp").start_clock_time(),
        8 * 3_600
    );

    for bad in [
        "PUMP 9 OPEN AT TIME 1",
        "LINK 9 SHUT AT TIME 1",
        "LINK 9 OPEN IF NODE 2 NEAR 3",
        "LINK 9 OPEN AT NOON 1",
        "LINK 9 OPEN AT CLOCKTIME 13 PM",
    ] {
        let mut n = net.clone();
        n.retained.retain(|s| s.name != "CONTROLS");
        n.retained.push(powerio_water::model::RetainedSection {
            name: "CONTROLS".into(),
            lines: vec![bad.into()],
        });
        assert!(n.controls().is_err(), "{bad}");
    }
}

/// An operating state replaces `[STATUS]` and the tanks' initial levels.
#[test]
fn snapshots_under_an_operating_state() {
    let net = read("epanet-examples/Net3.inp");
    let plain = HydraulicSnapshot::build(&net, 0, ResistanceOptions::default()).unwrap();
    let law =
        |s: &HydraulicSnapshot, id: &str| s.links.iter().find(|l| l.id == id).unwrap().law.clone();
    // Net3 starts with pump 10 closed by [STATUS].
    assert_eq!(law(&plain, "10"), LinkLaw::Closed);
    let state = OperatingState {
        status: vec![("10".into(), open()), ("335".into(), closed())],
        tank_heads: vec![("1".into(), 50.0)],
    };
    let snap =
        HydraulicSnapshot::build_with(&net, 0, ResistanceOptions::default(), &state).unwrap();
    assert!(matches!(law(&snap, "10"), LinkLaw::PumpCurve { .. }));
    assert_eq!(law(&snap, "335"), LinkLaw::Closed);
    let tank = snap.nodes.iter().find(|n| n.id == "1").unwrap();
    assert_eq!(tank.fixed_head, Some(50.0));
    // A speed setting scales the pump curve.
    let state = OperatingState {
        status: vec![("10".into(), StatusOverride::Setting(0.5))],
        ..OperatingState::default()
    };
    let half =
        HydraulicSnapshot::build_with(&net, 0, ResistanceOptions::default(), &state).unwrap();
    let full = HydraulicSnapshot::build_with(
        &net,
        0,
        ResistanceOptions::default(),
        &OperatingState {
            status: vec![("10".into(), open())],
            ..OperatingState::default()
        },
    )
    .unwrap();
    let (LinkLaw::PumpCurve { a: ah, .. }, LinkLaw::PumpCurve { a: af, .. }) =
        (law(&half, "10"), law(&full, "10"))
    else {
        panic!("pump 10 should run")
    };
    assert!((ah - 0.25 * af).abs() < 1e-9 * af);
}
