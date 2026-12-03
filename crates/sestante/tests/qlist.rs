//! `qlist -U -c -m -F`: the flags backlog #879 left as "not implemented yet".
//!
//! Every expectation below was read off portage-utils 0.97.1 on this host
//! (`qlist --help`, `man qlist`, direct probes 2026-12-01), not invented.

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

/// One installed package under `root/var/db/pkg`.
fn entry(root: &Path, cat: &str, pf: &str, slot: &str, contents: &str) {
    let d = root.join("var/db/pkg").join(cat).join(pf);
    fs::create_dir_all(&d).unwrap();
    for (f, v) in [
        ("SLOT", slot),
        ("repository", "gentoo"),
        ("EAPI", "8"),
        ("CONTENTS", contents),
    ] {
        fs::write(d.join(f), format!("{v}\n")).unwrap();
    }
}

/// Writes one more metadata file into an installed entry.
fn extra(root: &Path, cat: &str, pf: &str, name: &str, text: &str) {
    fs::write(root.join("var/db/pkg").join(cat).join(pf).join(name), text).unwrap();
}

fn vdb(name: &str) -> PathBuf {
    let root = scratch(name);
    entry(
        &root,
        "sys-apps",
        "sed-4.10-r1",
        "0",
        "obj /bin/sed d41d8cd98f00b204e9800998ecf8427e 1\n\
         sym /bin/gsed -> sed 1\ndir /bin\n",
    );
    extra(
        &root,
        "sys-apps",
        "sed-4.10-r1",
        "USE",
        "abi_x86_64 acl amd64 elibc_glibc kernel_linux nls xattr\n",
    );
    extra(
        &root,
        "sys-apps",
        "sed-4.10-r1",
        "IUSE",
        "acl nls selinux static test-full verify-sig xattr\n",
    );
    entry(&root, "dev-lang", "python-3.12.1", "3.12/3.12", "");
    extra(
        &root,
        "dev-lang",
        "python-3.12.1",
        "USE",
        "amd64 sqlite ncurses\n",
    );
    extra(
        &root,
        "dev-lang",
        "python-3.12.1",
        "IUSE",
        "ncurses +sqlite -ssl build\n",
    );
    entry(&root, "acct-group", "clock-0", "0", "");
    root
}

fn on(root: &Path, args: &[&str]) -> (u8, String, String) {
    let r = root.to_str().unwrap();
    let mut v = vec!["sestante", args[0], "--root", r];
    v.extend(&args[1..]);
    let argv: Vec<OsString> = v.into_iter().map(Into::into).collect();
    let (mut out, mut err) = (Vec::new(), Vec::new());
    let rc = sestante::run_with(&argv, &mut out, &mut err);
    (
        rc,
        String::from_utf8(out).unwrap(),
        String::from_utf8(err).unwrap(),
    )
}

/// `-U` implies `-I` and appends the enabled USE flags sorted by name:
/// portage-utils 0.97.1, `man qlist` ("List USE-flags enabled when the
/// package was installed. This flag implies -I"); host probes 2026-12-01:
/// `qlist -I -U -e sys-apps/sed` prints `sys-apps/sed acl nls xattr`, and
/// `qlist -I -U -e dev-lang/python` prints the flags alphabetically even
/// though its `IUSE` lists `llvm_slot_19` near the end.
#[test]
fn umap_implies_installed_and_lists_enabled_use_in_iuse_order() {
    let root = vdb("qlist-umap");
    assert_eq!(
        on(&root, &["qlist", "-U", "-e", "sys-apps/sed"]).1,
        "sys-apps/sed acl nls xattr\n"
    );
}

/// `-U -v` also shows the disabled flags with a `-` prefix, sorted with the
/// rest: portage-utils 0.97.1, `man qlist` ("Shows disabled USE-flags when
/// used with -U"); host probe: `qlist -I -U -v -e sys-apps/sed` prints
/// `sys-apps/sed-4.10-r1 acl nls -selinux -static -test-full -verify-sig xattr`.
#[test]
fn umap_verbose_marks_disabled_use_with_a_dash() {
    let root = vdb("qlist-umap-v");
    assert_eq!(
        on(&root, &["qlist", "-U", "-v", "-e", "sed"]).1,
        "sys-apps/sed-4.10-r1 acl nls -selinux -static -test-full -verify-sig xattr\n"
    );
}

