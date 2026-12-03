//! `equery list`, `hasuse` and `has` over a hand-written VDB.

mod support;

use support::{entry, on, scratch};

fn vdb(name: &str) -> std::path::PathBuf {
    let r = scratch(name);
    entry(
        &r,
        "sys-apps",
        "sed-4.10-r1",
        "0",
        "",
        &[
            ("IUSE", "+nls acl -static\n"),
            ("USE", "nls\n"),
            ("LICENSE", "GPL-3+\n"),
            ("CFLAGS", "-O2 -pipe\n"),
        ],
    );
    entry(
        &r,
        "app-text",
        "flpsed-0.7.3",
        "0",
        "",
        &[("IUSE", "nls\n"), ("LICENSE", "GPL-2\n")],
    );
    entry(
        &r,
        "dev-lang",
        "python-3.12.1",
        "3.12/3.12",
        "",
        &[("IUSE", "ssl\n")],
    );
    entry(
        &r,
        "dev-lang",
        "python-3.11.9",
        "3.11/3.11",
        "",
        &[("IUSE", "ssl\n")],
    );
    r
}

#[test]
fn list_shows_installed_rows_sorted() {
    let r = vdb("eq-list-rows");
    let (rc, out, _) = on(&r, &["equery", "-N", "list", "sed"]);
    assert_eq!(
        (rc, out.as_str()),
        (
            0,
            " * Searching for sed ...\n[I--] [  ] sys-apps/sed-4.10-r1:0\n"
        )
    );
    let (_, out, _) = on(&r, &["equery", "-N", "list", "dev-lang/*"]);
    assert_eq!(
        out,
        " * Searching for * in dev-lang ...\n[I--] [  ] dev-lang/python-3.11.9:3.11/3.11\n[I--] [  ] dev-lang/python-3.12.1:3.12/3.12\n"
    );
}

#[test]
fn list_quiet_duplicates_and_no_match() {
    let r = vdb("eq-list-dup");
    let (rc, out, _) = on(&r, &["equery", "-q", "list", "-d", "*"]);
    assert_eq!(
        (rc, out.as_str()),
        (0, "dev-lang/python-3.11.9\ndev-lang/python-3.12.1\n")
    );
    let (rc, out, err) = on(&r, &["equery", "-N", "list", "nosuch"]);
    assert_eq!(rc, 1);
    assert!(
        out.contains("Searching for nosuch")
            && err.contains("No installed packages matching 'nosuch'")
    );
    // A bare name is exact, not a substring.
    let (rc, _, _) = on(&r, &["equery", "-q", "list", "sed"]);
    assert_eq!(rc, 0);
    let (rc, _, _) = on(&r, &["equery", "-q", "list", "se"]);
    assert_eq!(rc, 1);
}

#[test]
fn list_template_and_json() {
    let r = vdb("eq-list-fmt");
    let (_, out, _) = on(
        &r,
        &[
            "equery",
            "-q",
            "list",
            "-F",
            "$location|$mask|$cp|$name|$version|$revision|$fullversion|$slot|$repo|$keywords|$x",
            "sed",
        ],
    );
    assert_eq!(
        out,
        "I--|  |sys-apps/sed|sed|4.10|r1|4.10-r1|0|gentoo||$x\n"
    );
    let (_, out, _) = on(&r, &["equery", "--json", "-q", "list", "flpsed"]);
    assert!(
        out.contains("\"cpv\":\"app-text/flpsed-0.7.3\"") && out.contains("\"location\":\"I--\""),
        "{out}"
    );
}

#[test]
fn list_refuses_binpkg_check() {
    let r = vdb("eq-list-later");
    let (rc, _, err) = on(&r, &["equery", "list", "-b", "sed"]);
    assert_eq!(rc, 2);
    assert!(err.contains("not implemented yet"), "{err}");
    let (rc, _, err) = on(&r, &["equery", "list", "-z", "sed"]);
    assert_eq!(rc, 2);
    assert!(err.contains("not an option"));
    assert_eq!(on(&r, &["equery", "list"]).0, 2);
}

#[test]
fn hasuse_finds_flags_without_their_markers() {
    let r = vdb("eq-hasuse");
    let (rc, out, _) = on(&r, &["equery", "-N", "hasuse", "nls"]);
    assert_eq!(rc, 0);
    assert_eq!(
        out,
        " * Searching for USE flag nls ... \n[I--] [  ] app-text/flpsed-0.7.3:0\n[I--] [  ] sys-apps/sed-4.10-r1:0\n"
    );
    let (_, out, _) = on(&r, &["equery", "-q", "hasuse", "static", "ssl"]);
    assert_eq!(
        out,
        "sys-apps/sed-4.10-r1\ndev-lang/python-3.11.9\ndev-lang/python-3.12.1\n"
    );
    assert_eq!(on(&r, &["equery", "-q", "hasuse", "nosuch"]).0, 1);
    assert_eq!(on(&r, &["equery", "hasuse", "-p", "nls"]).0, 2);
    assert_eq!(on(&r, &["equery", "hasuse"]).0, 2);
}

