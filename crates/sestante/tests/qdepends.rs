//! `qdepends -R`: resolving dependency atoms to installed versions.
//!
//! Every expectation below was read off portage-utils 0.97.1, not invented:
//! the tag's `qdepends.c` (`dep_resolve_tree` before flattening, all modes
//! except `-S`) and `libq/dep.c` (`dep_resolve_tree`: latest installed match
//! wins, no match keeps the atom), plus direct probes of the 0.97.1 binary
//! on this host 2026-12-01. `-t` and `-U` stay stubs: the tree search and
//! the profile USE stack they need live behind backlog #858/#860.

use std::ffi::OsString;
use std::fs;
use std::path::{Path, PathBuf};

/// A scratch root under the target directory, removed first.
fn scratch(name: &str) -> PathBuf {
    let d = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("sestante-{name}"));
    let _ = fs::remove_dir_all(&d);
    fs::create_dir_all(&d).unwrap();
    d
}

/// One installed package under `root/var/db/pkg`; `extra` are more metadata files.
fn entry(root: &Path, cat: &str, pf: &str, slot: &str, extra: &[(&str, &str)]) {
    let d = root.join("var/db/pkg").join(cat).join(pf);
    fs::create_dir_all(&d).unwrap();
    for (f, v) in [
        ("SLOT", slot),
        ("repository", "gentoo"),
        ("EAPI", "8"),
        ("CONTENTS", ""),
    ]
    .into_iter()
    .chain(extra.iter().copied())
    {
        fs::write(d.join(f), format!("{v}\n")).unwrap();
    }
}

/// `sed` with dependency strings covering every resolution case, plus the
/// installed packages they resolve against (`attr` twice so the latest
/// wins); `flpsed` for the reverse queries. `virtual/libintl` and
/// `app-text/nonexistent` are deliberately not installed.
fn vdb(name: &str) -> PathBuf {
    let root = scratch(name);
    entry(
        &root,
        "sys-apps",
        "sed-4.10-r1",
        "0",
        &[
            ("DEPEND", "sys-apps/attr >=sys-libs/glibc-2.43"),
            (
                "RDEPEND",
                "nls? ( sys-apps/attr ) >=sys-libs/glibc-2.43 sys-apps/attr:0 \
                 sys-devel/gettext[static-libs] !app-text/nonexistent-9.9 virtual/libintl",
            ),
            ("PDEPEND", ""),
            ("BDEPEND", ""),
            ("IDEPEND", ""),
        ],
    );
    entry(&root, "sys-apps", "attr-2.6.0", "0", &[]);
    entry(&root, "sys-apps", "attr-2.6.1", "0", &[]);
    entry(&root, "sys-libs", "glibc-2.44-r1", "2.2", &[]);
    entry(&root, "sys-devel", "gettext-0.23", "0", &[]);
    entry(
        &root,
        "app-text",
        "flpsed-0.7.3",
        "0",
        &[("RDEPEND", "sys-apps/sed")],
    );
    root
}

fn sestante(args: &[&str]) -> (u8, String, String) {
    let argv: Vec<OsString> = std::iter::once("sestante")
        .chain(args.iter().copied())
        .map(Into::into)
        .collect();
    let (mut out, mut err) = (Vec::new(), Vec::new());
    let rc = sestante::run_with(&argv, &mut out, &mut err);
    (
        rc,
        String::from_utf8(out).unwrap(),
        String::from_utf8(err).unwrap(),
    )
}

fn on(root: &Path, args: &[&str]) -> (u8, String, String) {
    let r = root.to_str().unwrap();
    let mut v = vec![args[0], "--root", r];
    v.extend(&args[1..]);
    sestante(&v)
}