/// The flags come out sorted, not in `IUSE` order: portage-utils 0.97.1;
/// host probe with an unsorted `IUSE` (`ncurses +sqlite -ssl build`, `USE`
/// holding `sqlite ncurses`): `qlist -I -U` prints `ncurses sqlite` and
/// `-U -v` prints `-build ncurses sqlite -ssl`.
#[test]
fn umap_sorts_flags_alphabetically() {
    let root = vdb("qlist-umap-sort");
    assert_eq!(
        on(&root, &["qlist", "-I", "-U", "-e", "python"]).1,
        "dev-lang/python ncurses sqlite\n"
    );
    assert_eq!(
        on(&root, &["qlist", "-I", "-U", "-v", "-e", "python"]).1,
        "dev-lang/python-3.12.1 -build ncurses sqlite -ssl\n"
    );
}

/// Without `IUSE` (or with no enabled flag) `-U` prints the bare name:
/// portage-utils 0.97.1; host probe: `qlist -I -U -e acct-group/adm`
/// prints `acct-group/adm` (its `USE` holds only implicit flags).
#[test]
fn umap_without_iuse_prints_the_bare_name() {
    let root = vdb("qlist-umap-bare");
    assert_eq!(
        on(&root, &["qlist", "-I", "-U", "-e", "acct-group/clock"]).1,
        "acct-group/clock\n"
    );
}

/// Slot and USE combine after the name: portage-utils 0.97.1; host probe:
/// `qlist -I -S -U -e sys-apps/sed` prints `sys-apps/sed:0 acl nls xattr`.
#[test]
fn slot_and_use_combine_after_the_name() {
    let root = vdb("qlist-slot-use");
    assert_eq!(
        on(&root, &["qlist", "-I", "-S", "-U", "-e", "sed"]).1,
        "sys-apps/sed:0 acl nls xattr\n"
    );
}

/// `-R` implies `-I`: portage-utils 0.97.1, `man qlist` ("This flag implies
/// -I"); host probe: `qlist -R -e sys-apps/sed` prints
/// `sys-apps/sed::gentoo` without any `-I`.
#[test]
fn repo_implies_installed() {
    let root = vdb("qlist-repo-implies");
    assert_eq!(
        on(&root, &["qlist", "-R", "-e", "sed"]).1,
        "sys-apps/sed::gentoo\n"
    );
}

/// `-c` prints space-separated columns and leaves the file listing alone:
/// portage-utils 0.97.1; host probes: `qlist -I -c -e sys-apps/sed` prints
/// `sys-apps sed ` (trailing space), `-c -S` adds `0 `, `-c -R` adds
/// `gentoo `, `-c -U` appends ` acl nls xattr` (leading space, no trailing
/// one), `-c -v` merges the version into the name column.
#[test]
fn columns_print_space_separated_fields() {
    let root = vdb("qlist-columns");
    assert_eq!(
        on(&root, &["qlist", "-I", "-c", "-e", "sed"]).1,
        "sys-apps sed \n"
    );
    assert_eq!(
        on(&root, &["qlist", "-I", "-c", "-S", "-e", "sed"]).1,
        "sys-apps sed 0 \n"
    );
    assert_eq!(
        on(&root, &["qlist", "-I", "-c", "-R", "-e", "sed"]).1,
        "sys-apps sed gentoo \n"
    );
    assert_eq!(
        on(&root, &["qlist", "-I", "-c", "-U", "-e", "sed"]).1,
        "sys-apps sed  acl nls xattr\n"
    );
    assert_eq!(
        on(&root, &["qlist", "-I", "-c", "-v", "-e", "sed"]).1,
        "sys-apps sed-4.10-r1 \n"
    );
    assert_eq!(
        on(
            &root,
            &["qlist", "-I", "-c", "-v", "-S", "-R", "-U", "-e", "sed"]
        )
        .1,
        "sys-apps sed-4.10-r1 0 gentoo  acl nls -selinux -static -test-full -verify-sig xattr\n"
    );
}

