//! The settled 1.0 crate graph, asserted from `cargo metadata` so a manifest
//! edit that reverses an edge or couples the sibling model crates fails here
//! rather than in review.
//!
use std::collections::{BTreeMap, BTreeSet};

fn packages() -> &'static [serde_json::Value] {
    static METADATA: std::sync::OnceLock<serde_json::Value> = std::sync::OnceLock::new();
    let metadata = METADATA.get_or_init(|| {
        let cargo = std::env::var_os("CARGO").expect("cargo sets CARGO for test runs");
        let output = std::process::Command::new(cargo)
            .args(["metadata", "--no-deps", "--format-version", "1"])
            .current_dir(env!("CARGO_MANIFEST_DIR"))
            .output()
            .expect("cargo metadata runs");
        assert!(
            output.status.success(),
            "cargo metadata failed: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        let metadata: serde_json::Value =
            serde_json::from_slice(&output.stdout).expect("cargo metadata emits JSON");
        metadata
    });
    metadata["packages"].as_array().expect("packages array")
}

/// Normal-dependency names per workspace crate, from `cargo metadata`.
/// Dev-dependencies are excluded: a dev edge (a test or bench convenience)
/// does not couple the published crates.
fn normal_dependencies() -> BTreeMap<String, BTreeSet<String>> {
    let mut graph = BTreeMap::new();
    for package in packages() {
        let name = package["name"].as_str().expect("package name").to_owned();
        let deps = package["dependencies"]
            .as_array()
            .expect("dependencies array")
            .iter()
            .filter(|dep| dep["kind"].is_null()) // normal deps only
            .map(|dep| dep["name"].as_str().expect("dependency name").to_owned())
            .collect();
        graph.insert(name, deps);
    }
    graph
}

fn workspace_deps_of<'g>(
    graph: &'g BTreeMap<String, BTreeSet<String>>,
    name: &str,
) -> BTreeSet<&'g str> {
    graph[name]
        .iter()
        .filter(|dep| graph.contains_key(*dep))
        .map(String::as_str)
        .collect()
}

#[test]
fn the_dependency_graph_matches_the_settled_layout() {
    let graph = normal_dependencies();

    // The foundation depends on no workspace crate.
    assert_eq!(workspace_deps_of(&graph, "powerio-core"), BTreeSet::new());

    // Archive transport shares core infrastructure without electrical models.
    assert_eq!(
        workspace_deps_of(&graph, "powerio-archive"),
        BTreeSet::from(["powerio-core"])
    );

    // Integration composes both model crates above the foundation.
    assert_eq!(
        workspace_deps_of(&graph, "powerio-tnd"),
        BTreeSet::from([
            "powerio-core",
            "powerio-tx",
            "powerio-dist",
            "powerio-archive"
        ])
    );

    // The two model crates are independent siblings over the foundation.
    assert_eq!(
        workspace_deps_of(&graph, "powerio-tx"),
        BTreeSet::from(["powerio-core", "powerio-archive"])
    );
    assert_eq!(
        workspace_deps_of(&graph, "powerio-dist"),
        BTreeSet::from(["powerio-core"])
    );

    // Problem data reads both models and stays matrix free.
    assert_eq!(
        workspace_deps_of(&graph, "powerio-prob"),
        BTreeSet::from(["powerio-core", "powerio-tx", "powerio-dist"])
    );

    // Topology-only generation stays in a small sibling crate over powerio-tx.
    assert_eq!(
        workspace_deps_of(&graph, "powerio-synth"),
        BTreeSet::from(["powerio-tx"])
    );

    // Matrix construction sits above the models, problem data, and generators.
    assert_eq!(
        workspace_deps_of(&graph, "powerio-matrix"),
        BTreeSet::from([
            "powerio-core",
            "powerio-tx",
            "powerio-dist",
            "powerio-prob",
            "powerio-synth",
        ])
    );

    // The facade pulls the component crates; matrix functionality is its
    // optional feature and must stay optional so `cargo add powerio` does not
    // drag the sparse dependencies unconditionally.
    let facade = &graph["powerio"];
    for required in ["powerio-core", "powerio-tx", "powerio-dist"] {
        assert!(facade.contains(required), "facade misses {required}");
    }
    assert!(
        facade.contains("powerio-matrix"),
        "facade lost its optional matrix dependency"
    );
}

/// The normal dependency `dependency` of workspace `package`, from `cargo
/// metadata`, so a test can read its `optional` flag.
fn normal_dependency(package: &str, dependency: &str) -> &'static serde_json::Value {
    packages()
        .iter()
        .find(|entry| entry["name"] == package)
        .unwrap_or_else(|| panic!("{package} is a workspace package"))["dependencies"]
        .as_array()
        .expect("dependencies")
        .iter()
        .find(|dep| dep["name"] == dependency && dep["kind"].is_null())
        .unwrap_or_else(|| panic!("{package} names {dependency}"))
}

#[test]
fn the_facade_matrix_dependency_is_optional() {
    let matrix_dep = normal_dependency("powerio", "powerio-matrix");
    assert_eq!(matrix_dep["optional"], true, "matrix must be feature gated");
}

/// Integration is available without enabling SQLite adapters.
#[test]
fn sincal_storage_dependencies_are_optional() {
    for dependency in ["powerio-archive", "rusqlite", "zip", "sha2"] {
        assert_eq!(
            normal_dependency("powerio-tnd", dependency)["optional"],
            true
        );
    }
    assert_eq!(
        normal_dependency("powerio", "powerio-tnd")["optional"],
        false
    );
    assert_eq!(
        normal_dependency("powerio", "powerio-tnd")["uses_default_features"],
        false
    );
}

/// The book shows every workspace member and direct normal dependency.
/// Keep its display check independent of the architectural assertions.
#[test]
fn book_matches_workspace_dependencies() {
    use std::fmt::Write as _;
    let graph = normal_dependencies();
    let mut table = String::from(
        "| Crate | Required dependencies | Optional dependencies |\n| --- | --- | --- |\n",
    );
    let cell = |names: Vec<String>| {
        if names.is_empty() {
            String::from("—")
        } else {
            names.join(", ")
        }
    };
    for name in graph.keys() {
        let (mut required, mut optional) = (Vec::new(), Vec::new());
        for dep in workspace_deps_of(&graph, name) {
            let column = if normal_dependency(name, dep)["optional"].as_bool().unwrap() {
                &mut optional
            } else {
                &mut required
            };
            column.push(format!("`{dep}`"));
        }
        writeln!(
            table,
            "| `{name}` | {} | {} |",
            cell(required),
            cell(optional)
        )
        .unwrap();
    }

    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../docs/src/crate-graph.md");
    let book = std::fs::read_to_string(&path).unwrap();
    let (before, rest) = book.split_once("<!-- crate-graph:start -->").unwrap();
    let (current, after) = rest.split_once("<!-- crate-graph:end -->").unwrap();
    let mut generated = format!("\n\n{table}\n");
    if rest.starts_with("\r\n") {
        generated = generated.replace('\n', "\r\n");
    }
    if std::env::var("POWERIO_UPDATE_CRATE_GRAPH").as_deref() == Ok("1") {
        let book =
            format!("{before}<!-- crate-graph:start -->{generated}<!-- crate-graph:end -->{after}");
        std::fs::write(path, book).unwrap();
    } else {
        assert_eq!(
            current, generated,
            "regenerate with POWERIO_UPDATE_CRATE_GRAPH=1 cargo test -p powerio --test crate_graph"
        );
    }
}
