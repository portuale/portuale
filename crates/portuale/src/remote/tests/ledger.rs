use super::*;

/// Keep the newest fifty appended lines, dropping the oldest first.
///
/// Portage has no remote ledger; the rotation size is a portuale decision
/// (`docs/remote-merge.md` §8), not a Portage behaviour.
#[test]
fn ledger_append_keeps_the_last_fifty_lines() {
    let dir = TempDir::new("portuale-remote-ledger");
    let path = dir.join("ledger");
    for n in 0..60 {
        ledger_append(&path, &format!("line{n}")).unwrap();
    }
    let kept: Vec<String> = std::fs::read_to_string(&path)
        .unwrap()
        .lines()
        .map(String::from)
        .collect();
    assert_eq!(kept.len(), 50);
    assert_eq!(kept[0], "line10");
    assert_eq!(kept[49], "line59");
    let _ = std::fs::remove_dir_all(&dir);
}

/// A file below the limit is never trimmed: appending the eleventh line to a
/// ten-line file keeps all eleven, in order.
///
/// Portage has no remote ledger; the rotation size is a portuale decision
/// (`docs/remote-merge.md` §8), not a Portage behaviour.
#[test]
fn ledger_append_trims_an_existing_ten_line_file_only_when_over_fifty() {
    let dir = TempDir::new("portuale-remote-ledger-short");
    let path = dir.join("ledger");
    let existing: String = (0..10).map(|n| format!("line{n}\n")).collect();
    std::fs::write(&path, &existing).unwrap();
    ledger_append(&path, "line10").unwrap();
    let kept: Vec<String> = std::fs::read_to_string(&path)
        .unwrap()
        .lines()
        .map(String::from)
        .collect();
    let expected: Vec<String> = (0..11).map(|n| format!("line{n}")).collect();
    assert_eq!(kept, expected, "a ten-line file must not be trimmed");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn newest_ledger_line_reads_the_last_non_empty_line() {
    assert_eq!(newest_ledger_line(""), None);
    assert_eq!(newest_ledger_line("\n\n"), None);
    assert_eq!(
        newest_ledger_line("10 old 0 pkg\n20 new 1 pkg\n"),
        Some("20 new 1 pkg".to_string())
    );
    assert_eq!(newest_ledger_line("a\nb\n\n"), Some("b".to_string()));
}

#[test]
fn ledger_lines_match_requires_byte_identical_newest_lines() {
    let line = "1700000000 testrepo abc123 dev-libs/x-1.0";
    assert!(ledger_lines_match(None, None));
    assert!(ledger_lines_match(Some(line), Some(line)));
    assert!(!ledger_lines_match(
        Some(line),
        Some("1700000001 testrepo def dev-libs/y-2.0")
    ));
    assert!(!ledger_lines_match(None, Some(line)));
    assert!(!ledger_lines_match(Some(line), None));
}