/// A doubled `-S` prints slot and subslot as two columns; without a `/` the
/// subslot repeats the slot: portage-utils 0.97.1; host probes:
/// `qlist -I -c -SS -e app-arch/brotli` (SLOT `0/1`) prints
/// `app-arch brotli 0 1 `, while dev-lang/python (SLOT `3.14`) prints
/// `dev-lang python 3.14 3.14 `.
#[test]
fn columns_print_slot_and_subslot_as_two_fields() {
    let root = vdb("qlist-columns-slot");
    assert_eq!(
        on(&root, &["qlist", "-I", "-c", "-S", "-e", "python"]).1,
        "dev-lang python 3.12 \n"
    );
    assert_eq!(
        on(&root, &["qlist", "-I", "-c", "-SS", "-e", "python"]).1,
        "dev-lang python 3.12 3.12 \n"
    );
}

/// `-c` without `-I` still lists files: portage-utils 0.97.1; host probe:
/// `qlist -c -e sys-apps/sed` lists the package contents, it does not imply
/// `-I` (only `-R` and `-U` do, per `man qlist`).
#[test]
fn columns_do_not_touch_the_file_listing() {
    let root = vdb("qlist-columns-files");
    assert_eq!(
        on(&root, &["qlist", "-c", "-e", "sed"]).1,
        "/bin/sed\n/bin/gsed\n"
    );
}

/// `-m` is accepted and changes nothing without the tree: portage-utils
/// 0.97.1, `man qlist` ("In particular useful in combination with -Itv");
/// host probe: `qlist -I -m` and `qlist -I` both list 2181 packages.
#[test]
fn masks_are_accepted_and_change_nothing_without_the_tree() {
    let root = vdb("qlist-masks");
    let plain = on(&root, &["qlist", "-I"]);
    let masked = on(&root, &["qlist", "-I", "-m"]);
    assert_eq!(plain.0, 0);
    assert_eq!(masked.1, plain.1);
}

/// `-F` expands `%{...}` per package: portage-utils 0.97.1; host probes:
/// `%{CATEGORY}/%{PN}-%{PVR}:%{SLOT}::%{REPO}` prints
/// `sys-apps/sed-4.10-r1:0::gentoo`; `%{PR}` defaults to `r0` and `%{PVR}`
/// to `%{PV}` when the version has no revision (acct-group/clock-0 prints
/// `0|r0|0|clock-0|clock-0|0|0`).
#[test]
fn format_expands_the_documented_variables() {
    let root = vdb("qlist-format");
    assert_eq!(
        on(
            &root,
            &[
                "qlist",
                "-I",
                "-F",
                "%{CATEGORY}/%{PN}-%{PVR}:%{SLOT}::%{REPO}",
                "-e",
                "sed"
            ]
        )
        .1,
        "sys-apps/sed-4.10-r1:0::gentoo\n"
    );
    assert_eq!(
        on(
            &root,
            &[
                "qlist",
                "-I",
                "-F",
                "%{P}|%{PR}|%{PV}|%{PF}|%{SUBSLOT}",
                "-e",
                "sed"
            ]
        )
        .1,
        "sed-4.10|r1|4.10|sed-4.10-r1|0\n"
    );
    assert_eq!(
        on(
            &root,
            &[
                "qlist",
                "-I",
                "-F",
                "%{P}|%{PR}|%{PV}|%{PF}|%{SUBSLOT}",
                "-e",
                "clock"
            ]
        )
        .1,
        "clock-0|r0|0|clock-0|0\n"
    );
}

/// A keyword is a prefix of a canonical name, checked in the canonical
/// order (portage-utils 0.97.1 `libq/atom.c:1116-1218`): `%{SL}` is SLOT,
/// `%{CA}` CATEGORY; an over-long keyword stays `<BAD:...>`. Host capture
/// `LLM/evidence/09.889/t19-capture.txt`.
#[test]
fn format_resolves_keyword_prefixes() {
    let root = vdb("qlist-format-prefix");
    assert_eq!(
        on(
            &root,
            &[
                "qlist",
                "-I",
                "-F",
                "%{CA}/%{PN}:%{SL}|%{CATEGOR}",
                "-e",
                "sed"
            ]
        )
        .1,
        "sys-apps/sed:0|sys-apps\n"
    );
}

