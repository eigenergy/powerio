//! Measure the full retained native document separately from source byte replay.
use super::{Sample, measure};
use powerio::{Destination, EmittedOutput, FormatId, PioModule, PioValue, Source};
use powerio_tx::network::{BalancedNetwork, Branch, Bus, BusId, BusType, Generator, Load};

type Module = PioModule<PioValue>;

fn chain(n: usize) -> Module {
    let buses = (1..=n)
        .map(|i| {
            Bus::new(
                BusId(i),
                if i == 1 { BusType::Ref } else { BusType::Pq },
                110.0,
            )
        })
        .collect();
    let branches = (1..n)
        .map(|i| Branch::new(BusId(i), BusId(i + 1), 0.001, 0.01))
        .collect();
    let mut net = BalancedNetwork::in_memory("retention", 100.0, buses, branches);
    let mut generator = Generator::new(BusId(1));
    generator.pg = (n - 1) as f64;
    generator.pmax = generator.pg * 2.0;
    generator.mbase = 100.0;
    net.generators_mut().push(generator);
    net.loads_mut()
        .extend((2..=n).map(|i| Load::new(BusId(i), 1.0, 0.2)));
    net.assign_missing_component_ids();
    PioModule::new(PioValue::BalancedNetwork(net))
}

fn content(output: powerio::EmitResult) -> Vec<u8> {
    let EmittedOutput::Memory { artifacts } = output.into_output() else {
        panic!("expected an in-memory document")
    };
    assert_eq!(artifacts.len(), 1);
    artifacts[0].bytes().to_vec()
}

fn read(bytes: Vec<u8>, target: &str) -> Module {
    let source = Source::from_memory("case.json", bytes)
        .unwrap()
        .with_format(FormatId::new(target).unwrap());
    powerio::parse(source).unwrap()
}

fn emit(module: &Module, target: &str) -> powerio::EmitResult {
    powerio::emit(module, target, Destination::memory("case.json").unwrap()).unwrap()
}

fn run_case(target: &str, n: usize) {
    let native = content(emit(&chain(n), target));
    let input = native.clone();
    let (module, parse) = measure(|| read(input, target));
    let retained: usize = module
        .extensions()
        .values()
        .map(|v| v.to_string().len())
        .sum();
    assert!(retained > 0);
    assert_eq!(native, content(emit(&module, target)));

    let (doc, serialize) = measure(|| {
        powerio::serialize(&module, Destination::memory("case.pio.json").unwrap()).unwrap()
    });
    let ir = content(doc);
    let ir_len = ir.len();
    let mut restored =
        powerio::deserialize(Source::from_memory("case.pio.json", ir).unwrap()).unwrap();
    let PioValue::BalancedNetwork(net) = restored.value_mut() else {
        panic!("expected a balanced network")
    };
    assert_eq!(net.loads().len(), n - 1);
    net.loads_mut()[0].p = 7.5;
    let (written, fresh) = measure(|| emit(&restored, target));
    let output = content(written);
    assert_ne!(output, native);
    let checked = read(output, target);
    let PioValue::BalancedNetwork(net) = checked.value() else {
        panic!("expected the edited network")
    };
    assert_eq!(net.buses().len(), n);
    assert_eq!(net.branches().len(), n - 1);
    assert_eq!(net.loads().len(), n - 1);
    assert_eq!(
        net.loads()
            .iter()
            .filter(|l| (l.p - 7.5).abs() < 1e-10)
            .count(),
        1
    );

    for (
        op,
        Sample {
            allocs,
            bytes,
            peak,
            micros,
        },
    ) in [
        ("parse", parse),
        ("serialize", serialize),
        ("edited_write", fresh),
    ] {
        println!(
            "{target}\t{n}\t{op}\t{}\t{retained}\t{ir_len}\t{allocs}\t{bytes}\t{peak}\t{micros}",
            native.len()
        );
    }
}

pub(super) fn run() {
    println!(
        "format\tbuses\top\tinput_bytes\textension_bytes\tir_bytes\tallocs\talloc_bytes\tpeak_live_bytes\twall_micros"
    );
    for n in [100, 1000] {
        for target in ["sienna-0-4-json", "powersystems-json"] {
            run_case(target, n);
        }
    }
}
