//! `qfile -o` (orphans) and `-x` (exclude).
//!
//! Expected behaviour comes from portage-utils 0.97.1 `qfile.c`: `qfile_main`
//! prints each argument as typed when its `non_orphans` flag stayed clear and
//! inverts the exit code around it, `qfile_cb` sets that flag for a package it
//! did not skip, and the `--exclude` atom is parsed once, at option time.
//! Every case below was also run against the host's `qfile` 0.97.1 with `ROOT`
//! set to the same hand-written VDB, and the bytes agree.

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

/// `sed` (a `dir`, two files and a symlink) and `flpsed`, with the files
/// really on disk under the scratch root.
fn with_files(name: &str) -> PathBuf {
    let root = scratch(name);
    entry(
        &root,
        "sys-apps",
        "sed-4.10-r1",
        "0",
        "dir /bin\nobj /bin/sed d41d8cd98f00b204e9800998ecf8427e 1\n\
         obj /bin/sed2 d41d8cd98f00b204e9800998ecf8427e 1\n\
         sym /bin/gsed -> sed 1\ndir /usr/share/man\n",
    );
    entry(
        &root,
        "app-text",
        "flpsed-0.7.3",
        "0",
        "obj /usr/bin/flpsed d41d8cd98f00b204e9800998ecf8427e 1",
    );
    fs::create_dir_all(root.join("bin")).unwrap();
    fs::create_dir_all(root.join("usr/bin")).unwrap();
    fs::create_dir_all(root.join("usr/share/man")).unwrap();
    fs::write(root.join("bin/sed"), "0123456789").unwrap();
    fs::write(root.join("bin/sed2"), "0123456789").unwrap();
    fs::write(root.join("usr/bin/flpsed"), "x").unwrap();
    std::os::unix::fs::symlink("sed", root.join("bin/gsed")).unwrap();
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

/// `-o` lists the arguments no package owns and succeeds when there is none
/// (portage-utils 0.97.1 `qfile.c`, `qfile_main`: the argument is printed as
/// typed, `found` is cleared as soon as an orphan is found).
#[test]
fn orphans_lists_only_arguments_nothing_owns() {
    let root = with_files("qfile-orphans");
    assert_eq!(on(&root, &["qfile", "-o", "/bin/sed"]).0, 0);
    assert_eq!(on(&root, &["qfile", "-o", "/bin/gsed"]).0, 0);
    assert_eq!(
        on(&root, &["qfile", "-o", "/bin/orphan"]),
        (1, "/bin/orphan\n".to_string(), String::new())
    );
    // One line per orphan, in argument order; an owned argument adds nothing.
    assert_eq!(
        on(&root, &["qfile", "-o", "-q", "/bin/orphan"]),
        (1, String::new(), String::new())
    );
    assert_eq!(
        on(
            &root,
            &["qfile", "-o", "/bin/orphan", "/bin/sed", "/also/gone"]
        ),
        (1, "/bin/orphan\n/also/gone\n".to_string(), String::new())
    );
    // The long spelling is the same option.
    assert_eq!(on(&root, &["qfile", "--orphans", "/bin/orphan"]).0, 1);
    // A directory is owned by path, but a bare name only matches one with -d.
    assert_eq!(on(&root, &["qfile", "-o", "/usr/share/man"]).0, 0);
    assert_eq!(
        on(&root, &["qfile", "-o", "man"]),
        (1, "man\n".to_string(), String::new())
    );
    assert_eq!(on(&root, &["qfile", "-o", "-d", "man"]).0, 0);
}

/// With `-o` the format, the version and the slot are not used: the line is
/// the query itself (portage-utils 0.97.1 `qfile.c`, `qfile_main`: the
/// `non_orphans` branch never reaches `atom_format`).
#[test]
fn orphans_writes_the_argument_not_a_format() {
    let root = with_files("qfile-orphans-format");
    assert_eq!(
        on(
            &root,
            &["qfile", "-o", "-v", "-S", "-F", "%{PN}", "/bin/orphan"]
        ),
        (1, "/bin/orphan\n".to_string(), String::new())
    );
}

/// A keyword may be a prefix of a canonical name (portage-utils 0.97.1
/// `libq/atom.c:1116-1218`, capture `LLM/evidence/09.889/t19-capture.txt`):
/// `%{CA}` is CATEGORY and `%{SL}` SLOT.
#[test]
fn format_resolves_keyword_prefixes() {
    let root = with_files("qfile-format-prefix");
    assert_eq!(
        on(&root, &["qfile", "-F", "%{CA}/%{PN}:%{SL}", "/bin/sed"]),
        (0, "sys-apps/sed:0: /bin/sed\n".to_string(), String::new())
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
    let root = with_files("qfile-format-edge");
    let line = |name: &str| (0, format!("{name}: /bin/sed\n"), String::new());
    assert_eq!(
        on(&root, &["qfile", "-F", "%{NOPE}", "/bin/sed"]),
        line("<BAD:NOPE>")
    );
    assert_eq!(
        on(&root, &["qfile", "-F", "%[NOPE]", "/bin/sed"]),
        line("<BAD:NOPE>")
    );
    assert_eq!(on(&root, &["qfile", "-F", "a%b", "/bin/sed"]), line("ab"));
    assert_eq!(on(&root, &["qfile", "-F", "abc%", "/bin/sed"]), line("abc"));
    assert_eq!(on(&root, &["qfile", "-F", "%{PN", "/bin/sed"]), line("PN"));
}

/// `--json` is portuale's own output mode, not the original's: one object per
/// orphan, naming the argument as given; `-q` does not silence it, as with a
/// hit.
#[test]
fn orphans_in_json_name_the_path() {
    let root = with_files("qfile-orphans-json");
    assert_eq!(
        on(&root, &["qfile", "--json", "-o", "/bin/orphan"]),
        (
            1,
            "{\"path\":\"/bin/orphan\",\"orphan\":true}\n".to_string(),
            String::new()
        )
    );
    assert_eq!(on(&root, &["qfile", "--json", "-o", "-q", "/bin/sed"]).0, 0);
}

/// `-x ATOM` keeps that package's files out of the owner search, so with `-o`
/// they are reported as orphans (portage-utils 0.97.1 `qfile.c`, `qfile_cb`
/// and `qfile_main`: the excluded package is skipped before `CONTENTS` is
/// read, and `non_orphans` therefore stays clear).
#[test]
fn exclude_hides_one_package_from_the_owner_search() {
    let root = with_files("qfile-exclude");
    // Without -o the exclusion just removes the hit and the exit goes to 1.
    assert_eq!(
        on(&root, &["qfile", "-x", "sys-apps/sed", "/bin/sed"]),
        (1, String::new(), String::new())
    );
    assert_eq!(
        on(&root, &["qfile", "-o", "-x", "sys-apps/sed", "/bin/sed"]),
        (1, "/bin/sed\n".to_string(), String::new())
    );
    // `--exclude` and a bare name reach the same package; a name that only
    // contains it does not.
    assert_eq!(
        on(&root, &["qfile", "-o", "--exclude", "sed", "/bin/sed"]),
        (1, "/bin/sed\n".to_string(), String::new())
    );
    assert_eq!(
        on(&root, &["qfile", "-o", "-x", "sed", "/usr/bin/flpsed"]),
        (0, String::new(), String::new())
    );
    // Another package is not excluded.
    assert_eq!(
        on(&root, &["qfile", "-x", "app-text/flpsed", "/bin/sed"]),
        (0, "sys-apps/sed: /bin/sed\n".to_string(), String::new())
    );
}

/// A `:slot` narrows `-x`, and a version makes it one version
/// (portage-utils 0.97.1 `qfile.c`, `qfile_cb`: the atom compares equal and,
/// when a slot was written, its `SLOT` must match too).
#[test]
fn exclude_takes_a_slot_and_a_version() {
    let root = with_files("qfile-exclude-slot");
    assert_eq!(
        on(&root, &["qfile", "-o", "-x", "sys-apps/sed:0", "/bin/sed"]),
        (1, "/bin/sed\n".to_string(), String::new())
    );
    assert_eq!(
        on(&root, &["qfile", "-o", "-x", "sys-apps/sed:1", "/bin/sed"]),
        (0, String::new(), String::new())
    );
    assert_eq!(
        on(
            &root,
            &["qfile", "-o", "-x", "sys-apps/sed-4.10-r1", "/bin/sed"]
        ),
        (1, "/bin/sed\n".to_string(), String::new())
    );
    assert_eq!(
        on(
            &root,
            &["qfile", "-o", "-x", "sys-apps/sed-4.9", "/bin/sed"]
        ),
        (0, String::new(), String::new())
    );
}

/// A relative argument is a path inside the installation, so `.` in a
/// directory a package owns is not an orphan (portage-utils 0.97.1 `qfile.c`,
/// `prepare_qfile_args`: `$PWD` + `arg` is built and the `$ROOT` prefix is
/// dropped). The original prefixes `$ROOT` to `$PWD` again when `$PWD` is
/// already under `$ROOT`, which makes this exact case warn and skip, so the
/// expectation comes from the source rather than a host capture.
#[test]
fn a_relative_argument_names_a_path_inside_the_root() {
    let root = with_files("qfile-relative");
    let bin = root.join("bin");
    let run = |arg: &str| {
        std::process::Command::new(env!("CARGO_BIN_EXE_sestante"))
            .current_dir(&bin)
            .args(["qfile", "--root", root.to_str().unwrap(), "-o", arg])
            .output()
            .unwrap()
    };
    // `.` and `.`'s own entries are owned by sed.
    for arg in [".", "./sed", "./gsed"] {
        let o = run(arg);
        assert_eq!(o.status.code(), Some(0), "{arg}: {o:?}");
        assert!(
            o.stdout.is_empty(),
            "{arg}: {}",
            String::from_utf8_lossy(&o.stdout)
        );
    }
    let o = run("./orphan");
    assert_eq!(o.status.code(), Some(1));
    assert_eq!(String::from_utf8_lossy(&o.stdout), "./orphan\n");
    // A bare name is still a bare name, not a path.
    let o = run("sed");
    assert_eq!(o.status.code(), Some(0));
}

/// `--exclude` is read once, at option time (portage-utils 0.97.1 `qfile.c`,
/// `qfile_main`: a second one is `--exclude can only be used once.`). Our exit
/// for a bad option is 2, not the original's 1, as for every other applet.
///
/// An atom no package can be named by is refused here; the original's
/// `atom_explode` accepts junk and then excludes nothing, which hides the
/// typo instead of reporting it.
#[test]
fn exclude_is_given_once_and_must_be_an_atom() {
    let root = with_files("qfile-exclude-errors");
    assert_eq!(
        on(
            &root,
            &["qfile", "-o", "-x", "a/sed", "-x", "b/sed", "/bin/sed"]
        ),
        (
            2,
            String::new(),
            "qfile: --exclude can only be used once.\n".to_string()
        )
    );
    assert_eq!(
        on(&root, &["qfile", "-o", "-x", "@@bad", "/bin/sed"]),
        (2, String::new(), "qfile: invalid atom @@bad\n".to_string())
    );
}