/// `BUILDID` is a canonical keyword: the brace form prints the id, the
/// bracket form prepends `~`. An installed package has none (`0` / empty);
/// `-k` carries the index's `BUILD_ID` (`atom.c:1175-1186`, capture
/// `LLM/evidence/09.889/t19-capture.txt`).
#[test]
fn format_prints_the_build_id() {
    let root = vdb("qlist-format-buildid");
    assert_eq!(
        on(
            &root,
            &["qlist", "-I", "-F", "%{BUILDID}|%[BUILDID]", "-e", "sed"]
        )
        .1,
        "0|\n"
    );
    let kroot = scratch("qlist-format-buildid-k");
    pkgdir(&kroot, &[("dev-util", "f459-top-1")]);
    assert_eq!(
        on(
            &kroot,
            &["qlist", "-k", "-I", "-F", "%{BUILDID}|%{BUI}|%[BUILDID]"]
        )
        .1,
        "1|1|~1\n"
    );
}

/// `%{USE}` is `<unset>`, anything else unknown is `<BAD:name>`, and an
/// empty `%{}` expands to the category: portage-utils 0.97.1; host probes
/// (`-e sys-apps/sed`): `-F '[%{USE}]'` prints `[<unset>]`,
/// `-F '%{NOPE}'` prints `<BAD:NOPE>`, `-F 'x%{}y'` prints `xsys-appsy`.
#[test]
fn format_marks_unsupported_and_unknown_variables() {
    let root = vdb("qlist-format-bad");
    assert_eq!(
        on(&root, &["qlist", "-I", "-F", "[%{USE}]", "-e", "sed"]).1,
        "[<unset>]\n"
    );
    assert_eq!(
        on(&root, &["qlist", "-I", "-F", "%{NOPE}", "-e", "sed"]).1,
        "<BAD:NOPE>\n"
    );
    assert_eq!(
        on(&root, &["qlist", "-I", "-F", "x%{}y", "-e", "sed"]).1,
        "xsys-appsy\n"
    );
}

/// `-F` replaces the display options but `-U` still appends, and a `%`
/// before any other character is dropped: portage-utils 0.97.1; host
/// probes: `-I -v -S -R -c -F '%{PN}'` prints `sed`, `-I -U -F '%{PN}'`
/// prints `sed acl nls xattr`, `-F 'a%cb'` prints `acb`.
#[test]
fn format_overrides_display_options_but_not_umap() {
    let root = vdb("qlist-format-wins");
    assert_eq!(
        on(
            &root,
            &[
                "qlist", "-I", "-v", "-S", "-R", "-c", "-F", "%{PN}", "-e", "sed"
            ]
        )
        .1,
        "sed\n"
    );
    assert_eq!(
        on(&root, &["qlist", "-I", "-U", "-F", "%{PN}", "-e", "sed"]).1,
        "sed acl nls xattr\n"
    );
    assert_eq!(
        on(&root, &["qlist", "-I", "-F", "a%cb", "-e", "sed"]).1,
        "acb\n"
    );
}

/// `%[...]` joins the brace form, and malformed text prints inline, as
/// portage-utils 0.97.1 `libq/atom.c` `atom_format_r` does (host probes
/// 2026-12-03). Two deliberate differences: the original repeats part of
/// the literal before a lone `%` and eats one keyword letter after an
/// unterminated opener (host `abc%` prints `abcbcc`, `%{PN` prints `N`).
#[test]
fn format_handles_brackets_and_malformed_text() {
    let root = vdb("qlist-format-edge");
    assert_eq!(
        on(
            &root,
            &["qlist", "-I", "-F", "%[CATEGORY]%[PN]", "-e", "sed"]
        )
        .1,
        "sys-apps/sed\n"
    );
    assert_eq!(
        on(&root, &["qlist", "-I", "-F", "%[NOPE]", "-e", "sed"]).1,
        "<BAD:NOPE>\n"
    );
    assert_eq!(
        on(&root, &["qlist", "-I", "-F", "%{PN", "-e", "sed"]).1,
        "PN\n"
    );
    assert_eq!(
        on(&root, &["qlist", "-I", "-F", "abc%", "-e", "sed"]).1,
        "abc\n"
    );
}

/// `-F` without `-I` still lists files: portage-utils 0.97.1; host probe:
/// `qlist -F '%{PN}' -e sys-apps/sed` lists the package contents.
#[test]
fn format_is_ignored_without_installed() {
    let root = vdb("qlist-format-files");
    assert_eq!(
        on(&root, &["qlist", "-F", "%{PN}", "-e", "sed"]).1,
        "/bin/sed\n/bin/gsed\n"
    );
}

