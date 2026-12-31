//! Every JSON fixture in the corpus, classified, with its expected answer
//! stated here.
//!
//! A file picker in a consumer dispatches on this answer, so the classifier is
//! held to the whole corpus rather than to hand written snippets. Adding a
//! `.json` fixture without an entry fails the walk: a fixture whose class
//! nobody stated is a fixture nobody checked. An entry reading `ambiguous` or
//! `unknown` is a claim about the document, not a shrug — say beside it why
//! the markers cannot decide.

use std::path::{Path, PathBuf};

use powerio_tx::format::routing::{JSON_CLASSES, JsonClass, classify_json_text};

/// Every `.json` file under `tests/data`, by path relative to that directory,
/// with the family the classifier must answer and the detected format where
/// there is one.
const EXPECTED: &[(&str, &str, Option<&str>)] = &[
    // Golden Arrow and matrix table dumps: neither is a case document, and
    // neither carries a case marker at top level.
    ("capi_matrix/case30_arrow_coo.json", "unknown", None),
    ("capi_matrix/case9_arrow_coo.json", "unknown", None),
    // A BMOPF schema document describes cases; it is not one.
    ("dist/bmopf/draft_bmopf_schema.json", "unknown", None),
    ("dist/micro/lindist3flow-solution.pio.json", "module", None),
    // Oracle coefficients and solved voltages have no grid exchange marker.
    ("dist/micro/lindist3flow_oracle.json", "unknown", None),
    (
        "dist/bmopf/example_enwl_n1_f2.json",
        "distribution",
        Some("bmopf-json"),
    ),
    (
        "dist/bmopf/example_ieee13.json",
        "distribution",
        Some("bmopf-json"),
    ),
    // A three-phase pandapower network: the header names only pandapowerNet.
    // The facade reads its tables and parses it to a MulticonductorNetwork.
    (
        "dist/pandapower/tiny_3ph.json",
        "transmission",
        Some("pandapower-json"),
    ),
    (
        "dist/pmd/fourwire_linecode.json",
        "distribution",
        Some("pmd-json"),
    ),
    (
        "dist/pmd/case3_balanced.json",
        "distribution",
        Some("pmd-json"),
    ),
    (
        "dist/pmd/case3_balanced_multinetwork.json",
        "distribution",
        Some("pmd-json"),
    ),
    ("dist/pmd/ieee13.json", "distribution", Some("pmd-json")),
    // PMD exports of the ENGINEERING and MATHEMATICAL models of one case:
    // the `data_model` value tells the two apart.
    (
        "dist/pmd/math/case3_balanced_cap_eng.json",
        "distribution",
        Some("pmd-json"),
    ),
    (
        "dist/pmd/math/case3_balanced_cap_math.json",
        "distribution",
        Some("pmd-math-json"),
    ),
    (
        "dist/pmd/math/case3_balanced_math.json",
        "distribution",
        Some("pmd-math-json"),
    ),
    (
        "dist/pmd/math/case3_unbalanced_switch_eng.json",
        "distribution",
        Some("pmd-json"),
    ),
    (
        "dist/pmd/math/case3_unbalanced_switch_math.json",
        "distribution",
        Some("pmd-math-json"),
    ),
    (
        "dist/pmd/math/case3_unbalanced_ZIPloads_eng.json",
        "distribution",
        Some("pmd-json"),
    ),
    (
        "dist/pmd/math/case3_unbalanced_ZIPloads_math.json",
        "distribution",
        Some("pmd-math-json"),
    ),
    (
        "dist/pmd/math/ut_trans_2w_yy_eng.json",
        "distribution",
        Some("pmd-json"),
    ),
    (
        "dist/pmd/math/ut_trans_2w_yy_math.json",
        "distribution",
        Some("pmd-math-json"),
    ),
    // The multiconductor MG-RAVENS profile: its top level tables name
    // ConnectivityNode and PerLengthLineParameter, which the balanced
    // profile does not.
    (
        "dist/ravens/case3_balanced.json",
        "distribution",
        Some("ravens-json"),
    ),
    // This fragment states the machine connection on the equipment itself.
    (
        "dist/ravens/GeneratorPhaseConnections.json",
        "distribution",
        Some("ravens-json"),
    ),
    ("egret/case14.json", "transmission", Some("egret-json")),
    ("egret/case30.json", "transmission", Some("egret-json")),
    ("egret/case9.json", "transmission", Some("egret-json")),
    ("egret/dcline3.json", "transmission", Some("egret-json")),
    // PowerIO IR documents a published release wrote.
    ("pio-ir/0.11.6/hvdc-ac-pf-instance.pio.json", "module", None),
    ("pio-ir/0.11.6/hvdc-dc-pf-instance.pio.json", "module", None),
    ("pio-ir/0.12.9/powersystems.pio.json", "module", None),
    ("pio-ir/0.12.9/sienna.pio.json", "module", None),
    (
        "opfdataset/example_0.json",
        "transmission",
        Some("opfdata-json"),
    ),
    ("goc3/goc3_small.json", "transmission", Some("goc3-json")),
    (
        "goc3/goc3_small_solution.json",
        "transmission",
        Some("goc3-json"),
    ),
    (
        "pandapower/example.json",
        "transmission",
        Some("pandapower-json"),
    ),
    // PyPSA sidecars: a coordinate reference system string and an empty
    // metadata object, both beside the CSV folder that carries the case.
    ("pypsa/example/crs.json", "unknown", None),
    ("pypsa/example/meta.json", "unknown", None),
    // PowSybl JIIDM fixtures use JSON from IIDM 1.11 onward.
    (
        "xiidm/powsybl/V1_11/eurostag-tutorial1-lf.json",
        "transmission",
        Some("jiidm"),
    ),
    (
        "xiidm/powsybl/V1_12/eurostag-tutorial1-lf.json",
        "transmission",
        Some("jiidm"),
    ),
    (
        "xiidm/powsybl/V1_13/eurostag-tutorial1-lf.json",
        "transmission",
        Some("jiidm"),
    ),
    (
        "xiidm/powsybl/V1_14/eurostag-tutorial1-lf.json",
        "transmission",
        Some("jiidm"),
    ),
    (
        "xiidm/powsybl/V1_15/eurostag-tutorial1-lf.json",
        "transmission",
        Some("jiidm"),
    ),
    (
        "xiidm/powsybl/V1_16/eurostag-tutorial1-lf.json",
        "transmission",
        Some("jiidm"),
    ),
    (
        "xiidm/powsybl/V1_17/eurostag-tutorial1-lf.json",
        "transmission",
        Some("jiidm"),
    ),
];

