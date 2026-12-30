use powerio::{
    Destination, EmittedOutput, FormatId, PioValue, Source, deserialize, emit, parse, serialize,
};

fn memory_text(result: powerio::EmitResult) -> String {
    let EmittedOutput::Memory { mut artifacts } = result.into_output() else {
        panic!("memory destination returned a path output");
    };
    String::from_utf8(artifacts.pop().unwrap().into_bytes()).unwrap()
}

fn raw_case(revision: u32) -> String {
    let generator = if revision >= 35 {
        "1, 'A', 20, 5, 50, -50, 1, 0, 0, 100, 0.0019, 0.29, 0.02, 0.31, 1.03, 1, 87.5, 80, 0, 3, 2, 0.75, 3, 0.25, 0, 1, 0, 1, 1, 0.97"
    } else {
        "1, 'A', 20, 5, 50, -50, 1, 0, 100, 0.0019, 0.29, 0.02, 0.31, 1.03, 1, 87.5, 80, 0, 2, 0.75, 3, 0.25, 0, 1, 0, 1, 1, 0.97"
    };
    format!(
        "0, 100, {revision}, 0, 0, 60 / synthetic\n\
         generator fidelity\n\
         \n\
         0 / END OF SYSTEM-WIDE DATA, BEGIN BUS DATA\n\
         1, 'BUS1', 230, 3, 1, 1, 1, 1, 0, 1.1, 0.9, 1.1, 0.9\n\
         0 / END OF BUS DATA, BEGIN LOAD DATA\n\
         0 / END OF LOAD DATA, BEGIN FIXED SHUNT DATA\n\
         0 / END OF FIXED SHUNT DATA, BEGIN GENERATOR DATA\n\
         {generator}\n\
         0 / END OF GENERATOR DATA, BEGIN BRANCH DATA\n\
         0 / END OF BRANCH DATA, BEGIN TRANSFORMER DATA\n\
         0 / END OF TRANSFORMER DATA, BEGIN AREA DATA\n\
         Q\n"
    )
}

fn generator_fields(text: &str) -> Vec<String> {
    text.lines()
        .find(|line| line.trim_start().starts_with("1, 'A',"))
        .expect("fresh output has the retained generator id")
        .split(',')
        .map(|field| field.trim().trim_matches('\'').to_owned())
        .collect()
}

#[test]
fn raw_generator_id_and_tail_survive_ir_and_fresh_output_for_revisions_33_to_35() {
    for (revision, format) in [(33, "psse"), (34, "psse34"), (35, "psse35")] {
        let source = Source::from_memory(
            format!("generator-{revision}.raw"),
            raw_case(revision).into_bytes(),
        )
        .unwrap()
        .with_format(FormatId::new(format).unwrap());
        let module = parse(source).unwrap();
        let PioValue::BalancedNetwork(network) = &module.value() else {
            panic!("PSS/E RAW did not produce a balanced network");
        };
        let generator = &network.generators()[0];
        let metadata = network
            .detailed_connectivity()
            .as_deref()
            .unwrap()
            .component_metadata
            .iter()
            .find(|metadata| {
                metadata.component.component_type() == "generator"
                    && metadata.component.local_id() == generator.uid.as_deref().unwrap()
            })
            .unwrap();
        assert_eq!(metadata.properties["psse_eqid"], "A");
        assert_eq!(metadata.properties["psse_zx"], "0.29");

        let stored = serialize(
            &module,
            Destination::memory(format!("generator-{revision}.pio.json")).unwrap(),
        )
        .unwrap();
        let restored = deserialize(
            Source::from_memory(
                format!("generator-{revision}.pio.json"),
                memory_text(stored).into_bytes(),
            )
            .unwrap(),
        )
        .unwrap();
        if revision == 35 {
            let downgraded = emit(
                &restored,
                "psse",
                Destination::memory("fresh-33.raw").unwrap(),
            )
            .unwrap();
            assert!(downgraded.diagnostics().iter().any(|diagnostic| {
                diagnostic.code() == "EMIT.PSSE.FIELD_DROPPED"
                    && diagnostic.message().contains("BASLOD 3")
                    && diagnostic.message().contains("before revision 35")
            }));
        }
        let emitted = emit(
            &restored,
            format,
            Destination::memory(format!("fresh-{revision}.raw")).unwrap(),
        )
        .unwrap();
        let emitted = memory_text(emitted);
        let fields = generator_fields(&emitted);

        assert_eq!(fields[1], "A", "revision {revision}");
        let offset = usize::from(revision >= 35);
        assert_eq!(fields[9 + offset], "0.0019", "revision {revision}");
        assert_eq!(fields[10 + offset], "0.29", "revision {revision}");
        assert_eq!(fields[11 + offset], "0.02", "revision {revision}");
        assert_eq!(fields[12 + offset], "0.31", "revision {revision}");
        assert_eq!(fields[13 + offset], "1.03", "revision {revision}");
        assert_eq!(fields[15 + offset], "87.5", "revision {revision}");
        let owner_start = if revision >= 35 { 20 } else { 18 };
        if revision >= 35 {
            assert_eq!(fields[19], "3");
        }
        assert_eq!(fields[owner_start], "2", "revision {revision}");
        assert_eq!(fields[owner_start + 1], "0.75", "revision {revision}");
        assert_eq!(fields[owner_start + 2], "3", "revision {revision}");
        assert_eq!(fields[owner_start + 3], "0.25", "revision {revision}");
        assert_eq!(fields[owner_start + 8], "1", "revision {revision}");
        assert_eq!(fields[owner_start + 9], "0.97", "revision {revision}");

        let reparsed = parse(
            Source::from_memory(format!("fresh-{revision}.raw"), emitted.into_bytes())
                .unwrap()
                .with_format(FormatId::new(format).unwrap()),
        )
        .unwrap();
        let PioValue::BalancedNetwork(reparsed) = &reparsed.value() else {
            panic!("fresh PSS/E RAW did not produce a balanced network");
        };
        assert_eq!(reparsed.generators().len(), 1);
    }
}

