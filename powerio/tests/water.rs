//! EPANET `.inp` water networks through the facade.

use powerio::{Destination, EmittedOutput, PioValue, Source};

fn fixture(name: &str) -> String {
    format!(
        "{}/../powerio-water/tests/data/{name}",
        env!("CARGO_MANIFEST_DIR")
    )
}

fn emitted_bytes(result: powerio::EmitResult) -> Vec<u8> {
    let EmittedOutput::Memory { mut artifacts } = result.into_output() else {
        unreachable!("a memory destination returns memory artifacts")
    };
    artifacts.pop().unwrap().into_bytes()
}

#[test]
fn inp_parses_to_a_water_network_by_extension_and_by_token() {
    let module = powerio::parse(fixture("two_loop.inp")).unwrap();
    let PioValue::WaterNetwork(network) = module.value() else {
        panic!(
            "expected a water network, got {}",
            module.value().type_name()
        )
    };
    assert_eq!(network.pipes.len(), 8);
    assert_eq!(module.value().type_name(), "powerio.WaterNetwork");

    let text = std::fs::read(fixture("two_loop.inp")).unwrap();
    let options = powerio::ParseOptions::default()
        .format("epanet-inp")
        .unwrap();
    let by_token =
        powerio::parse_with_options(Source::from_memory("network", text).unwrap(), &options)
            .unwrap();
    assert!(matches!(by_token.value(), PioValue::WaterNetwork(_)));

    // `epanet` is an alias of the token, as `resolve_format` has it.
    let text = std::fs::read(fixture("two_loop.inp")).unwrap();
    let options = powerio::ParseOptions::default().format("epanet").unwrap();
    let by_alias =
        powerio::parse_with_options(Source::from_memory("network", text).unwrap(), &options)
            .unwrap();
    assert!(matches!(by_alias.value(), PioValue::WaterNetwork(_)));
}

#[test]
fn emission_echoes_then_writes_canonically() {
    let path = fixture("feature_tour.inp");
    let module = powerio::parse(&path).unwrap();
    let echoed = emitted_bytes(
        powerio::emit(
            &module,
            "epanet-inp",
            Destination::memory("out.inp").unwrap(),
        )
        .unwrap(),
    );
    assert_eq!(echoed, std::fs::read(&path).unwrap());
    // The aliases `resolve_format` reports as emittable emit the same bytes.
    for alias in ["inp", "EPANET"] {
        let by_alias = emitted_bytes(
            powerio::emit(&module, alias, Destination::memory("out.inp").unwrap()).unwrap(),
        );
        assert_eq!(by_alias, echoed, "{alias}");
    }

    // Without its source the module writes the canonical text, which reads
    // back to the same network.
    let severed = module.clone().sever_source();
    let canonical = emitted_bytes(
        powerio::emit(
            &severed,
            "epanet-inp",
            Destination::memory("out.inp").unwrap(),
        )
        .unwrap(),
    );
    let reparsed = powerio::parse(Source::from_memory("out.inp", canonical).unwrap()).unwrap();
    let (PioValue::WaterNetwork(a), PioValue::WaterNetwork(b)) = (reparsed.value(), module.value())
    else {
        panic!("both are water networks")
    };
    assert_eq!(a, b);
}

#[test]
fn water_networks_refuse_grid_formats_and_the_ir() {
    let module = powerio::parse(fixture("two_loop.inp")).unwrap();
    let refused = powerio::emit(&module, "matpower", Destination::memory("x.m").unwrap());
    assert!(refused.is_err());
    let error = powerio::serialize(&module, Destination::memory("x.pio.json").unwrap())
        .err()
        .unwrap();
    assert_eq!(error.info().unwrap().code, "EMIT.MODULE.UNSUPPORTED_VALUE");
}
