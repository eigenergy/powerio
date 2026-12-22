//! The book is the public capability table. Check every row against the
//! feature-complete facade linked into the command-line tool.
use std::collections::BTreeMap;

#[test]
fn book_matches_facade_format_catalog() {
    let mut expected = BTreeMap::new();
    for entry in powerio::grid_formats() {
        let key = entry.format.token;
        assert!(
            expected
                .insert(key, (entry.can_read, entry.format.can_emit))
                .is_none(),
            "{key}"
        );
    }
    for token in [
        "psse-con",
        "psse-sub",
        "psse-mon",
        "powerworld-pwd",
        "geo-json",
        "epanet-inp",
    ] {
        let info = powerio::resolve_format(token).unwrap();
        assert_eq!(info.token, token);
        assert!(expected.insert(token, (true, info.can_emit)).is_none());
    }
    let flag = |enabled| if enabled { "Yes" } else { "No" };
    for row in include_str!("../../docs/src/format-catalog.md")
        .lines()
        .filter(|line| line.starts_with("| `"))
    {
        let columns: Vec<_> = row.split('|').map(str::trim).collect();
        assert_eq!(columns.len(), 6, "{row}");
        let token = columns[1].trim_matches('`');
        let (read, write) = expected
            .remove(token)
            .unwrap_or_else(|| panic!("unknown or repeated row {token}"));
        assert_eq!(
            (columns[2], columns[3]),
            (flag(read), flag(write)),
            "{token}"
        );
        assert!(!columns[4].is_empty(), "{token} needs a profile or scope");
    }
    assert!(expected.is_empty(), "missing format rows {expected:?}");
}