const THREE_WINDING: &str = include_str!("../../tests/data/psse/case3_3w_v33.raw");

fn missing_bus_cases(index: usize, stat: u8) -> [(&'static str, &'static str, String); 2] {
    let mut buses = [1, 2, 3];
    buses[index] = 999;
    let [i, j, k] = buses;
    let raw = THREE_WINDING
        .replace("1,     2,     3,'1 '", &format!("{i}, {j}, {k},'1 '"))
        .replace(
            "0.00000E0,0.00000E0,2,'T3W         ',1,",
            &format!("0.01,-0.02,2,'T3W         ',{stat},"),
        );
    let rawx = serde_json::json!({"network": {
        "caseid":{"fields":["rev","sbase"],"data":[35,100]},
        "bus":{"fields":["ibus","name","baskv","ide"],"data":[[1,"B1",230,3],[2,"B2",138,1],[3,"B3",13.8,1]]},
        "transformer":{
            "fields":["ibus","jbus","kbus","ckt","stat","mag1","mag2","r1_2","x1_2","r2_3","x2_3","r3_1","x3_1","windv1","windv2","windv3","ang3","wdg1rate1","wdg2rate1","wdg3rate1","wdg1rate4","wdg2rate4","wdg3rate4"],
            "data":[[i,j,k,"1",stat,0.01,-0.02,0.01,0.1,0.02,0.2,0.03,0.3,1.0,1.025,0.95,30,100,110,50,120,130,70]]
        }
    }}).to_string();
    [("psse", "open.raw", raw), ("psse-rawx", "open.rawx", rawx)]
}