/// `-R` replaces each atom with the latest installed match and keeps
/// unresolvable atoms verbatim: portage-utils 0.97.1 `libq/dep.c`
/// `dep_resolve_tree` (match or keep), probed 2026-12-01
/// (`sys-apps/attr` picked 2.6.1 over installed 2.6.0;
/// `virtual/libintl` and `!app-text/nonexistent-9.9` stayed as written).
#[test]
fn resolve_replaces_atoms_with_installed_versions() {
    let root = vdb("qdepends-resolve");
    assert_eq!(
        on(&root, &["qdepends", "-R", "-r", "sed"]).1,
        "sys-apps/sed-4.10-r1: sys-apps/attr-2.6.1 sys-libs/glibc-2.44-r1 \
         sys-apps/attr-2.6.1:0::gentoo sys-devel/gettext-0.23 \
         !app-text/nonexistent-9.9 virtual/libintl\n"
    );
}

/// A stored slot (`sys-apps/attr:0`) resolves to the full
/// `cpv:slot::repo` form while a bare atom resolves to the bare cpv:
/// portage-utils 0.97.1 `libq/tree.c` completes the match atom only when
/// the query names a slot, probed 2026-12-01 (`:0` gained `:0::gentoo`,
/// bare atoms did not).
#[test]
fn resolve_adds_slot_repo_only_for_slotted_atoms() {
    let root = vdb("qdepends-resolve-slot");
    let out = on(&root, &["qdepends", "-R", "sys-apps/sed"]).1;
    assert!(out.contains(" sys-apps/attr-2.6.1:0::gentoo "), "{out}");
    assert!(out.contains(" sys-libs/glibc-2.44-r1 "), "{out}");
}

/// USE conditionals resolve like any other atom and USE deps neither match
/// nor print: host probe 2026-12-01 (`nls? ( sys-apps/attr )` resolved;
/// `app-alternatives/gpg[ssl(+)]` resolved to `app-alternatives/gpg-1-r3`,
/// flag dropped).
#[test]
fn resolve_ignores_use_deps() {
    let root = vdb("qdepends-resolve-use");
    let out = on(&root, &["qdepends", "-R", "-r", "sed"]).1;
    assert!(!out.contains('['), "{out}");
    assert!(out.contains("sys-devel/gettext-0.23"), "{out}");
}

/// `-R -v` resolves the atoms in place and keeps the groups:
/// 0.97.1 resolves the tree before printing in verbose mode too, probed
/// 2026-12-01 (`nls? ( ... )` kept, atoms inside replaced).
#[test]
fn resolve_in_verbose_keeps_groups() {
    let root = vdb("qdepends-resolve-verbose");
    assert_eq!(
        on(&root, &["qdepends", "-R", "-v", "-r", "sed"]).1,
        "sys-apps/sed-4.10-r1:\n\
         RDEPEND=\"\n\
         \x20   nls? (\n\
         \x20       sys-apps/attr-2.6.1\n\
         \x20   )\n\
         \x20   sys-libs/glibc-2.44-r1\n\
         \x20   sys-apps/attr-2.6.1:0::gentoo\n\
         \x20   sys-devel/gettext-0.23\n\
         \x20   !app-text/nonexistent-9.9\n\
         \x20   virtual/libintl\n\
         \"\n"
    );
}

/// Reverse `-R` shows the resolved hits (and, without `-q`, every resolved
/// atom): 0.97.1 resolves before flattening in reverse mode as well,
/// probed 2026-12-01.
#[test]
fn reverse_resolve_shows_resolved_hits() {
    let root = vdb("qdepends-resolve-reverse");
    assert_eq!(
        on(&root, &["qdepends", "-Q", "-R", "sed"]).1,
        "app-text/flpsed-0.7.3: sys-apps/sed-4.10-r1\n"
    );
    assert_eq!(
        on(&root, &["qdepends", "-Qq", "-R", "sed"]).1,
        "app-text/flpsed-0.7.3: sys-apps/sed-4.10-r1\n"
    );
    assert_eq!(
        on(&root, &["qdepends", "-Qqq", "-R", "sed"]).1,
        "app-text/flpsed-0.7.3\n"
    );
}