/// A `$PKGDIR` with the nested `<cat>/<pn>/<pf>-<build>.gpkg.tar` layout and
/// its `Packages` index (every stanza names `<cat>/<pf>`, `SLOT 0`, build 1).
fn pkgdir(root: &Path, entries: &[(&str, &str)]) -> PathBuf {
    let dir = root.join("var/cache/binpkgs");
    let mut index = String::from("TIMESTAMP: 0\nVERSION: 0\nPACKAGES: 0\n\n");
    for (cat, pf) in entries {
        let pn = pf.rsplit_once('-').map(|(n, _)| n).unwrap_or(pf);
        let rel = format!("{cat}/{pn}/{pf}-1.gpkg.tar");
        let path = dir.join(&rel);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, "x").unwrap();
        index.push_str(&format!(
            "BUILD_ID: 1\nCPV: {cat}/{pf}\nSLOT: 0\nPATH: {rel}\nSIZE: 1\n\n"
        ));
    }
    fs::write(dir.join("Packages"), index).unwrap();
    dir
}

/// portage-utils 0.97.1 `qlist.c:458-462,497-503` and the default format at
/// `:504-518`: `-k` switches the source to `$PKGDIR`; `-I` makes the row a
/// package name; `-v` shows `PF` with `~BUILDID`; `-S` the slot; `-c` the
/// column form (host capture `LLM/evidence/09.889/t15-capture.txt`).
#[test]
fn k_lists_the_pkgdir_packages() {
    let root = scratch("qlist-k");
    pkgdir(&root, &[("dev-util", "f459-top-1")]);
    assert_eq!(on(&root, &["qlist", "-k", "-I"]).1, "dev-util/f459-top\n");
    assert_eq!(
        on(&root, &["qlist", "-k", "-I", "-v"]).1,
        "dev-util/f459-top-1~1\n"
    );
    assert_eq!(
        on(&root, &["qlist", "-k", "-I", "-S"]).1,
        "dev-util/f459-top:0\n"
    );
    assert_eq!(
        on(&root, &["qlist", "-k", "-I", "-c"]).1,
        "dev-util f459-top \n"
    );
    assert_eq!(
        on(&root, &["qlist", "-k", "-I", "-c", "-v"]).1,
        "dev-util f459-top-1 1 \n"
    );
    // A substring matches, as for installed packages; `-e` makes it exact.
    assert_eq!(
        on(&root, &["qlist", "-k", "-I", "f459"]).1,
        "dev-util/f459-top\n"
    );
    assert_eq!(
        on(&root, &["qlist", "-k", "-I", "-e", "f459-top"]).1,
        "dev-util/f459-top\n"
    );
}

/// An empty or missing `$PKGDIR` lists nothing and exits 1
/// (`qlist.c:551`; host capture `t15-capture.txt`).
#[test]
fn k_empty_pkgdir_rc_1() {
    let root = scratch("qlist-k-empty");
    let (rc, out, _) = on(&root, &["qlist", "-k", "-I"]);
    assert_eq!((rc, out.as_str()), (1, ""));
}

/// A scratch ebuild repository with `sys-apps/sed-4.9`, `sys-apps/sed-4.10-r1`
/// and `app-text/flpsed-0.7.3`.
fn tree(name: &str) -> PathBuf {
    let root = scratch(name);
    let loc = root.join("var/db/repos/gentoo");
    let conf = root.join("etc/portage/repos.conf");
    fs::create_dir_all(&conf).unwrap();
    fs::write(
        conf.join("gentoo.conf"),
        format!(
            "[DEFAULT]\nmain-repo = gentoo\n\n[gentoo]\nlocation = {}\n",
            loc.display()
        ),
    )
    .unwrap();
    for (cat, pn, pf) in [
        ("sys-apps", "sed", "sed-4.9"),
        ("sys-apps", "sed", "sed-4.10-r1"),
        ("app-text", "flpsed", "flpsed-0.7.3"),
    ] {
        let d = loc.join(cat).join(pn);
        fs::create_dir_all(&d).unwrap();
        fs::write(d.join(format!("{pf}.ebuild")), "EAPI=8\n").unwrap();
        let cache = loc.join("metadata/md5-cache").join(cat);
        fs::create_dir_all(&cache).unwrap();
        fs::write(cache.join(pf), "SLOT=0\nKEYWORDS=amd64\nDEFINED_PHASES=-\n").unwrap();
    }
    root
}