#[test]
fn absent_open_terminal_projects_only_the_live_pair_and_replays_the_source() {
    for (open, stat, from, to, x, tap1, tap2, angle, limit) in [
        (1, 2, 1, 3, 0.3, 1.0, 0.95, -30.0, 50.0),
        (2, 3, 1, 2, 0.1, 1.0, 1.025, 0.0, 100.0),
        (0, 4, 2, 3, 0.2, 1.025, 0.95, -30.0, 50.0),
    ] {
        for (format, name, text) in missing_bus_cases(open, stat) {
            let module =
                parse(Source::from_memory(name, text.as_bytes().to_vec()).unwrap()).unwrap();
            assert!(
                module
                    .diagnostics()
                    .iter()
                    .any(|d| d.code() == "READ.PSSE.VALUE_SUBSTITUTED"
                        && d.message().contains("999")
                        && d.message().contains(&format!("STAT {stat}")))
            );
            let echo = emit(&module, format, Destination::memory(name).unwrap()).unwrap();
            assert_eq!(memory_text(echo), text);
            let stored = serialize(&module, Destination::memory("open.pio.json").unwrap()).unwrap();
            let restored = deserialize(
                Source::from_memory("open.pio.json", memory_text(stored).into_bytes()).unwrap(),
            )
            .unwrap();
            let PioValue::BalancedNetwork(net) = restored.value() else {
                panic!("expected network")
            };
            net.validate().unwrap();
            assert_eq!(net.buses().len(), 3);
            assert_eq!(net.transformers_3w().as_slice(), []);
            assert_eq!(net.branches().len(), 1);
            let b = &net.branches()[0];
            assert!(b.in_service);
            assert_eq!(
                b.uid.as_deref(),
                Some(["999-2-3", "1-999-3", "1-2-999"][open])
            );
            assert_eq!((b.from.0, b.to.0), (from, to));
            let tap = tap1 / tap2;
            assert!((b.tap - tap).abs() < 1e-12);
            assert!((b.x - x * tap2 * tap2).abs() < 1e-12);
            assert!((b.r - b.x / 10.0).abs() < 1e-12);
            assert!((b.shift - angle).abs() < 1e-12);
            assert!((b.rate_a - limit).abs() < 1e-12);
            if format == "psse-rawx" {
                assert_eq!(b.rating_sets[0].name, "RATE4");
                assert!((b.rating_sets[0].rate_mva - (limit + 20.0)).abs() < 1e-12);
            }
            let mag = if open == 0 { 0.0 } else { 0.01 };
            let charging = b.calc_terminal_charging();
            assert!((charging.g_fr - mag * tap * tap).abs() < 1e-12);
            assert!((charging.b_fr + 2.0 * mag * tap * tap).abs() < 1e-12);
            let provenance = &b.extras["psse_open_terminal"];
            assert_eq!(provenance["bus"], 999);
            assert_eq!(provenance["winding"], open + 1);
            assert_eq!(provenance["stat"], stat);
            let fresh = emit(&restored, format, Destination::memory(name).unwrap()).unwrap();
            assert!(
                fresh
                    .diagnostics()
                    .iter()
                    .any(|d| d.message().contains("psse_open_terminal"))
            );
            let back =
                parse(Source::from_memory(name, memory_text(fresh).into_bytes()).unwrap()).unwrap();
            let PioValue::BalancedNetwork(net) = back.value() else {
                panic!("expected network")
            };
            assert_eq!(net.transformers_3w().as_slice(), []);
            assert_eq!(net.branches().len(), 1);
            let branch = &net.branches()[0];
            assert_eq!((branch.from, branch.to), (b.from, b.to));
            assert!((branch.x - b.x).abs() < 1e-10);
            assert!((branch.tap - tap).abs() < 1e-10);
            assert!((branch.b - b.b).abs() < 1e-10);
        }
    }
}

#[test]
fn missing_terminals_require_an_explicit_open_winding_and_an_unambiguous_basis() {
    for (index, stat) in [(0, 2), (1, 3), (2, 4), (1, 1), (2, 0)] {
        for (_, name, text) in missing_bus_cases(index, stat) {
            let err = parse(Source::from_memory(name, text.into_bytes()).unwrap()).unwrap_err();
            assert!(err.to_string().contains("unknown bus 999"), "{err}");
        }
    }
    let [(_, name, raw), _] = missing_bus_cases(1, 2);
    for invalid in [
        raw.replace("'1 ',1,1,1,0.01", "'1 ',2,1,1,0.01"),
        raw.replace("'1 ',1,1,1,0.01", "'1 ',3,1,1,0.01"),
        raw.replace("'1 ',1,1,1,0.01", "'1 ',1,1,1.5,0.01"),
        raw.replace("'T3W         ',2,", "'T3W         ',2.9,"),
        raw.replace("3.00000E-2,3.00000E-1", "1e-170,1e-170"),
        raw.replace("0.950000, 13.800", "0.000000, 13.800"),
        raw.replace("80.00, 0,     0,", "80.00, 1,     0,"),
    ] {
        assert_ne!(invalid, raw);
        assert!(parse(Source::from_memory(name, invalid.into_bytes()).unwrap()).is_err());
    }
}
