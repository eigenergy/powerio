use powerio::{BusId, Destination, EmittedOutput, PioModule, PioValue, Source};

const CASE: &[u8] = include_bytes!("../../tests/data/hvdc/terminal_powers.m");

fn check_terminals(module: &PioModule<PioValue>) {
    let PioValue::BalancedNetwork(raw) = module.value() else {
        panic!("balanced")
    };
    let normalized = raw.to_normalized().unwrap();
    for (network, base) in [(raw, 1.), (&normalized, 100.)] {
        let lines = network.hvdc();
        let expected = [(-97., 11., 100., -6.), (50., -3., -47., 8.)];
        let injections = network.calc_hvdc_injections();
        assert_eq!(injections.n_injecting(), 2);
        for (i, (pf, qf, pt, qt)) in expected.into_iter().enumerate() {
            let line = &lines[i];
            let flows = line.calc_bus_to_device_powers();
            assert_eq!((line.from, line.to), (BusId(30), BusId(4)));
            let a = &injections.terminals[2 * i];
            let b = &injections.terminals[2 * i + 1];
            for (value, want) in [
                (flows.p_from, pf),
                (flows.q_from, qf),
                (flows.p_to, pt),
                (flows.q_to, qt),
                (flows.calc_active_loss(), 3.),
                (a.p, -pf),
                (a.q, -qf),
                (b.p, -pt),
                (b.q, -qt),
            ] {
                assert!(
                    (value * base - want).abs() < 1e-12,
                    "{value} x {base} expected {want}"
                );
            }
        }
        assert!((network.generators()[0].pg * base - 40.).abs() < 1e-12);
        assert!((network.generators()[0].qg * base - 7.).abs() < 1e-12);
    }
    assert_eq!(raw.calc_hvdc_injections().out_of_service, vec![2]);
}

#[test]
fn both_ends_use_bus_to_device_power_and_only_online_links_inject() {
    let m =
        powerio::parse(Source::from_memory("terminal_powers.m", CASE.to_vec()).unwrap()).unwrap();
    check_terminals(&m);
    let encoded = powerio::serialize(&m, Destination::memory("case.pio.json").unwrap()).unwrap();
    let EmittedOutput::Memory { artifacts } = encoded.output() else {
        panic!("memory")
    };
    let restored = powerio::deserialize(
        Source::from_memory("case.pio.json", artifacts[0].bytes().to_vec()).unwrap(),
    )
    .unwrap();
    check_terminals(&restored);
}