/// `-t` reads the ebuild tree (`qlist.c:520-528`) and lists it like the
/// installed set: `PN`, `PF` with `-v`, honestly named rows oldest first
/// (`t15-capture.txt`).
#[test]
fn t_lists_tree_packages() {
    let root = tree("qlist-t");
    assert_eq!(
        on(&root, &["qlist", "-t", "-I", "-e", "sys-apps/sed"]).1,
        "sys-apps/sed\nsys-apps/sed\n"
    );
    assert_eq!(
        on(&root, &["qlist", "-t", "-I", "-v", "-e", "sys-apps/sed"]).1,
        "sys-apps/sed-4.9\nsys-apps/sed-4.10-r1\n"
    );
    assert_eq!(
        on(&root, &["qlist", "-t", "-I", "-S", "-e", "sys-apps/sed"]).1,
        "sys-apps/sed:0\nsys-apps/sed:0\n"
    );
    assert_eq!(
        on(&root, &["qlist", "-t", "-I", "-R", "-e", "sys-apps/sed"]).1,
        "sys-apps/sed::gentoo\nsys-apps/sed::gentoo\n"
    );
}

/// A name without `-e` is a substring of `category/name`, so `sed` also
/// finds `app-text/flpsed`, sorted by category and name
/// (`t15-capture.txt`: `qlist -t -I sed`).
#[test]
fn t_with_a_name_filter() {
    let root = tree("qlist-t-filter");
    assert_eq!(
        on(&root, &["qlist", "-t", "-I", "sed"]).1,
        "app-text/flpsed\nsys-apps/sed\nsys-apps/sed\n"
    );
}

/// `-t` wins over `-k` silently (`qlist.c:520-538`): no conflict error, and
/// the rows come from the tree.
#[test]
fn t_wins_over_k_without_an_error() {
    let root = tree("qlist-t-k");
    pkgdir(&root, &[("dev-util", "f459-top-1")]);
    let (rc, out, err) = on(&root, &["qlist", "-k", "-t", "-I", "-e", "sys-apps/sed"]);
    assert_eq!(rc, 0, "{err}");
    assert_eq!(out, "sys-apps/sed\nsys-apps/sed\n");
    assert!(err.is_empty(), "{err}");
}

/// Files mode (`-k`/`-t` without a name option) is not wired: the rows would
/// need the binpkg CONTENTS or the tree's; refused with its own message.
#[test]
fn k_and_t_files_mode_is_refused() {
    let root = tree("qlist-kt-files");
    pkgdir(&root, &[("dev-util", "f459-top-1")]);
    for opt in ["-k", "-t"] {
        let (rc, out, err) = on(&root, &["qlist", opt, "sed"]);
        assert_eq!((rc, out.as_str()), (2, ""), "{opt}");
        assert!(err.contains("listing the files"), "{opt}: {err}");
    }
}

/// `-t -m` needs the profile masks for a tree listing; qlist does not read
/// them, so the combination is refused with its own message (residue).
#[test]
fn t_masks_are_refused() {
    let root = tree("qlist-t-m");
    let (rc, _, err) = on(&root, &["qlist", "-t", "-I", "-m", "sed"]);
    assert_eq!(rc, 2);
    assert!(err.contains("-m with -t"), "{err}");
}

/// portage-utils 0.97.1 `qlist.c:25` declares a stray `D` in `QLIST_FLAGS`
/// with no `case 'D'` in the getopt switch (`qlist.c:454-479`) and no help
/// line, so the original takes the letter and falls to the common
/// `default:` (`src/applets.h:162`), printing the usage and exiting 1 (host
/// probe 2026-12-03). It is not an option; sestante answers it as an unknown
/// option instead of calling it a gap.
#[test]
fn d_is_not_an_option() {
    let root = vdb("qlist-d");
    let (rc, out, err) = on(&root, &["qlist", "-I", "-D", "-e", "sed"]);
    assert_eq!((rc, out.as_str()), (2, ""));
    assert_eq!(err, "qlist: -D is not an option of qlist\n");
}