/// `-R` with `--json` resolves the dependency arrays the same way: this
/// output shape is sestante's own (the original has no `--json`), so the
/// only contract is consistency with the text listing.
#[test]
fn resolve_json_lists_versions() {
    let root = vdb("qdepends-resolve-json");
    assert_eq!(
        on(&root, &["qdepends", "--json", "-R", "-r", "sed"]).1,
        "{\"cpv\":\"sys-apps/sed-4.10-r1\",\"deps\":{\"RDEPEND\":\
         [\"sys-apps/attr-2.6.1\",\"sys-libs/glibc-2.44-r1\",\
         \"sys-apps/attr-2.6.1:0::gentoo\",\"sys-devel/gettext-0.23\",\
         \"!app-text/nonexistent-9.9\",\"virtual/libintl\"]}}\n"
    );
}

/// `-R -S` leaves the pretty-printed strings alone: 0.97.1 resolves in the
/// search callback only, and `-S` never searches; probed 2026-12-01
/// (exit 0, tree printed unresolved).
#[test]
fn pretty_ignores_resolve() {
    let root = vdb("qdepends-resolve-pretty");
    let (rc, out, _) = on(&root, &["qdepends", "-R", "-S", "a/b || ( c/d )"]);
    assert_eq!(rc, 0);
    assert_eq!(
        out,
        "DEPEND=\"\n    a/b\n    || (\n        c/d\n    )\n\"\n"
    );
}

/// `-t` needs the ebuild tree and `-U` the profile USE stack
/// (`initialize_portage_env` in 0.97.1 `main.c`: make.globals, stacked
/// profiles, make.conf, then `$USE`), neither of which sestante reads yet
/// (backlog #858/#860), so both stay unimplemented.
#[test]
fn tree_and_use_stay_unimplemented() {
    let root = vdb("qdepends-later");
    assert_eq!(on(&root, &["qdepends", "-t", "sed"]).0, 2);
    assert_eq!(
        on(&root, &["qdepends", "-t", "sed"]).2,
        "qdepends: -t needs the repository tree and is not implemented yet\n"
    );
    assert_eq!(on(&root, &["qdepends", "-U", "-r", "sed"]).0, 2);
    assert_eq!(on(&root, &["qdepends", "--use", "-r", "sed"]).0, 2);
}

/// A keyword may be a prefix of a canonical name, and `BUILDID` is one of
/// them (portage-utils 0.97.1 `libq/atom.c:1116-1218`, capture
/// `LLM/evidence/09.889/t19-capture.txt`). The label is a bare cpv, so
/// `SLOT` stays unset.
#[test]
fn format_resolves_keyword_prefixes() {
    let root = vdb("qdepends-format-prefix");
    assert_eq!(
        on(
            &root,
            &["qdepends", "-F", "%{CA}/%{PN}|%{SL}|%{BUIL}", "flpsed"]
        ),
        (
            0,
            "app-text/flpsed|<unset>|0: sys-apps/sed\n".to_string(),
            String::new()
        )
    );
}

/// Malformed `-F` formats print inline and still exit 0, as portage-utils
/// 0.97.1 `libq/atom.c` `atom_format_r` does (host probes 2026-12-03): an
/// unknown variable is `<BAD:NOPE>` under either bracket, a lone `%`
/// disappears. Two deliberate differences, because the original repeats
/// part of the literal before a lone `%` and eats one keyword letter after
/// an unterminated opener (host `abc%` prints `abcbcc`, `%{PN` prints `N`):
/// a trailing `%` is dropped once and the keyword text stays visible.
#[test]
fn format_edges_print_inline() {
    let root = vdb("qdepends-format-edge");
    let line = |name: &str| (0, format!("{name}: sys-apps/sed\n"), String::new());
    assert_eq!(
        on(&root, &["qdepends", "-F", "%{NOPE}", "flpsed"]),
        line("<BAD:NOPE>")
    );
    assert_eq!(
        on(&root, &["qdepends", "-F", "%[NOPE]", "flpsed"]),
        line("<BAD:NOPE>")
    );
    assert_eq!(on(&root, &["qdepends", "-F", "a%b", "flpsed"]), line("ab"));
    assert_eq!(
        on(&root, &["qdepends", "-F", "abc%", "flpsed"]),
        line("abc")
    );
    assert_eq!(on(&root, &["qdepends", "-F", "%{PN", "flpsed"]), line("PN"));
}