#[test]
fn has_matches_a_word_of_a_recorded_variable() {
    let r = vdb("eq-has");
    let (rc, out, _) = on(&r, &["equery", "-q", "has", "LICENSE", "GPL-3+"]);
    assert_eq!((rc, out.as_str()), (0, "sys-apps/sed-4.10-r1\n"));
    // IUSE and CFLAGS words are compared without a leading + or -.
    assert_eq!(
        on(&r, &["equery", "-q", "has", "IUSE", "static"]).1,
        "sys-apps/sed-4.10-r1\n"
    );
    assert_eq!(
        on(&r, &["equery", "-q", "has", "CFLAGS", "O2"]).1,
        "sys-apps/sed-4.10-r1\n"
    );
    assert_eq!(on(&r, &["equery", "-q", "has", "USE", "nosuch"]).0, 1);
    let (_, out, _) = on(
        &r,
        &["equery", "-N", "has", "USE", "nls", "--package", "sed"],
    );
    assert_eq!(
        out,
        " * Searching for USE nls ... \n[I--] [  ] sys-apps/sed-4.10-r1:0\n"
    );
}

#[test]
fn has_package_prints_the_value_and_checks_arguments() {
    let r = vdb("eq-has-pkg");
    assert_eq!(
        on(&r, &["equery", "has", "--package", "sed", "LICENSE"]).1,
        "GPL-3+\n"
    );
    let (rc, _, err) = on(&r, &["equery", "has", "--package", "python", "IUSE"]);
    assert_eq!(rc, 2);
    assert!(err.contains("ambiguous"), "{err}");
    let (rc, _, err) = on(&r, &["equery", "has", "LICENSE"]);
    assert_eq!(rc, 2);
    assert!(err.contains("--package"));
    assert_eq!(on(&r, &["equery", "has", "-o", "USE", "nls"]).0, 2);
}

#[test]
fn json_mode_has_no_headings_or_blank_lines() {
    // `--json` is sestante's own mode: gentoolkit 0.8.2 `has.py:148-149` and
    // `hasuse.py:133-135` have no `--json`. One object per result line is
    // `crates/sestante/src/common.rs:8-13`; headings and blank separators are
    // text-only layout.
    let r = vdb("eq-json-pure");
    let (rc, out, _) = on(&r, &["equery", "-N", "--json", "list", "dev-lang/*"]);
    assert_eq!(rc, 0);
    let lines: Vec<&str> = out.lines().collect();
    assert_eq!(lines.len(), 2, "{out}");
    assert!(lines.iter().all(|l| l.starts_with('{')), "{out}");
    // Several flags keep their blank separator in text mode only.
    let (_, out, _) = on(&r, &["equery", "-N", "--json", "hasuse", "nls", "ssl"]);
    assert_eq!(out.lines().count(), 4, "{out}");
    assert!(out.lines().all(|l| l.starts_with('{')), "{out}");
    let (_, out, _) = on(&r, &["equery", "-N", "--json", "has", "LICENSE", "GPL-3+"]);
    assert_eq!(
        out,
        "{\"location\":\"I--\",\"mask\":\"  \",\"cpv\":\"sys-apps/sed-4.10-r1\",\"slot\":\"0\",\"repo\":\"gentoo\"}\n"
    );
}

#[test]
fn has_package_json_is_one_object() {
    // `--json` is sestante's own mode (gentoolkit 0.8.2 `has.py:148-149` has
    // no `--json`); `{"var","value"}` is the owner's Option A choice.
    let r = vdb("eq-has-pkg-json");
    let (rc, out, _) = on(
        &r,
        &["equery", "--json", "has", "--package", "sed", "LICENSE"],
    );
    assert_eq!(rc, 0);
    assert_eq!(out, "{\"var\":\"LICENSE\",\"value\":\"GPL-3+\"}\n");
    // The value is the same collapsed-whitespace string as the text form.
    let (_, text, _) = on(&r, &["equery", "has", "--package", "sed", "CFLAGS"]);
    let (_, json, _) = on(
        &r,
        &["equery", "--json", "has", "--package", "sed", "CFLAGS"],
    );
    assert_eq!(
        json,
        format!("{{\"var\":\"CFLAGS\",\"value\":\"{}\"}}\n", text.trim())
    );
}

#[test]
fn has_and_hasuse_accept_the_legacy_installed_flag() {
    // Behaviour source: gentoolkit 0.8.2, equery/has.py:148 and
    // hasuse.py:133-135: -i/--installed stay in the opts but do nothing.
    let r = vdb("eq-legacy-installed");
    let (rc, out, _) = on(&r, &["equery", "-q", "has", "-i", "LICENSE", "GPL-3+"]);
    assert_eq!((rc, out.as_str()), (0, "sys-apps/sed-4.10-r1\n"));
    let (rc, out, _) = on(
        &r,
        &["equery", "-q", "has", "--installed", "LICENSE", "GPL-3+"],
    );
    assert_eq!((rc, out.as_str()), (0, "sys-apps/sed-4.10-r1\n"));
    let (rc, out, _) = on(&r, &["equery", "-N", "hasuse", "--installed", "nls"]);
    assert_eq!(rc, 0);
    assert!(out.contains("sys-apps/sed-4.10-r1"), "{out}");
}