fn data_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../tests/data")
}

fn json_fixtures(root: &Path, out: &mut Vec<String>, prefix: &str) {
    let mut entries: Vec<_> = std::fs::read_dir(root)
        .expect("the corpus directory must be readable")
        .filter_map(Result::ok)
        .map(|e| e.path())
        .collect();
    entries.sort();
    for path in entries {
        let name = path
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or_default();
        // `large/` is gitignored and fetched on demand, so it is not corpus.
        if name.starts_with('.') || name == "large" {
            continue;
        }
        let rel = if prefix.is_empty() {
            name.to_owned()
        } else {
            format!("{prefix}/{name}")
        };
        if path.is_dir() {
            json_fixtures(&path, out, &rel);
        } else if path
            .extension()
            .is_some_and(|e| e.eq_ignore_ascii_case("json"))
        {
            out.push(rel);
        }
    }
}

#[test]
fn every_json_fixture_classifies_as_stated() {
    let root = data_root();
    let mut found = Vec::new();
    json_fixtures(&root, &mut found, "");

    for rel in &found {
        let (_, family, format) = EXPECTED
            .iter()
            .find(|(name, _, _)| name == rel)
            .unwrap_or_else(|| {
                panic!(
                    "{rel} has no expected class; add it to EXPECTED in \
                     powerio-tx/tests/classify_corpus.rs"
                )
            });
        let text = std::fs::read_to_string(root.join(rel)).expect("fixture is readable");
        let class = classify_json_text(&text);
        assert_eq!(class.family(), *family, "{rel} classified as {class:?}");
        let detected = match class {
            JsonClass::Case(powerio_tx::format::routing::Detection::Known(f)) => Some(f.name()),
            _ => None,
        };
        assert_eq!(detected, *format, "{rel} detected the wrong format");
        assert!(JSON_CLASSES.contains(&class.family()));
    }

    for (rel, _, _) in EXPECTED {
        assert!(
            found.iter().any(|f| f == rel),
            "{rel} is listed in EXPECTED but no longer exists in the corpus"
        );
    }
}

/// The classifier and the diagnostic vocabulary are crate root exports, so a
/// consumer reaches them without spelling the module tree. This compiles only
/// while those paths stay public.
#[test]
fn classifier_and_diagnostic_types_are_crate_root_exports() {
    let class = powerio_tx::classify_json_text(r#"{"schema":"pio-ir","version":2}"#);
    assert!(matches!(class, powerio_tx::JsonClass::Module));
    assert!(matches!(
        powerio_tx::classify_json_bytes(b"{\"schema\":\"pio-ir\",\"version\":2}",),
        powerio_tx::JsonClass::Module
    ));
    assert!(matches!(
        powerio_tx::classify_json_text("not json"),
        powerio_tx::JsonClass::Case(powerio_tx::Detection::Unknown)
    ));
    assert_eq!(powerio_tx::JSON_CLASSES.len(), 5);
    let severity = powerio_tx::DiagnosticSeverity::Warning;
    assert!(severity < powerio_tx::DiagnosticSeverity::Error);
    let code_of: fn(&powerio_tx::Diagnostic) -> &str = powerio_tx::Diagnostic::code;
    let _ = code_of;
}
