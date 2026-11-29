use super::*;

fn stanza(pairs: &[(&str, &str)]) -> HashMap<String, String> {
    pairs
        .iter()
        .map(|(k, v)| ((*k).to_string(), (*v).to_string()))
        .collect()
}

#[test]
fn renders_a_sorted_header_and_stanzas() {
    let entries = vec![stanza(&[
        ("SLOT", "0"),
        ("CPV", "a/b-1"),
        ("EAPI", "8"),
        ("_mtime_", "5"),
        ("repository", "gentoo"),
        ("USE", ""),
        ("SIZE", "9"),
    ])];
    let header = stanza(&[("ARCH", "amd64"), ("TIMESTAMP", "1"), ("PACKAGES", "9")]);
    let text = render_packages_index(&entries, &header, 42);
    assert_eq!(
        text,
        "ARCH: amd64\nPACKAGES: 1\nTIMESTAMP: 42\nVERSION: 0\n\n\
         CPV: a/b-1\nEAPI: 8\nSIZE: 9\nMTIME: 5\nREPO: gentoo\n\n"
    );
    assert_eq!(text, render_packages_index(&entries, &header, 42));
}

#[test]
fn the_rendered_index_reads_back() {
    let entries = vec![stanza(&[("CPV", "a/b-1"), ("SIZE", "9")])];
    let text = render_packages_index(&entries, &HashMap::new(), 7);
    let (head, back) = portage_repo::parse_packages_index(&text);
    assert_eq!(head.get("PACKAGES").map(String::as_str), Some("1"));
    assert_eq!(back.len(), 1);
    assert_eq!(back[0].get("CPV").map(String::as_str), Some("a/b-1"));
}

#[test]
fn same_stanzas_ignores_order_and_defaults() {
    let a = vec![
        stanza(&[("CPV", "a/b-1"), ("SLOT", "0"), ("MTIME", "5")]),
        stanza(&[("CPV", "a/c-1")]),
    ];
    let b = vec![
        stanza(&[("CPV", "a/c-1"), ("USE", "")]),
        stanza(&[("CPV", "a/b-1"), ("_mtime_", "5")]),
    ];
    assert!(same_stanzas(&a, &b));
    assert!(!same_stanzas(&a, &b[..1]));
}
