//! `gemato` on hand-made Manifest trees; the digests are computed here.

mod support;

use std::ffi::OsString;
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use portage_binpkg::bytes_hex_digest;

fn put(base: &Path, rel: &str, body: &str) {
    let p = base.join(rel);
    fs::create_dir_all(p.parent().unwrap()).unwrap();
    fs::write(p, body).unwrap();
}

fn sums(body: &str) -> String {
    let b = body.as_bytes();
    format!(
        "{} BLAKE2B {} SHA512 {}",
        b.len(),
        bytes_hex_digest(b, "BLAKE2B").unwrap(),
        bytes_hex_digest(b, "SHA512").unwrap()
    )
}

/// Runs `gemato` with `args` (no `--root`).
fn gemato(args: &[&str]) -> (u8, String, String) {
    let mut v: Vec<OsString> = vec!["sestante".into(), "gemato".into()];
    v.extend(args.iter().map(OsString::from));
    let (mut out, mut err) = (Vec::new(), Vec::new());
    let rc = sestante::run_with(&v, &mut out, &mut err);
    (
        rc,
        String::from_utf8(out).unwrap(),
        String::from_utf8(err).unwrap(),
    )
}

/// Runs `gemato` as a child with `envs` set, so a test can give it its own
/// `PATH` or `GNUPGHOME` without touching the process environment.
fn gemato_as(args: &[&str], envs: &[(&str, &str)]) -> (u8, String, String) {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_sestante"));
    cmd.arg("gemato").args(args);
    for (k, v) in envs {
        cmd.env(k, v);
    }
    let o = cmd.output().unwrap();
    (
        o.status.code().unwrap_or(255) as u8,
        String::from_utf8(o.stdout).unwrap(),
        String::from_utf8(o.stderr).unwrap(),
    )
}

/// Runs `gemato` as a child with `stdin` piped in. The in-process runner
/// cannot feed standard input. A child that exits before reading its input is
/// not an error.
fn gemato_piped(args: &[&str], stdin: &[u8]) -> (u8, String, String) {
    let mut child = Command::new(env!("CARGO_BIN_EXE_sestante"))
        .arg("gemato")
        .args(args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    match child.stdin.take().unwrap().write_all(stdin) {
        Ok(()) => {}
        Err(e) if e.kind() == std::io::ErrorKind::BrokenPipe => {}
        Err(e) => panic!("{e}"),
    }
    let o = child.wait_with_output().unwrap();
    (
        o.status.code().unwrap_or(255) as u8,
        String::from_utf8(o.stdout).unwrap(),
        String::from_utf8(o.stderr).unwrap(),
    )
}

/// A tree with a top Manifest, a nested one in `app/` and an ignored dir.
fn tree(name: &str) -> PathBuf {
    let t = support::scratch(name);
    put(&t, "eclass/a.eclass", "# a\n");
    put(&t, "app/foo/foo-1.ebuild", "EAPI=8\n");
    put(&t, "distfiles/big", "ignored");
    let nested = format!("DATA foo/foo-1.ebuild {}\n", sums("EAPI=8\n"));
    put(&t, "app/Manifest", &nested);
    let top = format!(
        "IGNORE distfiles\nDATA eclass/a.eclass {}\nMANIFEST app/Manifest {}\n",
        sums("# a\n"),
        sums(&nested)
    );
    put(&t, "Manifest", &top);
    t
}

fn verify(t: &Path, extra: &[&str]) -> (u8, String, String) {
    let mut a = vec!["verify"];
    a.extend(extra);
    let s = t.to_str().unwrap();
    a.push(s);
    gemato(&a)
}

#[test]
fn good_tree_with_nested_manifest_and_ignore() {
    let t = tree("gm-good");
    let (rc, out, err) = verify(&t, &[]);
    assert_eq!(rc, 0, "{out}{err}");
    assert!(out.contains("3 files checked"), "{out}");
}

#[test]
fn subdirectory_finds_the_top_manifest_above() {
    let t = tree("gm-sub");
    let (rc, out, _) = verify(&t.join("app"), &[]);
    assert_eq!(rc, 0, "{out}");
    fs::write(t.join("app/foo/foo-1.ebuild"), "EAPI=9\n").unwrap();
    let (rc, out, _) = verify(&t.join("app"), &[]);
    assert_eq!(rc, 1, "{out}");
    assert!(
        out.contains("app/foo/foo-1.ebuild: size mismatch") || out.contains("BLAKE2B mismatch"),
        "{out}"
    );
}

#[test]
fn modified_file_is_reported_and_first_failure_stops() {
    let t = tree("gm-mod");
    fs::write(t.join("eclass/a.eclass"), "# b\n").unwrap();
    fs::write(t.join("app/foo/foo-1.ebuild"), "EAPI=7\n").unwrap();
    let (rc, out, _) = verify(&t, &[]);
    assert_eq!(rc, 1);
    assert!(out.contains("failed: 4 problems"), "{out}");
    assert_eq!(out.lines().count(), 2, "{out}");
    let (rc, out, _) = verify(&t, &["-k"]);
    assert_eq!(rc, 1);
    assert!(out.contains("eclass/a.eclass: BLAKE2B mismatch"), "{out}");
    assert!(
        out.contains("app/foo/foo-1.ebuild: BLAKE2B mismatch"),
        "{out}"
    );
}

#[test]
fn stray_file_and_dot_file() {
    let t = tree("gm-stray");
    put(&t, "eclass/new.eclass", "x");
    put(&t, "eclass/.hidden", "x");
    put(&t, "distfiles/more", "x");
    let (rc, out, _) = verify(&t, &["-k"]);
    assert_eq!(rc, 1);
    assert!(out.contains("eclass/new.eclass: file not listed"), "{out}");
    assert!(
        !out.contains(".hidden") && !out.contains("distfiles/"),
        "{out}"
    );
}

#[test]
fn missing_file_and_bad_hash() {
    let t = tree("gm-miss");
    fs::remove_file(t.join("eclass/a.eclass")).unwrap();
    let (rc, out, _) = verify(&t, &["-k"]);
    assert_eq!(rc, 1);
    assert!(
        out.contains("eclass/a.eclass: listed in Manifest, but not found"),
        "{out}"
    );
    // Same size, different content: the hash is what fails.
    let t = tree("gm-hash");
    fs::write(t.join("eclass/a.eclass"), "# z\n").unwrap();
    let (rc, out, _) = verify(&t, &["-k", "--json"]);
    assert_eq!(rc, 1);
    assert!(out.contains("\"problem\":\"BLAKE2B mismatch"), "{out}");
    assert!(out.contains("\"failures\":2"), "{out}");
}

/// GLEP 74 (`docs/glep/glep-0074.rst`, "The sub-Manifest can also be signed
/// using OpenPGP armored cleartext format ... the signature verification can
/// be omitted since it already is covered by the signed top-level Manifest")
/// and gemato 20.15, probed: `gemato verify` accepts a clear-signed nested
/// Manifest. Only the top Manifest's signature is ever checked, so no key is
/// needed here: the signature block is not verified.
#[test]
fn signed_nested_manifest_is_accepted() {
    let t = support::scratch("gm-nested-signed");
    put(&t, "app/foo/foo-1.ebuild", "EAPI=8\n");
    let nested = format!(
        "-----BEGIN PGP SIGNED MESSAGE-----\nHash: SHA512\n\nDATA foo/foo-1.ebuild {}\n\
         -----BEGIN PGP SIGNATURE-----\n\nAAAA\n-----END PGP SIGNATURE-----\n",
        sums("EAPI=8\n")
    );
    put(&t, "app/Manifest", &nested);
    let top = format!("MANIFEST app/Manifest {}\n", sums(&nested));
    put(&t, "Manifest", &top);
    let (rc, out, err) = verify(&t, &["-P"]);
    assert_eq!(rc, 0, "{out}{err}");
    assert!(out.contains("2 files checked"), "{out}");
}

/// GLEP 74, "Algorithm for finding parent Manifests": an `IGNORE` entry that
/// covers the starting path stops the climb, so a path inside an ignored
/// directory has no top-level Manifest (gemato 20.15 prints "Top-level
/// Manifest not found" and exits 1, probed).
#[test]
fn ignored_subtree_has_no_top_level_manifest() {
    let t = tree("gm-ignored-subtree");
    let (rc, out, err) = verify(&t.join("distfiles"), &[]);
    assert_eq!(rc, 1, "{out}{err}");
    assert!(out.contains("top-level Manifest not found"), "{out}");
}

#[test]
fn nested_manifest_tampering_is_caught_before_it_is_trusted() {
    let t = tree("gm-nested");
    put(&t, "app/Manifest", "DATA foo/foo-1.ebuild 0\n");
    let (rc, out, _) = verify(&t, &["-k"]);
    assert_eq!(rc, 1);
    assert!(out.contains("app/Manifest: size mismatch"), "{out}");
}

/// GLEP 74, "Modern Manifest tags": `TIMESTAMP` "must be a valid
/// second-precision RFC 3339 format combined date and time in UTC timezone",
/// i.e. `%Y-%m-%dT%H:%M:%SZ`. gemato 20.15 rejects anything else
/// (`manifest.py`, `ManifestEntryTIMESTAMP.from_list`), probed: a Manifest
/// with `TIMESTAMP not-a-time` fails with exit 1. Such a Manifest must never
/// be reported as verified.
#[test]
fn a_bad_timestamp_is_a_syntax_error() {
    let t = support::scratch("gm-bad-timestamp");
    put(&t, "a", "abc\n");
    put(
        &t,
        "Manifest",
        &format!("TIMESTAMP not-a-time\nDATA a {}\n", sums("abc\n")),
    );
    let (rc, out, err) = verify(&t, &["-P"]);
    assert_eq!(rc, 1, "{out}{err}");
    assert!(out.contains("syntax error"), "{out}");
    assert!(out.contains("TIMESTAMP"), "{out}");
}

/// GLEP 74 "Modern Manifest tags" defines `DIST <filename>
/// <size> <checksums>...`, and gemato 20.15 rejects a `/` in it
/// (`manifest.py`, `ManifestEntryDIST.from_list`, raising
/// `ManifestSyntaxError`; the CLI logs it and exits 1, `cli.py:738-740`,
/// probed 2026-12-03 with gemato 20.15: `ERROR DIST line: file name
/// expected, got directory path: a/b`, exit 1). A malformed Manifest must
/// not verify successfully.
#[test]
fn a_dist_line_with_a_directory_path_is_a_syntax_error() {
    let t = support::scratch("gm-dist-path");
    put(&t, "a", "x");
    let sha = bytes_hex_digest(b"x", "SHA512").unwrap();
    put(
        &t,
        "Manifest",
        &format!("DATA a {}\nDIST a/b 1 SHA512 {sha}\n", sums("x")),
    );
    let (rc, out, err) = verify(&t, &["-P"]);
    assert_eq!(rc, 1, "{out}{err}");
    let want = format!(
        "Manifest: syntax error: DIST takes a file name, not a directory path: \
         DIST a/b 1 SHA512 {sha}"
    );
    assert_eq!(out.lines().next(), Some(want.as_str()), "{out}");
    assert!(out.contains("failed: 1 problems"), "{out}");
}

/// GLEP 74 "Size and checksum fields" says an entry lists "one or more
/// checksums", but gemato 20.15 does not enforce it:
/// `ManifestFileEntry.process_checksums` (`manifest.py:137-166`) accepts an
/// entry with none, and file verification then checks the size alone
/// (`verify.py:208-231`). Probed 2026-12-03 with gemato 20.15: `DATA a 1`
/// verifies (exit 0) and `DATA a 2` fails with a `__size__` mismatch
/// (exit 1). sestante accepts the entry and checks the size alone too.
#[test]
fn a_file_entry_without_a_checksum_is_verified_by_size_alone() {
    let t = support::scratch("gm-no-checksum");
    put(&t, "a", "x");
    put(&t, "Manifest", "DATA a 1\n");
    let (rc, out, err) = verify(&t, &["-P"]);
    assert_eq!(rc, 0, "{out}{err}");
    assert!(out.contains("1 files checked"), "{out}");
    put(&t, "a", "xy");
    let (rc, out, _) = verify(&t, &["-P"]);
    assert_eq!(rc, 1, "{out}");
    assert!(
        out.contains("a: size mismatch: file has 2, Manifest says 1"),
        "{out}"
    );
}

#[test]
fn no_top_manifest_unsigned_and_secure_hashes() {
    let t = support::scratch("gm-none");
    put(&t, "a", "x");
    let (rc, out, _) = verify(&t, &[]);
    assert_eq!(rc, 1);
    assert!(out.contains("top-level Manifest not found"), "{out}");
    let t = tree("gm-unsigned");
    let (rc, out, _) = verify(&t, &["-s"]);
    assert_eq!(rc, 1, "{out}");
    assert!(out.contains("not signed"), "{out}");
    let md5 = format!("DATA a 1 MD5 {}\n", bytes_hex_digest(b"x", "MD5").unwrap());
    put(&t, "Manifest", &md5);
    fs::remove_dir_all(t.join("eclass")).unwrap();
    fs::remove_dir_all(t.join("app")).unwrap();
    fs::remove_dir_all(t.join("distfiles")).unwrap();
    put(&t, "a", "x");
    assert_eq!(verify(&t, &[]).0, 0);
    let (rc, out, _) = verify(&t, &["--require-secure-hashes"]);
    assert_eq!(rc, 1);
    assert!(out.contains("no secure hash"), "{out}");
}

#[test]
fn hash_prints_manifest_lines() {
    let t = support::scratch("gm-hash-cmd");
    put(&t, "f 1", "abc");
    let f = t.join("f 1");
    let (rc, out, _) = gemato(&["hash", "-H", "SHA256,MD5", f.to_str().unwrap()]);
    assert_eq!(rc, 0);
    let want = format!(
        "DATA {}\\x201 3 MD5 {} SHA256 {}\n",
        t.join("f").display(),
        bytes_hex_digest(b"abc", "MD5").unwrap(),
        bytes_hex_digest(b"abc", "SHA256").unwrap()
    );
    assert_eq!(out, want);
    assert_eq!(gemato(&["hash", "-H", "NOPE", "x"]).0, 2);
}

/// gemato 20.15 `HashCommand` (`cli.py:534-537`) defaults `paths` to
/// `['-']`, so `gemato hash -H SHA512` with no `FILE` hashes standard
/// input; `cli.py:561-564` renders that entry with the `STDIN` tag and
/// the path `-` rather than `DATA`/`STDIN`.
#[test]
fn hash_defaults_to_standard_input() {
    let (rc, out, err) = gemato_piped(&["hash", "-H", "SHA512"], b"abc");
    assert_eq!(rc, 0, "{err}");
    assert_eq!(
        out,
        format!(
            "STDIN - 3 SHA512 {}\n",
            bytes_hex_digest(b"abc", "SHA512").unwrap()
        )
    );
}

/// The same `cli.py:561-564` row when `-` is named explicitly, and the
/// `DATA` tag for a real path beside it (`cli.py:554-564`).
#[test]
fn hash_dash_reads_standard_input() {
    let t = support::scratch("gm-hash-stdin");
    put(&t, "f", "abc");
    let f = t.join("f");
    let (rc, out, err) = gemato_piped(&["hash", "-H", "SHA256", f.to_str().unwrap(), "-"], b"xy");
    assert_eq!(rc, 0, "{err}");
    let want = format!(
        "DATA {} 3 SHA256 {}\nSTDIN - 2 SHA256 {}\n",
        f.display(),
        bytes_hex_digest(b"abc", "SHA256").unwrap(),
        bytes_hex_digest(b"xy", "SHA256").unwrap()
    );
    assert_eq!(out, want);
}

/// gemato 20.15 marks `-H/--hashes` `required=True` (`cli.py:538-540`), and
/// `hash` has no profile that could imply a set (`HashCommand.add_options`,
/// `cli.py:531-540`), so a bare `gemato hash` is an argparse usage error:
/// exit 2, nothing hashed, "the following arguments are required:
/// -H/--hashes". sestante prints the same sentence in its one-line error
/// form and never reads the input.
#[test]
fn hash_requires_hashes() {
    let (rc, out, err) = gemato_piped(&["hash"], b"abc");
    assert_eq!(rc, 2, "{err}");
    assert!(out.is_empty(), "{out}");
    assert_eq!(
        err, "gemato: the following arguments are required: -H/--hashes\n",
        "{out}{err}"
    );
    // A real path without -H is refused the same way.
    let t = support::scratch("gm-hash-no-hashes");
    put(&t, "f", "abc");
    let f = t.join("f");
    let (rc, out, err) = gemato(&["hash", f.to_str().unwrap()]);
    assert_eq!(rc, 2, "{err}");
    assert!(out.is_empty(), "{out}");
    assert_eq!(
        err, "gemato: the following arguments are required: -H/--hashes\n",
        "{out}{err}"
    );
}

/// A child that exits before reading its input closes the pipe, so the write
/// fails with `BrokenPipe`; that is the child's answer, not a test failure.
#[test]
fn piped_child_that_exits_early_is_not_a_panic() {
    let payload = vec![b'x'; 8 << 20];
    let (rc, out, err) = gemato_piped(&["hash"], &payload);
    assert_eq!(rc, 2, "{err}");
    assert!(out.is_empty(), "{out}");
    assert_eq!(
        err, "gemato: the following arguments are required: -H/--hashes\n",
        "{out}{err}"
    );
}

/// argparse gives every (sub)parser `-h`/`--help` (`cli.py:708-724`), so
/// `gemato hash -h` prints the usage and exits 0; `-H` stays the hash list.
#[test]
fn hash_dash_h_prints_usage() {
    let (rc, out, err) = gemato(&["hash", "-h"]);
    assert_eq!(rc, 0, "{err}");
    assert!(out.contains("usage: gemato"), "{out}");
    assert!(err.is_empty(), "{err}");
    let (rc, out, _) = gemato(&["hash", "--help"]);
    assert_eq!(rc, 0);
    assert!(out.contains("usage: gemato"), "{out}");
}

/// Both OpenPGP commands get argparse's default `-h` too (`cli.py:575-580`,
/// `cli.py:629-634` under the parser of `cli.py:723-724`); sestante refused
/// `-h` as an unknown option until the S9 audit.
#[test]
fn openpgp_verify_dash_h_prints_usage() {
    for cmd in ["openpgp-verify", "openpgp-verify-detached"] {
        let (rc, out, err) = gemato(&[cmd, "-h"]);
        assert_eq!(rc, 0, "{cmd}: {err}");
        assert!(out.contains("usage: gemato"), "{cmd}: {out}");
        assert!(err.is_empty(), "{cmd}: {err}");
        let (rc, out, _) = gemato(&[cmd, "--help"]);
        assert_eq!(rc, 0, "{cmd}");
        assert!(out.contains("usage: gemato"), "{cmd}: {out}");
    }
}

/// gemato 20.15 `GnuPGWrapCommand` (`cli.py:672-704`) runs the child with
/// `GNUPGHOME` set to the isolated keyring built from `-K`, so the child sees
/// that keyring and not the user's.
#[test]
fn gpg_wrap_runs_under_the_key_ring() {
    if !have_gpg() {
        return;
    }
    let key_home = support::scratch("gm-wrap-key-home");
    let _agent = support::GpgAgent::of(&key_home);
    if !throwaway_key(&key_home, "gm-wrap@example.org") {
        return;
    }
    let keys = key_home.join("keys.asc");
    fs::write(
        &keys,
        gpg_in(&key_home, &["--armor", "--export", "gm-wrap@example.org"]).stdout,
    )
    .unwrap();
    let empty = support::scratch("gm-wrap-empty-home");
    let _empty_agent = support::GpgAgent::of(&empty);
    fs::set_permissions(&empty, std::os::unix::fs::PermissionsExt::from_mode(0o700)).unwrap();
    let (rc, out, err) = gemato_as(
        &[
            "gpg-wrap",
            "-K",
            keys.to_str().unwrap(),
            "-R",
            "--",
            "gpg",
            "--list-keys",
        ],
        &[("GNUPGHOME", empty.to_str().unwrap())],
    );
    assert_eq!(rc, 0, "{out}{err}");
    assert!(out.contains("gm-wrap@example.org"), "{out}");
    assert!(out.contains("pub "), "{out}");
}

/// `VerifyingOpenPGPMixin` refreshes `-K` before the child runs
/// (`cli.py:148,672`); with the stub tools the log shows the refresh first.
#[test]
fn gpg_wrap_refreshes_without_dash_r() {
    let tools = stub_tools("wrap-refresh");
    let work = support::scratch("gm-t3-wrap-refresh");
    let log = work.join("log");
    let keys = work.join("keys");
    fs::write(&keys, key_listing(&[(FPR1, "Joe <joe@example.org>")])).unwrap();
    let import = work.join("import");
    fs::write(&import, format!("{FPR1}\n")).unwrap();
    let keyfile = work.join("keys.asc");
    fs::write(&keyfile, "keys").unwrap();
    let child = "printf 'child\\n' >> \"$GEMATO_STUB_LOG\"";
    let (rc, out, err) = run_stub(
        &[
            "gpg-wrap",
            "-K",
            keyfile.to_str().unwrap(),
            "--",
            "/bin/sh",
            "-c",
            child,
        ],
        &tools,
        &[
            ("GEMATO_STUB_LOG", log.to_str().unwrap().into()),
            ("GEMATO_STUB_KEYS", keys.to_str().unwrap().into()),
            ("GEMATO_STUB_IMPORT_OK", import.to_str().unwrap().into()),
        ],
    );
    assert_eq!(rc, 0, "{out}{err}");
    let log = log_text(&log);
    assert!(log.contains("curl "), "{log}");
    assert_eq!(log.lines().last(), Some("child"), "{log}");
}

/// `argv` is `nargs='+'` (`cli.py:680-682`), so a child option needs `--`
/// before the command; without it argparse refuses the option.
#[test]
fn gpg_wrap_child_option_without_dashdash_is_a_usage_error() {
    let (rc, _, err) = gemato(&["gpg-wrap", "-K", "k", "--list-keys"]);
    assert_eq!(rc, 2, "{err}");
    assert!(err.contains("--list-keys is not an option"), "{err}");
}

#[test]
fn gpg_wrap_returns_the_child_status() {
    let tools = stub_tools("wrap-status");
    let work = support::scratch("gm-t3-wrap-status");
    let log = work.join("log");
    let keyfile = work.join("keys.asc");
    fs::write(&keyfile, "keys").unwrap();
    let (rc, out, err) = run_stub(
        &[
            "gpg-wrap",
            "-K",
            keyfile.to_str().unwrap(),
            "-R",
            "--",
            "/bin/sh",
            "-c",
            "exit 7",
        ],
        &tools,
        &[("GEMATO_STUB_LOG", log.to_str().unwrap().into())],
    );
    assert_eq!(rc, 7, "{out}{err}");
}

/// gemato 20.15 prints the child's `Popen.wait()` result after noticing a
/// signal but returns it unchanged; a shell calls that `128 + signal`
/// (`cli.py:695-704`). D9 keeps the shell value.
#[test]
fn gpg_wrap_signal_is_128_plus_sig() {
    let tools = stub_tools("wrap-signal");
    let work = support::scratch("gm-t3-wrap-signal");
    let log = work.join("log");
    let keyfile = work.join("keys.asc");
    fs::write(&keyfile, "keys").unwrap();
    let (rc, out, err) = run_stub(
        &[
            "gpg-wrap",
            "-K",
            keyfile.to_str().unwrap(),
            "-R",
            "--",
            "/bin/sh",
            "-c",
            "kill -TERM $$",
        ],
        &tools,
        &[("GEMATO_STUB_LOG", log.to_str().unwrap().into())],
    );
    assert_eq!(rc, 143, "{out}{err}");
}

/// `gpg-wrap requires --openpgp-key to be specified` in gemato
/// (`cli.py:687-688`); sestante exits 2 in its one-line usage form.
#[test]
fn gpg_wrap_needs_k() {
    let (rc, _, err) = gemato(&["gpg-wrap", "--", "/bin/true"]);
    assert_eq!(rc, 2, "{err}");
    assert!(err.contains("-K"), "{err}");
}

/// The isolated `GNUPGHOME` is removed on drop (`OpenPGPEnvironment.close`,
/// `cli.py:141-145`); the child printed the path it saw.
#[test]
fn gpg_wrap_removes_the_keyring() {
    let tools = stub_tools("wrap-home");
    let work = support::scratch("gm-t3-wrap-home");
    let log = work.join("log");
    let keyfile = work.join("keys.asc");
    fs::write(&keyfile, "keys").unwrap();
    let (rc, out, err) = run_stub(
        &[
            "gpg-wrap",
            "-K",
            keyfile.to_str().unwrap(),
            "-R",
            "--",
            "/bin/sh",
            "-c",
            "printf '%s\\n' \"$GNUPGHOME\"",
        ],
        &tools,
        &[("GEMATO_STUB_LOG", log.to_str().unwrap().into())],
    );
    assert_eq!(rc, 0, "{out}{err}");
    let home = PathBuf::from(out.trim());
    assert!(home.is_absolute(), "{out}");
    assert!(!home.exists(), "keyring left behind: {}", home.display());
}

fn have_gpg() -> bool {
    Command::new("gpg").arg("--version").output().is_ok()
}

#[test]
fn signed_manifest_with_an_isolated_keyring() {
    if !have_gpg() {
        return;
    }
    let t = tree("gm-signed");
    let home = support::scratch("gm-signed-home");
    let _agent = support::GpgAgent::of(&home);
    let g = |args: &[&str]| {
        Command::new("gpg")
            .env("GNUPGHOME", &home)
            .args([
                "--batch",
                "--yes",
                "--pinentry-mode",
                "loopback",
                "--passphrase",
                "",
            ])
            .args(args)
            .output()
            .unwrap()
    };
    fs::set_permissions(&home, std::os::unix::fs::PermissionsExt::from_mode(0o700)).unwrap();
    if !g(&[
        "--quick-generate-key",
        "gm@example.org",
        "ed25519",
        "sign",
        "1d",
    ])
    .status
    .success()
    {
        return;
    }
    let keys = home.join("keys.asc");
    let exp = g(&["--armor", "--export", "gm@example.org"]);
    fs::write(&keys, exp.stdout).unwrap();
    let top = t.join("Manifest");
    let signed = g(&["--clearsign", "--output", "-", top.to_str().unwrap()]);
    assert!(signed.status.success());
    fs::write(&top, &signed.stdout).unwrap();
    let k = keys.to_str().unwrap();
    let (rc, out, err) = verify(&t, &["-R", "-s", "-K", k]);
    assert_eq!(rc, 0, "{out}{err}");
    // A changed Manifest line breaks the signature.
    let bad = String::from_utf8(signed.stdout)
        .unwrap()
        .replace("IGNORE distfiles", "IGNORE distfilez");
    fs::write(&top, bad).unwrap();
    let (rc, out, _) = verify(&t, &["-R", "-K", k]);
    assert_eq!(rc, 1);
    assert!(out.contains("signature check failed"), "{out}");
    assert!(!verify(&t, &["-R", "-K", k, "-P"]).1.contains("signature"));
    // The standalone check on a fresh signature.
    fs::write(&top, "DATA a 1 SHA512 00\n").unwrap();
    let again = g(&["--clearsign", "--output", "-", top.to_str().unwrap()]);
    fs::write(&top, again.stdout).unwrap();
    let (rc, out, _) = gemato(&["openpgp-verify", "-R", "-K", k, top.to_str().unwrap()]);
    assert_eq!(rc, 0, "{out}");
}

/// Generates the two signing keys `gm-a@example.org` and
/// `gm-b@example.org` in `home` and exports each public half to `a.asc`
/// and `b.asc` in the same directory.
fn two_signing_keys(home: &Path) -> Option<(PathBuf, PathBuf)> {
    fs::set_permissions(home, std::os::unix::fs::PermissionsExt::from_mode(0o700)).ok()?;
    let g = |args: &[&str]| {
        Command::new("gpg")
            .env("GNUPGHOME", home)
            .args([
                "--batch",
                "--yes",
                "--pinentry-mode",
                "loopback",
                "--passphrase",
                "",
            ])
            .args(args)
            .output()
            .ok()
    };
    for uid in ["gm-a@example.org", "gm-b@example.org"] {
        if !g(&["--quick-generate-key", uid, "ed25519", "sign", "1d"])?
            .status
            .success()
        {
            return None;
        }
    }
    let a = home.join("a.asc");
    let b = home.join("b.asc");
    fs::write(&a, g(&["--armor", "--export", "gm-a@example.org"])?.stdout).ok()?;
    fs::write(&b, g(&["--armor", "--export", "gm-b@example.org"])?.stdout).ok()?;
    Some((a, b))
}

/// gemato 20.15 accepts `--no-require-all-good` on `openpgp-verify`
/// (`cli.py:575-580`) and passes it to `verify_file` (`cli.py:606`); one
/// good and trusted signature is then enough (`openpgp.py:422-425`), while
/// a bad signature still fails (`openpgp.py:400-404`). A file clear-signed
/// by two keys, checked against only one of them, is one good signature
/// plus an unknown key.
#[test]
fn openpgp_verify_accepts_one_good_signature_without_all_good() {
    if !have_gpg() {
        return;
    }
    let home = support::scratch("gm-multi-home");
    let _agent = support::GpgAgent::of(&home);
    let Some((a, _b)) = two_signing_keys(&home) else {
        return;
    };
    let t = support::scratch("gm-multi-clear");
    let f = t.join("signed.txt");
    fs::write(&f, "EAPI=8\n").unwrap();
    let g = |args: &[&str]| {
        Command::new("gpg")
            .env("GNUPGHOME", &home)
            .args([
                "--batch",
                "--yes",
                "--pinentry-mode",
                "loopback",
                "--passphrase",
                "",
            ])
            .args(args)
            .output()
            .unwrap()
    };
    let signed = g(&[
        "--armor",
        "--clearsign",
        "-u",
        "gm-a@example.org",
        "-u",
        "gm-b@example.org",
        "--output",
        "-",
        f.to_str().unwrap(),
    ]);
    assert!(signed.status.success());
    fs::write(&f, &signed.stdout).unwrap();
    let k = a.to_str().unwrap();
    let p = f.to_str().unwrap();
    let (rc, out, err) = gemato(&["openpgp-verify", "-R", "-K", k, p]);
    assert_eq!(rc, 1, "{out}{err}");
    assert!(out.contains("unknown public key"), "{out}");
    let (rc, out, err) = gemato(&["openpgp-verify", "-R", "-K", k, "--no-require-all-good", p]);
    assert_eq!(rc, 0, "{out}{err}");
    let bad = String::from_utf8(signed.stdout)
        .unwrap()
        .replace("EAPI=8", "EAPI=9");
    fs::write(&f, bad).unwrap();
    let (rc, out, _) = gemato(&["openpgp-verify", "-R", "-K", k, "--no-require-all-good", p]);
    assert_eq!(rc, 1, "{out}");
    assert!(out.contains("bad signature"), "{out}");
}

/// `openpgp-verify-detached` takes the same option (gemato 20.15
/// `cli.py:629-634`, passed at `cli.py:649`); two detached signatures over
/// one file, with only one key known, are enough with it
/// (`openpgp.py:500-512`).
#[test]
fn openpgp_verify_detached_accepts_one_good_signature_without_all_good() {
    if !have_gpg() {
        return;
    }
    let home = support::scratch("gm-multi-detached-home");
    let _agent = support::GpgAgent::of(&home);
    let Some((a, _b)) = two_signing_keys(&home) else {
        return;
    };
    let t = support::scratch("gm-multi-detached");
    let data = t.join("data");
    fs::write(&data, "EAPI=8\n").unwrap();
    let g = |uid: &str, out: &Path| {
        Command::new("gpg")
            .env("GNUPGHOME", &home)
            .args([
                "--batch",
                "--yes",
                "--pinentry-mode",
                "loopback",
                "--passphrase",
                "",
                "--detach-sign",
                "-u",
                uid,
                "--output",
            ])
            .arg(out)
            .arg(&data)
            .output()
            .unwrap()
    };
    let sa = t.join("a.sig");
    let sb = t.join("b.sig");
    assert!(g("gm-a@example.org", &sa).status.success());
    assert!(g("gm-b@example.org", &sb).status.success());
    let mut both = fs::read(&sa).unwrap();
    both.extend(fs::read(&sb).unwrap());
    let sig = t.join("both.sig");
    fs::write(&sig, both).unwrap();
    let k = a.to_str().unwrap();
    let (sig, data) = (sig.to_str().unwrap(), data.to_str().unwrap());
    let (rc, out, err) = gemato(&["openpgp-verify-detached", "-R", "-K", k, sig, data]);
    assert_eq!(rc, 1, "{out}{err}");
    assert!(out.contains("unknown public key"), "{out}");
    let (rc, out, err) = gemato(&[
        "openpgp-verify-detached",
        "-R",
        "-K",
        k,
        "--no-require-all-good",
        sig,
        data,
    ]);
    assert_eq!(rc, 0, "{out}{err}");
}

/// gemato 20.15 opens DATA with `argparse.FileType("rb")` (`cli.py:639-642`)
/// and feeds those bytes to `gpg --verify SIG -` (`openpgp.py:506-511`), so
/// `-` reads the signed data from standard input.
#[test]
fn openpgp_verify_detached_reads_data_from_standard_input() {
    if !have_gpg() {
        return;
    }
    let home = support::scratch("gm-stdin-home");
    let _agent = support::GpgAgent::of(&home);
    let Some((a, _b)) = two_signing_keys(&home) else {
        return;
    };
    let t = support::scratch("gm-stdin");
    let data = t.join("data");
    let sig = t.join("data.sig");
    fs::write(&data, "EAPI=8\n").unwrap();
    let made = Command::new("gpg")
        .env("GNUPGHOME", &home)
        .args([
            "--batch",
            "--yes",
            "--pinentry-mode",
            "loopback",
            "--passphrase",
            "",
            "--detach-sign",
            "-u",
            "gm-a@example.org",
            "--output",
        ])
        .arg(&sig)
        .arg(&data)
        .output()
        .unwrap();
    assert!(made.status.success());
    let k = a.to_str().unwrap();
    let s = sig.to_str().unwrap();
    let (rc, out, err) = gemato_piped(
        &["openpgp-verify-detached", "-R", "-K", k, s, "-"],
        b"EAPI=8\n",
    );
    assert_eq!(rc, 0, "{out}{err}");
    let (rc, out, err) = gemato_piped(
        &["openpgp-verify-detached", "-R", "-K", k, s, "-"],
        b"EAPI=9\n",
    );
    assert_eq!(rc, 1, "{out}{err}");
}

/// An ebuild-repository-like tree for the writing commands.
fn repo_tree(name: &str) -> PathBuf {
    let t = support::scratch(name).join("repo");
    put(&t, "eclass/a.eclass", "# a\n");
    put(&t, "profiles/repo_name", "x\n");
    put(&t, "metadata/layout.conf", "masters =\n");
    put(&t, "metadata/md5-cache/app/foo-1", "EAPI=8\n");
    put(&t, "app/metadata.xml", "<pkgmetadata/>\n");
    put(&t, "app/foo/foo-1.ebuild", "EAPI=8\n");
    put(&t, "app/foo/metadata.xml", "<pkgmetadata/>\n");
    put(&t, "app/foo/files/p.patch", "patch\n");
    put(&t, "distfiles/big", "ignored");
    t
}

fn path_str(t: &Path) -> &str {
    t.to_str().unwrap()
}

fn write_cmd(cmd: &str, t: &Path, extra: &[&str]) -> (u8, String, String) {
    let mut a = vec![cmd];
    a.extend(extra);
    a.push(path_str(t));
    gemato(&a)
}

fn qm_check(t: &Path) -> (u8, String) {
    // One root per tree: tests run in parallel and `scratch` removes it.
    let name = t
        .parent()
        .and_then(|p| p.file_name())
        .map_or_else(String::new, |n| n.to_string_lossy().into_owned());
    let root = support::scratch(&format!("gm-qm-root-{name}"));
    support::repo(&root, "x");
    let (rc, out, _) = support::on(&root, &["qmanifest", "-d", "-q", path_str(t)]);
    (rc, out)
}

fn names(dir: &Path) -> Vec<String> {
    let mut v: Vec<String> = fs::read_dir(dir)
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    v.sort();
    v
}

#[test]
fn create_round_trips_for_every_profile() {
    for (profile, hashes) in [
        ("default", "SHA512"),
        ("ebuild", "BLAKE2B SHA512"),
        ("old-ebuild", "BLAKE2B SHA512"),
    ] {
        let t = repo_tree(&format!("gm-create-{profile}"));
        let (rc, out, err) = write_cmd("create", &t, &["-p", profile, "-H", hashes]);
        assert_eq!(rc, 0, "{out}{err}");
        let (rc, out, err) = verify(&t, &["-k"]);
        assert_eq!(rc, 0, "{profile}: {out}{err}");
        let (rc, out) = qm_check(&t);
        assert_eq!(rc, 0, "{profile}: {out}");
        let top = fs::read_to_string(t.join("Manifest")).unwrap();
        assert!(
            top.contains("IGNORE distfiles") == (profile != "default"),
            "{top}"
        );
        assert!(
            top.contains("distfiles/big") == (profile == "default"),
            "{top}"
        );
        match profile {
            "default" => {
                assert!(!t.join("app/foo/Manifest").exists());
                assert!(top.contains("DATA app/foo/files/p.patch"), "{top}");
            }
            "ebuild" => {
                assert!(top.contains("MANIFEST app/Manifest.gz"), "{top}");
                assert!(t.join("app/foo/Manifest.gz").is_file());
                assert!(t.join("eclass/Manifest.gz").is_file());
            }
            _ => {
                let pkg = fs::read_to_string(t.join("app/foo/Manifest")).unwrap();
                assert!(pkg.contains("EBUILD foo-1.ebuild "), "{pkg}");
                assert!(pkg.contains("MISC metadata.xml "), "{pkg}");
                assert!(pkg.contains("AUX p.patch "), "{pkg}");
                assert!(!t.join("app/foo/Manifest.gz").exists());
            }
        }
    }
}

/// gemato 20.15 requires `-H` when the profile implies no hashes:
/// `DefaultProfile.set_loader_options` changes nothing (`profile.py:17-23`),
/// and `CreateCommand.__call__` refuses a loader without hashes with
/// "--hashes must be specified if not implied by --profile"
/// (`cli.py:504-508`); `UpdateCommand.__call__` does the same
/// (`cli.py:427-431`). The ebuild profiles do supply `BLAKE2B SHA512`
/// (`profile.py:124-127`). gemato exits 1 from that runtime check; sestante
/// keeps its usage-error exit 2 (plan S8).
#[test]
fn create_and_update_require_hashes_when_the_profile_implies_none() {
    let t = repo_tree("gm-require-hashes");
    let (rc, out, err) = write_cmd("create", &t, &["-p", "default"]);
    assert_eq!(rc, 2, "{out}{err}");
    assert_eq!(
        err, "gemato: create: --hashes must be specified if not implied by --profile\n",
        "{out}{err}"
    );
    assert!(
        !t.join("Manifest").exists(),
        "refused create wrote a Manifest"
    );
    assert_eq!(
        write_cmd("create", &t, &[]).0,
        2,
        "no profile and no -H must be refused too"
    );

    // -H still supplies the set the profile would not.
    assert_eq!(
        write_cmd("create", &t, &["-p", "default", "-H", "SHA512"]).0,
        0
    );
    let (rc, out, err) = write_cmd("update", &t, &["-p", "default"]);
    assert_eq!(rc, 2, "{out}{err}");
    assert_eq!(
        err, "gemato: update: --hashes must be specified if not implied by --profile\n",
        "{out}{err}"
    );
}

/// `ebuild` and `old-ebuild` imply `BLAKE2B SHA512` in gemato 20.15
/// (`EbuildRepositoryProfile.set_loader_options`, `profile.py:124-127`;
/// `old-ebuild` inherits it at `profile.py:138`), so they need no `-H`.
#[test]
fn ebuild_profiles_imply_blake2b_and_sha512() {
    for profile in ["ebuild", "old-ebuild"] {
        let t = repo_tree(&format!("gm-imply-{profile}"));
        let (rc, out, err) = write_cmd("create", &t, &["-p", profile]);
        assert_eq!(rc, 0, "{profile}: {out}{err}");
        let top = fs::read_to_string(t.join("Manifest")).unwrap();
        assert!(top.contains("BLAKE2B "), "{profile}: {top}");
        assert!(top.contains("SHA512 "), "{profile}: {top}");
    }
}

/// gemato 20.15 takes `-j/--jobs` as an integer (`cli.py:206-209`) and rejects
/// a value below 1 with "--jobs must be positive" (`cli.py:229-232`); a
/// non-integer is argparse's "invalid int value" (`cli.py:206-207`). Both are
/// usage errors (exit 2), and the work stays serial.
#[test]
fn jobs_must_be_a_positive_integer() {
    let t = repo_tree("gm-jobs");
    for (bad, message) in [
        ("0", "--jobs must be positive"),
        ("-1", "--jobs must be positive"),
        ("abc", "argument -j/--jobs: invalid int value: 'abc'"),
    ] {
        let (rc, out, err) = write_cmd("create", &t, &["-p", "ebuild", "-j", bad]);
        assert_eq!(rc, 2, "{bad}: {out}{err}");
        assert_eq!(
            err,
            format!("gemato: create: {message}\n"),
            "{bad}: {out}{err}"
        );
    }
    assert!(
        !t.join("Manifest").exists(),
        "refused create wrote a Manifest"
    );
    let (rc, out, err) = write_cmd("update", &t, &["-p", "ebuild", "-j", "0"]);
    assert_eq!(rc, 2, "{out}{err}");
    assert_eq!(
        err, "gemato: update: --jobs must be positive\n",
        "{out}{err}"
    );
    // A positive value is accepted and the work is still serial.
    assert_eq!(write_cmd("create", &t, &["-p", "ebuild", "-j", "4"]).0, 0);
}

#[test]
fn create_round_trips_every_compression_format() {
    // gemato 20.15 takes `-C/--compress-format` (`cli.py:337-339`) and
    // `compression.py:34-43` opens `gz`, `bz2`, `xz` (FORMAT_XZ) and `lzma`
    // (FORMAT_ALONE); the suffixes come from
    // `get_potential_compressed_names` (`compression.py:109-115`). The
    // top-level Manifest is never compressed (`profile.py:69-72`).
    for (flag, file) in [
        ("gz", "Manifest.gz"),
        ("bz2", "Manifest.bz2"),
        ("xz", "Manifest.xz"),
        ("lzma", "Manifest.lzma"),
    ] {
        let t = repo_tree(&format!("gm-create-{flag}"));
        let (rc, out, err) = write_cmd("create", &t, &["-p", "ebuild", "-C", flag]);
        assert_eq!(rc, 0, "{flag}: {out}{err}");
        assert!(t.join("Manifest").is_file(), "{flag}: top not plain");
        assert!(
            t.join("app/foo").join(file).is_file(),
            "{flag}: {} missing",
            file
        );
        for stale in [
            "Manifest.gz",
            "Manifest.bz2",
            "Manifest.xz",
            "Manifest.lzma",
        ] {
            if stale != file {
                assert!(
                    !t.join("app/foo").join(stale).exists(),
                    "{flag}: stale {stale}"
                );
            }
        }
        let (rc, out, err) = verify(&t, &["-k"]);
        assert_eq!(rc, 0, "{flag}: {out}{err}");
        let (rc, out) = qm_check(&t);
        assert_eq!(rc, 0, "{flag}: {out}");
    }
}

/// `update` keeps the `-C` format's suffix on every Manifest it rewrites and
/// drops the old name (`recursiveloader.py:824-840`); the top Manifest stays
/// plain (`profile.py:69-72`).
#[test]
fn update_round_trips_every_compression_format() {
    for (flag, file) in [
        ("gz", "Manifest.gz"),
        ("bz2", "Manifest.bz2"),
        ("xz", "Manifest.xz"),
        ("lzma", "Manifest.lzma"),
    ] {
        let t = repo_tree(&format!("gm-update-{flag}"));
        assert_eq!(write_cmd("create", &t, &["-p", "ebuild", "-C", flag]).0, 0);
        fs::write(t.join("app/foo/foo-1.ebuild"), "EAPI=7\n").unwrap();
        let (rc, out, err) = write_cmd("update", &t, &["-p", "ebuild", "-C", flag]);
        assert_eq!(rc, 0, "{flag}: {out}{err}");
        assert!(t.join("app/foo").join(file).is_file(), "{flag}: {file}");
        let (rc, out, err) = verify(&t, &["-k"]);
        assert_eq!(rc, 0, "{flag}: {out}{err}");
        let (rc, out) = qm_check(&t);
        assert_eq!(rc, 0, "{flag}: {out}");
    }
}

#[test]
fn update_switches_manifest_compression_and_removes_the_old_name() {
    let t = repo_tree("gm-update-fmt");
    assert_eq!(write_cmd("create", &t, &["-p", "ebuild"]).0, 0);
    assert!(t.join("app/foo/Manifest.gz").is_file());
    fs::write(t.join("app/foo/foo-1.ebuild"), "EAPI=7\n").unwrap();
    let (rc, out, err) = write_cmd("update", &t, &["-p", "ebuild", "-C", "xz"]);
    assert_eq!(rc, 0, "{out}{err}");
    assert!(t.join("app/foo/Manifest.xz").is_file());
    assert!(!t.join("app/foo/Manifest.gz").exists(), "old copy left");
    assert!(t.join("Manifest").is_file(), "top Manifest compressed");
    let (rc, out, err) = verify(&t, &["-k"]);
    assert_eq!(rc, 0, "{out}{err}");
    let (rc, out) = qm_check(&t);
    assert_eq!(rc, 0, "{out}");
}

/// gemato 20.15 `profile.py:157-170` keeps a package Manifest of the
/// `old-ebuild` profile uncompressed whatever the format; the top Manifest is
/// plain too (`profile.py:69-72`).
#[test]
fn old_ebuild_keeps_package_manifests_plain_for_every_format() {
    for (flag, file) in [
        ("bz2", "Manifest.bz2"),
        ("xz", "Manifest.xz"),
        ("lzma", "Manifest.lzma"),
    ] {
        let t = repo_tree(&format!("gm-old-{flag}"));
        let (rc, out, err) = write_cmd("create", &t, &["-p", "old-ebuild", "-C", flag]);
        assert_eq!(rc, 0, "{flag}: {out}{err}");
        assert!(t.join("app/foo/Manifest").is_file(), "{flag}: package");
        assert!(!t.join("app/foo").join(file).exists(), "{flag}: compressed");
        assert!(t.join("Manifest").is_file(), "{flag}: top");
        assert_eq!(verify(&t, &["-k"]).0, 0, "{flag}");
        assert_eq!(qm_check(&t).0, 0, "{flag}");
    }
}

#[test]
fn create_is_deterministic_and_atomic() {
    let t = repo_tree("gm-create-det");
    assert_eq!(write_cmd("create", &t, &["-p", "ebuild"]).0, 0);
    let first = fs::read(t.join("app/foo/Manifest.gz")).unwrap();
    let top = fs::read(t.join("Manifest")).unwrap();
    assert_eq!(write_cmd("create", &t, &["-p", "ebuild"]).0, 0);
    assert_eq!(fs::read(t.join("app/foo/Manifest.gz")).unwrap(), first);
    assert_eq!(fs::read(t.join("Manifest")).unwrap(), top);
    for d in ["", "app", "app/foo", "eclass"] {
        assert!(names(&t.join(d)).iter().all(|n| !n.contains(".tmp")), "{d}");
    }
    // xz, bzip2 and lzma store no timestamp, so a second run sees the same
    // bytes and leaves the files alone.
    for (flag, file) in [
        ("bz2", "Manifest.bz2"),
        ("xz", "Manifest.xz"),
        ("lzma", "Manifest.lzma"),
    ] {
        let t = repo_tree(&format!("gm-create-det-{flag}"));
        assert_eq!(write_cmd("create", &t, &["-p", "ebuild", "-C", flag]).0, 0);
        let first = fs::read(t.join("app/foo").join(file)).unwrap();
        assert_eq!(write_cmd("create", &t, &["-p", "ebuild", "-C", flag]).0, 0);
        assert_eq!(
            fs::read(t.join("app/foo").join(file)).unwrap(),
            first,
            "{flag}"
        );
    }
}

#[test]
fn create_keeps_dist_lines_and_touches_nothing_outside() {
    let t = repo_tree("gm-create-dist");
    let outside = t.parent().unwrap().join("outside");
    put(&outside, "secret.txt", "s");
    std::os::unix::fs::symlink(&outside, t.join("eclass/link")).unwrap();
    put(
        &t,
        "app/foo/Manifest",
        &format!("DIST foo-1.tar.xz {}\n", sums("tarball")),
    );
    let before = names(&outside);
    assert_eq!(write_cmd("create", &t, &["-p", "ebuild"]).0, 0);
    assert_eq!(names(&outside), before);
    assert_eq!(names(t.parent().unwrap()), ["outside", "repo"]);
    let (rc, out, _) = gemato(&["hash", "-H", "SHA512", "/dev/null"]);
    assert_eq!(rc, 0, "{out}");
    let gz = fs::read(t.join("app/foo/Manifest.gz")).unwrap();
    assert!(!t.join("app/foo/Manifest").exists());
    let mut text = Vec::new();
    std::io::Read::read_to_end(&mut flate2::read::MultiGzDecoder::new(&gz[..]), &mut text).unwrap();
    assert!(
        String::from_utf8(text)
            .unwrap()
            .contains("DIST foo-1.tar.xz "),
        "DIST lost"
    );
    assert_eq!(verify(&t, &["-k"]).0, 0);
}

#[test]
fn gemato_create_matches_shared_writer_bytes() {
    // Same shape as the S0 `before.txt` ebuild-profile captures
    // (BLAKE2B+SHA512, DIST lines kept, nested Manifests gzipped): every
    // Manifest byte below is rendered again through
    // `portage_fetch::manifest_write`, so any divergence between the two
    // writers fails here.
    use portage_fetch::manifest_write as shared;
    let t = repo_tree("gm-shared-writer");
    // Two distfiles, kept from the pre-existing package Manifest.
    let dist_line = |name: &str, body: &str| {
        let b = body.as_bytes();
        let pairs: Vec<(String, String)> = ["BLAKE2B", "SHA512"]
            .iter()
            .map(|n| (n.to_string(), bytes_hex_digest(b, n).unwrap()))
            .collect();
        format!(
            "{}\n",
            shared::entry_line("DIST", name, b.len() as u64, &pairs)
        )
    };
    let (d1, d2) = (
        dist_line("one.tar.xz", "one"),
        dist_line("two.tar.xz", "two"),
    );
    put(&t, "app/foo/Manifest", &format!("{d1}{d2}"));
    let (rc, out, err) = write_cmd("create", &t, &["-p", "ebuild", "-H", "BLAKE2B SHA512"]);
    assert_eq!(rc, 0, "{out}{err}");

    // The tree names no hashes, so the shared reader falls back.
    assert_eq!(
        shared::layout_hashes(&t),
        vec!["BLAKE2B".to_string(), "SHA512".to_string()]
    );
    let hashes = vec!["BLAKE2B".to_string(), "SHA512".to_string()];

    // Every DATA line of the package Manifest, re-rendered by the shared writer.
    let data_line = |local: &str| {
        let full = t.join("app/foo").join(local);
        let d = shared::hash_file(&full, &hashes).unwrap();
        let mut pairs: Vec<(String, String)> = d.hashes.into_iter().collect();
        pairs.sort();
        format!("{}\n", shared::entry_line("DATA", local, d.size, &pairs))
    };
    let mut data: Vec<String> = ["foo-1.ebuild", "metadata.xml", "files/p.patch"]
        .iter()
        .map(|n| data_line(n))
        .collect();
    data.sort();
    let mut dist = vec![d1, d2];
    dist.sort();
    let expected: String = data.into_iter().chain(dist).collect();
    let gz = fs::read(t.join("app/foo/Manifest.gz")).unwrap();
    let mut text = Vec::new();
    std::io::Read::read_to_end(&mut flate2::read::MultiGzDecoder::new(&gz[..]), &mut text).unwrap();
    assert_eq!(String::from_utf8(text).unwrap(), expected);

    // The parent Manifest lists the package Manifest through the shared
    // writer too (`app`, not the top: each Manifest lists its own children).
    let d = shared::hash_file(&t.join("app/foo/Manifest.gz"), &hashes).unwrap();
    let mut pairs: Vec<(String, String)> = d.hashes.into_iter().collect();
    pairs.sort();
    let line = format!(
        "{}\n",
        shared::entry_line("MANIFEST", "foo/Manifest.gz", d.size, &pairs)
    );
    let gz = fs::read(t.join("app/Manifest.gz")).unwrap();
    let mut app_text = Vec::new();
    std::io::Read::read_to_end(
        &mut flate2::read::MultiGzDecoder::new(&gz[..]),
        &mut app_text,
    )
    .unwrap();
    let app_text = String::from_utf8(app_text).unwrap();
    assert!(app_text.contains(&line), "{app_text}");
    assert_eq!(verify(&t, &["-k"]).0, 0);
}

#[test]
fn update_after_change_add_and_remove() {
    let t = repo_tree("gm-update");
    assert_eq!(write_cmd("create", &t, &["-p", "ebuild"]).0, 0);
    let eclass = fs::read(t.join("eclass/Manifest.gz")).unwrap();
    fs::write(t.join("app/foo/foo-1.ebuild"), "EAPI=7\n").unwrap();
    put(&t, "app/foo/foo-2.ebuild", "EAPI=8\n");
    fs::remove_file(t.join("app/foo/files/p.patch")).unwrap();
    put(&t, "app/bar/bar-1.ebuild", "EAPI=8\n");
    assert_eq!(verify(&t, &["-k"]).0, 1);
    let (rc, out, err) = write_cmd("update", &t, &["-p", "ebuild"]);
    assert_eq!(rc, 0, "{out}{err}");
    let (rc, out, err) = verify(&t, &["-k"]);
    assert_eq!(rc, 0, "{out}{err}");
    assert_eq!(qm_check(&t).0, 0);
    assert_eq!(fs::read(t.join("eclass/Manifest.gz")).unwrap(), eclass);
    assert!(t.join("app/bar/Manifest.gz").is_file() || t.join("app/bar/Manifest").is_file());
    let (_, json, _) = write_cmd("update", &t, &["-p", "ebuild", "--json"]);
    assert!(json.contains("\"manifests_written\":0"), "{json}");
}

#[test]
fn update_removes_a_file_listed_by_a_default_tree() {
    let t = repo_tree("gm-update-default");
    assert_eq!(write_cmd("create", &t, &["-H", "SHA512"]).0, 0);
    fs::remove_file(t.join("eclass/a.eclass")).unwrap();
    put(&t, "new/file", "n");
    assert_eq!(write_cmd("update", &t, &["-H", "SHA512"]).0, 0);
    let top = fs::read_to_string(t.join("Manifest")).unwrap();
    assert!(
        top.contains("DATA new/file ") && !top.contains("a.eclass"),
        "{top}"
    );
    assert_eq!(verify(&t, &["-k"]).0, 0);
}

#[test]
fn incremental_update_reuses_hashes_of_old_files() {
    let t = repo_tree("gm-incr");
    assert_eq!(write_cmd("create", &t, &["-p", "ebuild", "-t"]).0, 0);
    assert!(
        fs::read_to_string(t.join("Manifest"))
            .unwrap()
            .contains("TIMESTAMP ")
    );
    let (rc, json, err) = write_cmd("update", &t, &["-p", "ebuild", "-i", "--json"]);
    assert_eq!(rc, 0, "{json}{err}");
    assert!(json.contains("\"files_hashed\":0"), "{json}");
    let f = fs::File::options()
        .write(true)
        .open(t.join("eclass/a.eclass"))
        .unwrap();
    fs::write(t.join("eclass/a.eclass"), "# b\n").unwrap();
    f.set_modified(std::time::SystemTime::now() + std::time::Duration::from_secs(7200))
        .unwrap();
    let (rc, json, err) = write_cmd("update", &t, &["-p", "ebuild", "-i", "--json"]);
    assert_eq!(rc, 0, "{json}{err}");
    assert!(json.contains("\"files_hashed\":1"), "{json}");
    assert_eq!(verify(&t, &["-k"]).0, 0);
    // No TIMESTAMP, no -i.
    let u = repo_tree("gm-incr-none");
    assert_eq!(write_cmd("create", &u, &["-p", "ebuild"]).0, 0);
    assert_eq!(write_cmd("update", &u, &["-p", "ebuild", "-i"]).0, 2);
}

#[test]
fn bad_calls_are_refused_and_write_nothing() {
    let t = repo_tree("gm-bad");
    assert_eq!(write_cmd("create", &t, &[]).0, 2);
    assert_eq!(write_cmd("create", &t, &["-p", "nope"]).0, 2);
    assert_eq!(write_cmd("create", &t, &["-p", "ebuild", "-i"]).0, 2);
    assert_eq!(
        write_cmd("create", &t, &["-p", "ebuild", "-s", "-H", "MD5"]).0,
        2
    );
    assert_eq!(write_cmd("create", &t, &["-p", "ebuild", "-C", "zip"]).0, 2);
    assert_eq!(write_cmd("update", &t, &["-p", "ebuild"]).0, 2);
    assert!(!t.join("Manifest").exists());
    assert_eq!(write_cmd("create", &t, &["-p", "ebuild"]).0, 0);
    let sub = t.join("app");
    let (rc, _, err) = write_cmd("update", &sub, &["-p", "ebuild"]);
    assert_eq!(rc, 2);
    assert!(err.contains("below the top-level Manifest"), "{err}");
    put(&t, "app/Manifest", "garbage line\n");
    let (rc, _, err) = write_cmd("update", &t, &["-p", "ebuild"]);
    assert_eq!(rc, 2, "{err}");
    assert!(err.contains("syntax error"), "{err}");
}

#[test]
fn create_signs_the_top_manifest_with_the_named_key() {
    if !have_gpg() {
        return;
    }
    let t = repo_tree("gm-sign");
    let home = support::scratch("gm-sign-home");
    let _agent = support::GpgAgent::of(&home);
    let g = |args: &[&str]| {
        Command::new("gpg")
            .env("GNUPGHOME", &home)
            .args([
                "--batch",
                "--yes",
                "--pinentry-mode",
                "loopback",
                "--passphrase",
                "",
            ])
            .args(args)
            .output()
            .unwrap()
    };
    fs::set_permissions(&home, std::os::unix::fs::PermissionsExt::from_mode(0o700)).unwrap();
    let made = g(&[
        "--quick-generate-key",
        "gm@example.org",
        "ed25519",
        "sign",
        "1d",
    ]);
    if !made.status.success() {
        return;
    }
    let keys = home.join("keys.asc");
    let exported = g(&["--armor", "--export", "gm@example.org"]);
    assert!(
        exported.status.success(),
        "gpg export failed: {}",
        String::from_utf8_lossy(&exported.stderr)
    );
    assert!(!exported.stdout.is_empty(), "gpg export produced no key");
    fs::write(&keys, exported.stdout).unwrap();
    let run = |extra: &[&str]| {
        Command::new(env!("CARGO_BIN_EXE_sestante"))
            .env("GNUPGHOME", &home)
            .args(["gemato", "create", "-p", "ebuild"])
            .args(extra)
            .arg(&t)
            .output()
            .unwrap()
    };
    let o = run(&["-s", "-k", "gm@example.org"]);
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    assert!(
        fs::read_to_string(t.join("Manifest"))
            .unwrap()
            .starts_with("-----BEGIN PGP SIGNED MESSAGE-----")
    );
    let (rc, out, err) = verify(&t, &["-R", "-s", "-k", "-K", keys.to_str().unwrap()]);
    assert_eq!(rc, 0, "{out}{err}");
    // An update without -s keeps the signature the tree came with.
    let o = Command::new(env!("CARGO_BIN_EXE_sestante"))
        .env("GNUPGHOME", &home)
        .args(["gemato", "update", "-p", "ebuild"])
        .arg(&t)
        .output()
        .unwrap();
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    assert!(!String::from_utf8_lossy(&o.stderr).contains("was signed"));
    assert!(
        fs::read_to_string(t.join("Manifest"))
            .unwrap()
            .starts_with("-----BEGIN PGP SIGNED MESSAGE-----")
    );
}

/// Generates a throwaway signing key without a passphrase in `home`.
fn throwaway_key(home: &Path, uid: &str) -> bool {
    fs::set_permissions(home, std::os::unix::fs::PermissionsExt::from_mode(0o700)).unwrap();
    Command::new("gpg")
        .env("GNUPGHOME", home)
        .args([
            "--batch",
            "--yes",
            "--pinentry-mode",
            "loopback",
            "--passphrase",
            "",
            "--quick-generate-key",
            uid,
            "ed25519",
            "sign",
            "1d",
        ])
        .output()
        .is_ok_and(|o| o.status.success())
}

fn gpg_in(home: &Path, args: &[&str]) -> std::process::Output {
    Command::new("gpg")
        .env("GNUPGHOME", home)
        .args(args)
        .output()
        .unwrap()
}

/// gemato 20.15 `BaseOpenPGPMixin` takes `-K/--openpgp-key` on `create` and
/// `update` too (`cli.py:97-123`) and builds an isolated keyring from it; the
/// throwaway keyring is then what signs the top Manifest
/// (`recursiveloader.py:406-409`). The secret key must be present, because
/// signing happens inside that isolated environment.
#[test]
fn create_signs_with_the_k_key_ring() {
    if !have_gpg() {
        return;
    }
    let key_home = support::scratch("gm-t4-key-home");
    let _key_agent = support::GpgAgent::of(&key_home);
    if !throwaway_key(&key_home, "gm-t4-key@example.org") {
        return;
    }
    let secret = key_home.join("secret.asc");
    fs::write(
        &secret,
        gpg_in(
            &key_home,
            &["--armor", "--export-secret-keys", "gm-t4-key@example.org"],
        )
        .stdout,
    )
    .unwrap();
    let public = key_home.join("public.asc");
    fs::write(
        &public,
        gpg_in(&key_home, &["--armor", "--export", "gm-t4-key@example.org"]).stdout,
    )
    .unwrap();

    let t = repo_tree("gm-t4-create");
    let signing_home = support::scratch("gm-t4-create-home");
    let _signing_agent = support::GpgAgent::of(&signing_home);
    fs::set_permissions(
        &signing_home,
        std::os::unix::fs::PermissionsExt::from_mode(0o700),
    )
    .unwrap();
    let (rc, out, err) = gemato_as(
        &[
            "create",
            "-p",
            "ebuild",
            "-s",
            "-K",
            secret.to_str().unwrap(),
            path_str(&t),
        ],
        &[("GNUPGHOME", signing_home.to_str().unwrap())],
    );
    assert_eq!(rc, 0, "{out}{err}");
    assert!(
        fs::read_to_string(t.join("Manifest"))
            .unwrap()
            .starts_with("-----BEGIN PGP SIGNED MESSAGE-----")
    );

    let verify_home = support::scratch("gm-t4-verify-home");
    let _verify_agent = support::GpgAgent::of(&verify_home);
    fs::set_permissions(
        &verify_home,
        std::os::unix::fs::PermissionsExt::from_mode(0o700),
    )
    .unwrap();
    let (rc, out, err) = gemato_as(
        &[
            "verify",
            "-R",
            "-s",
            "-K",
            public.to_str().unwrap(),
            path_str(&t),
        ],
        &[("GNUPGHOME", verify_home.to_str().unwrap())],
    );
    assert_eq!(rc, 0, "{out}{err}");
}

/// gemato 20.15 `-k/--openpgp-id` only names a key (`cli.py:334-353`); it is
/// not tied to `-s`, so `create -k ID` without signing is accepted and the
/// top Manifest stays unsigned.
#[test]
fn k_without_s_is_not_a_usage_error() {
    let t = repo_tree("gm-t4-k-alone");
    let (rc, out, err) = write_cmd("create", &t, &["-p", "ebuild", "-k", "gm@example.org"]);
    assert_eq!(rc, 0, "{out}{err}");
    assert!(
        !fs::read_to_string(t.join("Manifest"))
            .unwrap()
            .contains("PGP")
    );
}

/// `-S/--no-sign` only turns signing off; it is not the old "signature is
/// gone" warning gemato 20.15 prints when a signed tree is updated without
/// `-s` (`manifest.py:464-476`, `cli.py:354-362`).
#[test]
fn update_dash_s_prints_no_warning() {
    if !have_gpg() {
        return;
    }
    let home = support::scratch("gm-t4-S-home");
    let _agent = support::GpgAgent::of(&home);
    if !throwaway_key(&home, "gm-t4-S@example.org") {
        return;
    }
    let t = repo_tree("gm-t4-S");
    let (rc, out, err) = gemato_as(
        &[
            "create",
            "-p",
            "ebuild",
            "-s",
            "-k",
            "gm-t4-S@example.org",
            path_str(&t),
        ],
        &[("GNUPGHOME", home.to_str().unwrap())],
    );
    assert_eq!(rc, 0, "{out}{err}");
    assert!(
        fs::read_to_string(t.join("Manifest"))
            .unwrap()
            .starts_with("-----BEGIN PGP SIGNED MESSAGE-----")
    );
    let (rc, out, err) = gemato_as(
        &["update", "-p", "ebuild", "-S", path_str(&t)],
        &[("GNUPGHOME", home.to_str().unwrap())],
    );
    assert_eq!(rc, 0, "{out}{err}");
    assert!(!err.contains("was signed"), "{err}");
    assert!(
        !fs::read_to_string(t.join("Manifest"))
            .unwrap()
            .contains("PGP")
    );
}

/// Every `Manifest*` file under `t`, with its bytes, sorted by path.
fn manifest_snapshot(t: &Path) -> Vec<(PathBuf, Vec<u8>)> {
    fn walk(dir: &Path, out: &mut Vec<(PathBuf, Vec<u8>)>) {
        let mut entries: Vec<_> = fs::read_dir(dir).unwrap().flatten().collect();
        entries.sort_by_key(std::fs::DirEntry::file_name);
        for e in entries {
            let p = e.path();
            if p.is_dir() {
                walk(&p, out);
            } else if e.file_name().to_string_lossy().starts_with("Manifest") {
                out.push((p.clone(), fs::read(&p).unwrap()));
            }
        }
    }
    let mut v = Vec::new();
    walk(t, &mut v);
    v
}

/// gemato 20.15 `Manifest.dump(sign_openpgp=None)` keeps the signature a
/// Manifest came with (`manifest.py:457-476`), so `update` without `-s` or
/// `-S` refreshes the bytes and signs the top Manifest again.
#[test]
fn update_keeps_the_signature() {
    if !have_gpg() {
        return;
    }
    let home = support::scratch("gm-t5-keep-home");
    let _agent = support::GpgAgent::of(&home);
    if !throwaway_key(&home, "gm-t5-keep@example.org") {
        return;
    }
    let public = home.join("public.asc");
    fs::write(
        &public,
        gpg_in(&home, &["--armor", "--export", "gm-t5-keep@example.org"]).stdout,
    )
    .unwrap();
    let t = repo_tree("gm-t5-keep");
    let (rc, out, err) = gemato_as(
        &[
            "create",
            "-p",
            "ebuild",
            "-s",
            "-k",
            "gm-t5-keep@example.org",
            path_str(&t),
        ],
        &[("GNUPGHOME", home.to_str().unwrap())],
    );
    assert_eq!(rc, 0, "{out}{err}");
    fs::write(t.join("app/foo/foo-1.ebuild"), "EAPI=7\n").unwrap();
    let (rc, out, err) = gemato_as(
        &["update", "-p", "ebuild", path_str(&t)],
        &[("GNUPGHOME", home.to_str().unwrap())],
    );
    assert_eq!(rc, 0, "{out}{err}");
    assert!(
        fs::read_to_string(t.join("Manifest"))
            .unwrap()
            .starts_with("-----BEGIN PGP SIGNED MESSAGE-----")
    );
    let verify_home = support::scratch("gm-t5-keep-verify");
    let _vagent = support::GpgAgent::of(&verify_home);
    fs::set_permissions(
        &verify_home,
        std::os::unix::fs::PermissionsExt::from_mode(0o700),
    )
    .unwrap();
    let (rc, out, err) = gemato_as(
        &[
            "verify",
            "-R",
            "-s",
            "-K",
            public.to_str().unwrap(),
            path_str(&t),
        ],
        &[("GNUPGHOME", verify_home.to_str().unwrap())],
    );
    assert_eq!(rc, 0, "{out}{err}");
}

/// The same `manifest.py:457-476` default for `create`: a signed tree that is
/// created again keeps its signature.
#[test]
fn create_over_a_signed_tree_resigns() {
    if !have_gpg() {
        return;
    }
    let home = support::scratch("gm-t5-resign-home");
    let _agent = support::GpgAgent::of(&home);
    if !throwaway_key(&home, "gm-t5-resign@example.org") {
        return;
    }
    let t = repo_tree("gm-t5-resign");
    let (rc, out, err) = gemato_as(
        &[
            "create",
            "-p",
            "ebuild",
            "-s",
            "-k",
            "gm-t5-resign@example.org",
            path_str(&t),
        ],
        &[("GNUPGHOME", home.to_str().unwrap())],
    );
    assert_eq!(rc, 0, "{out}{err}");
    let before = fs::read_to_string(t.join("Manifest")).unwrap();
    fs::write(t.join("app/foo/foo-1.ebuild"), "EAPI=7\n").unwrap();
    let (rc, out, err) = gemato_as(
        &["create", "-p", "ebuild", path_str(&t)],
        &[("GNUPGHOME", home.to_str().unwrap())],
    );
    assert_eq!(rc, 0, "{out}{err}");
    let after = fs::read_to_string(t.join("Manifest")).unwrap();
    assert!(
        after.starts_with("-----BEGIN PGP SIGNED MESSAGE-----"),
        "{after}"
    );
    assert_ne!(before, after, "create did not rewrite the signed Manifest");
}

/// `-S/--no-sign` is the only way a signed tree loses its signature
/// (`cli.py:354-362`); the run says that the signature was dropped.
#[test]
fn update_dash_s_drops_it_and_says_so() {
    if !have_gpg() {
        return;
    }
    let home = support::scratch("gm-t5-drop-home");
    let _agent = support::GpgAgent::of(&home);
    if !throwaway_key(&home, "gm-t5-drop@example.org") {
        return;
    }
    let t = repo_tree("gm-t5-drop");
    let (rc, out, err) = gemato_as(
        &[
            "create",
            "-p",
            "ebuild",
            "-s",
            "-k",
            "gm-t5-drop@example.org",
            path_str(&t),
        ],
        &[("GNUPGHOME", home.to_str().unwrap())],
    );
    assert_eq!(rc, 0, "{out}{err}");
    let (rc, out, err) = gemato_as(
        &["update", "-p", "ebuild", "-S", path_str(&t)],
        &[("GNUPGHOME", home.to_str().unwrap())],
    );
    assert_eq!(rc, 0, "{out}{err}");
    assert!(err.contains("dropped"), "{err}");
    assert!(
        !fs::read_to_string(t.join("Manifest"))
            .unwrap()
            .contains("PGP")
    );
}

/// A signing failure must leave every Manifest as it was: gemato's loader
/// dumps into memory and only then writes (`recursiveloader.py:395-419`).
#[test]
fn signing_failure_writes_nothing() {
    if !have_gpg() {
        return;
    }
    let home = support::scratch("gm-t5-fail-home");
    let _agent = support::GpgAgent::of(&home);
    if !throwaway_key(&home, "gm-t5-fail@example.org") {
        return;
    }
    let t = repo_tree("gm-t5-fail");
    let (rc, out, err) = gemato_as(
        &[
            "create",
            "-p",
            "ebuild",
            "-s",
            "-k",
            "gm-t5-fail@example.org",
            path_str(&t),
        ],
        &[("GNUPGHOME", home.to_str().unwrap())],
    );
    assert_eq!(rc, 0, "{out}{err}");
    fs::write(t.join("app/foo/foo-1.ebuild"), "EAPI=7\n").unwrap();
    let before = manifest_snapshot(&t);
    let (rc, _, err) = gemato_as(
        &["update", "-p", "ebuild", path_str(&t)],
        &[
            ("GNUPGHOME", home.to_str().unwrap()),
            ("GNUPG", "/nonexistent/gpg"),
        ],
    );
    assert_ne!(rc, 0, "{err}");
    assert_eq!(manifest_snapshot(&t), before, "a failed sign wrote files");
}

/// An unsigned tree stays unsigned through the default `Keep` (`-s` absent):
/// `manifest.py:457-476` signs only what was signed before.
#[test]
fn unsigned_tree_stays_unsigned() {
    let t = repo_tree("gm-t5-unsigned");
    assert_eq!(write_cmd("create", &t, &["-p", "ebuild"]).0, 0);
    fs::write(t.join("app/foo/foo-1.ebuild"), "EAPI=7\n").unwrap();
    assert_eq!(write_cmd("update", &t, &["-p", "ebuild"]).0, 0);
    assert!(
        !fs::read_to_string(t.join("Manifest"))
            .unwrap()
            .contains("PGP")
    );
}

/// Copies the two stub programs into a scratch directory that becomes the
/// child's whole `PATH`.
fn stub_tools(name: &str) -> PathBuf {
    let d = support::scratch(&format!("gm-stub-{name}"));
    for n in ["curl", "gpg"] {
        let src = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests/data/gemato-stubs")
            .join(n);
        // A link, not a copy: executing a file just written can fail with
        // ETXTBSY while another test thread is spawning a process.
        std::os::unix::fs::symlink(src, d.join(n)).unwrap();
    }
    d
}

/// Runs `gemato` with only the stub tools on `PATH` and the given scenario
/// variables.
fn run_stub(args: &[&str], tools: &Path, vars: &[(&str, String)]) -> (u8, String, String) {
    let path = format!("{}:/usr/bin:/bin", tools.display());
    let mut envs: Vec<(&str, &str)> = vec![("PATH", &path)];
    envs.extend(vars.iter().map(|(k, v)| (*k, v.as_str())));
    gemato_as(args, &envs)
}

fn log_text(p: &Path) -> String {
    fs::read_to_string(p).unwrap_or_default()
}

/// A `gpg --with-colons` listing with one primary key per pair.
fn key_listing(keys: &[(&str, &str)]) -> String {
    let mut s = String::new();
    for (fpr, uid) in keys {
        s.push_str("pub:u:255:22:KEYID:0:0::u:::scSC:::::ed25519:::0:\n");
        s.push_str(&format!("fpr:::::::::{fpr}:\n"));
        s.push_str(&format!("uid:u::::0::HASH::{uid}::::::::::0:\n"));
    }
    s
}

const FPR1: &str = "1111111111111111111111111111111111111111";
const FPR2: &str = "2222222222222222222222222222222222222222";

/// gemato 20.15 `get_wkd_url` (`openpgp.py:119-126`): the URL algorithm is
/// unit-tested in `refresh.rs`; the behaviour below is the network path.
#[test]
fn wkd_finding_every_key_skips_the_keyserver() {
    let tools = stub_tools("wkd-all");
    let work = support::scratch("gm-t6-wkd-all");
    let log = work.join("log");
    let keys = work.join("keys");
    fs::write(&keys, key_listing(&[(FPR1, "Joe <joe@example.org>")])).unwrap();
    let import = work.join("import");
    fs::write(&import, format!("{FPR1}\n")).unwrap();
    let keyfile = work.join("keys.asc");
    fs::write(&keyfile, "keys").unwrap();
    let t = tree("gm-t6-wkd-all-tree");
    let (rc, out, err) = run_stub(
        &["verify", "-K", keyfile.to_str().unwrap(), path_str(&t)],
        &tools,
        &[
            ("GEMATO_STUB_LOG", log.to_str().unwrap().into()),
            ("GEMATO_STUB_KEYS", keys.to_str().unwrap().into()),
            ("GEMATO_STUB_IMPORT_OK", import.to_str().unwrap().into()),
        ],
    );
    assert_eq!(rc, 0, "{out}{err}");
    let log = log_text(&log);
    assert!(log.contains("curl "), "{log}");
    assert!(!log.contains("--refresh-keys"), "{log}");
}

/// A key WKD did not return sends the refresh to the keyserver
/// (`openpgp.py:770-775`, `:806-813`).
#[test]
fn wkd_missing_a_key_falls_back_to_the_keyserver() {
    let tools = stub_tools("wkd-missing");
    let work = support::scratch("gm-t6-wkd-missing");
    let log = work.join("log");
    let keys = work.join("keys");
    fs::write(
        &keys,
        key_listing(&[
            (FPR1, "Joe <joe@example.org>"),
            (FPR2, "Ann <ann@example.org>"),
        ]),
    )
    .unwrap();
    let import = work.join("import");
    fs::write(&import, format!("{FPR1}\n")).unwrap();
    let refresh = work.join("refresh");
    fs::write(&refresh, format!("{FPR1}\n{FPR2}\n")).unwrap();
    let keyfile = work.join("keys.asc");
    fs::write(&keyfile, "keys").unwrap();
    let t = tree("gm-t6-wkd-missing-tree");
    let (rc, out, err) = run_stub(
        &["verify", "-K", keyfile.to_str().unwrap(), path_str(&t)],
        &tools,
        &[
            ("GEMATO_STUB_LOG", log.to_str().unwrap().into()),
            ("GEMATO_STUB_KEYS", keys.to_str().unwrap().into()),
            ("GEMATO_STUB_IMPORT_OK", import.to_str().unwrap().into()),
            ("GEMATO_STUB_REFRESH_OK", refresh.to_str().unwrap().into()),
        ],
    );
    assert_eq!(rc, 0, "{out}{err}");
    assert!(
        log_text(&log).contains("--refresh-keys"),
        "{}",
        log_text(&log)
    );
}

/// `-R/--no-refresh-keys` disables the refresh entirely (`cli.py:156-160`).
#[test]
fn dash_r_skips_refresh() {
    let tools = stub_tools("dash-r");
    let work = support::scratch("gm-t6-dash-r");
    let log = work.join("log");
    let keys = work.join("keys");
    fs::write(&keys, key_listing(&[(FPR1, "Joe <joe@example.org>")])).unwrap();
    let keyfile = work.join("keys.asc");
    fs::write(&keyfile, "keys").unwrap();
    let t = tree("gm-t6-dash-r-tree");
    let (rc, out, err) = run_stub(
        &[
            "verify",
            "-R",
            "-K",
            keyfile.to_str().unwrap(),
            path_str(&t),
        ],
        &tools,
        &[
            ("GEMATO_STUB_LOG", log.to_str().unwrap().into()),
            ("GEMATO_STUB_KEYS", keys.to_str().unwrap().into()),
        ],
    );
    assert_eq!(rc, 0, "{out}{err}");
    let log = log_text(&log);
    assert!(!log.contains("curl "), "{log}");
    assert!(!log.contains("--refresh-keys"), "{log}");
}

/// `-W/--no-wkd` skips WKD and goes straight to the keyserver
/// (`cli.py:161-165`, `openpgp.py:810-813`).
#[test]
fn dash_w_goes_straight_to_the_keyserver() {
    let tools = stub_tools("dash-w");
    let work = support::scratch("gm-t6-dash-w");
    let log = work.join("log");
    let keys = work.join("keys");
    fs::write(&keys, key_listing(&[(FPR1, "Joe <joe@example.org>")])).unwrap();
    let refresh = work.join("refresh");
    fs::write(&refresh, format!("{FPR1}\n")).unwrap();
    let keyfile = work.join("keys.asc");
    fs::write(&keyfile, "keys").unwrap();
    let t = tree("gm-t6-dash-w-tree");
    let (rc, out, err) = run_stub(
        &[
            "verify",
            "-W",
            "-K",
            keyfile.to_str().unwrap(),
            path_str(&t),
        ],
        &tools,
        &[
            ("GEMATO_STUB_LOG", log.to_str().unwrap().into()),
            ("GEMATO_STUB_KEYS", keys.to_str().unwrap().into()),
            ("GEMATO_STUB_REFRESH_OK", refresh.to_str().unwrap().into()),
        ],
    );
    assert_eq!(rc, 0, "{out}{err}");
    let log = log_text(&log);
    assert!(!log.contains("curl "), "{log}");
    assert!(log.contains("--refresh-keys"), "{log}");
}

/// `--keyserver` reaches gpg's refresh command (`openpgp.py:779-787`).
#[test]
fn keyserver_option_reaches_gpg() {
    let tools = stub_tools("keyserver");
    let work = support::scratch("gm-t6-keyserver");
    let log = work.join("log");
    let keys = work.join("keys");
    fs::write(&keys, key_listing(&[(FPR1, "Joe <joe@example.org>")])).unwrap();
    let refresh = work.join("refresh");
    fs::write(&refresh, format!("{FPR1}\n")).unwrap();
    let keyfile = work.join("keys.asc");
    fs::write(&keyfile, "keys").unwrap();
    let t = tree("gm-t6-keyserver-tree");
    let (rc, out, err) = run_stub(
        &[
            "verify",
            "-W",
            "--keyserver",
            "hkps://keys.example",
            "-K",
            keyfile.to_str().unwrap(),
            path_str(&t),
        ],
        &tools,
        &[
            ("GEMATO_STUB_LOG", log.to_str().unwrap().into()),
            ("GEMATO_STUB_KEYS", keys.to_str().unwrap().into()),
            ("GEMATO_STUB_REFRESH_OK", refresh.to_str().unwrap().into()),
        ],
    );
    assert_eq!(rc, 0, "{out}{err}");
    assert!(
        log_text(&log).contains("--keyserver hkps://keys.example"),
        "{}",
        log_text(&log)
    );
}

/// `--proxy` is curl's `--proxy` for WKD and gpg's `http_proxy` environment
/// for the keyserver (`openpgp.py:820-826`).
#[test]
fn proxy_reaches_curl_and_gpg_as_http_proxy() {
    let tools = stub_tools("proxy");
    let work = support::scratch("gm-t6-proxy");
    let log = work.join("log");
    let keys = work.join("keys");
    fs::write(
        &keys,
        key_listing(&[
            (FPR1, "Joe <joe@example.org>"),
            (FPR2, "Ann <ann@example.org>"),
        ]),
    )
    .unwrap();
    let import = work.join("import");
    fs::write(&import, "").unwrap();
    let refresh = work.join("refresh");
    fs::write(&refresh, format!("{FPR1}\n{FPR2}\n")).unwrap();
    let keyfile = work.join("keys.asc");
    fs::write(&keyfile, "keys").unwrap();
    let t = tree("gm-t6-proxy-tree");
    let (rc, out, err) = run_stub(
        &[
            "verify",
            "--proxy",
            "http://proxy.example:3128",
            "-K",
            keyfile.to_str().unwrap(),
            path_str(&t),
        ],
        &tools,
        &[
            ("GEMATO_STUB_LOG", log.to_str().unwrap().into()),
            ("GEMATO_STUB_KEYS", keys.to_str().unwrap().into()),
            ("GEMATO_STUB_IMPORT_OK", import.to_str().unwrap().into()),
            ("GEMATO_STUB_REFRESH_OK", refresh.to_str().unwrap().into()),
        ],
    );
    assert_eq!(rc, 0, "{out}{err}");
    let log = log_text(&log);
    assert!(
        log.contains("curl --fail --silent --max-time 180 --proxy http://proxy.example:3128 "),
        "{log}"
    );
    assert!(
        log.contains("--refresh-keys --status-fd 1|GNUPGHOME=")
            && log.contains("|http_proxy=http://proxy.example:3128"),
        "{log}"
    );
}

/// `--timeout` is the WKD request timeout only (`cli.py:118-122`); the
/// keyserver command takes no timeout argument.
#[test]
fn timeout_reaches_curl_only() {
    let tools = stub_tools("timeout");
    let work = support::scratch("gm-t6-timeout");
    let log = work.join("log");
    let keys = work.join("keys");
    fs::write(&keys, key_listing(&[(FPR1, "Joe <joe@example.org>")])).unwrap();
    let import = work.join("import");
    fs::write(&import, "").unwrap();
    let refresh = work.join("refresh");
    fs::write(&refresh, format!("{FPR1}\n")).unwrap();
    let keyfile = work.join("keys.asc");
    fs::write(&keyfile, "keys").unwrap();
    let t = tree("gm-t6-timeout-tree");
    let (rc, out, err) = run_stub(
        &[
            "verify",
            "--timeout",
            "7",
            "-K",
            keyfile.to_str().unwrap(),
            path_str(&t),
        ],
        &tools,
        &[
            ("GEMATO_STUB_LOG", log.to_str().unwrap().into()),
            ("GEMATO_STUB_KEYS", keys.to_str().unwrap().into()),
            ("GEMATO_STUB_IMPORT_OK", import.to_str().unwrap().into()),
            ("GEMATO_STUB_REFRESH_OK", refresh.to_str().unwrap().into()),
        ],
    );
    assert_eq!(rc, 0, "{out}{err}");
    let log = log_text(&log);
    assert!(log.contains("--max-time 7 "), "{log}");
    for line in log.lines().filter(|l| l.starts_with("gpg ")) {
        assert!(!line.contains("--max-time"), "{line}");
        assert!(!line.contains("--timeout"), "{line}");
    }
}

/// Without `-K` there is no isolated keyring to refresh, so no network
/// access is attempted (`cli.py:173-181`).
#[test]
fn no_dash_k_means_no_refresh() {
    let tools = stub_tools("no-key");
    let work = support::scratch("gm-t6-no-key");
    let log = work.join("log");
    let t = tree("gm-t6-no-key-tree");
    let (rc, out, err) = run_stub(
        &["verify", path_str(&t)],
        &tools,
        &[("GEMATO_STUB_LOG", log.to_str().unwrap().into())],
    );
    assert_eq!(rc, 0, "{out}{err}");
    assert!(!log.exists(), "{}", log_text(&log));
}

/// A keyserver that returns a key the run did not have is an error
/// (`openpgp.py:794-800`): the command fails instead of trusting it.
#[test]
fn keyserver_injecting_a_key_fails_verify() {
    let tools = stub_tools("inject");
    let work = support::scratch("gm-t6-inject");
    let log = work.join("log");
    let keys = work.join("keys");
    fs::write(&keys, key_listing(&[(FPR1, "Joe <joe@example.org>")])).unwrap();
    let refresh = work.join("refresh");
    fs::write(&refresh, format!("{FPR1}\n{FPR2}\n")).unwrap();
    let keyfile = work.join("keys.asc");
    fs::write(&keyfile, "keys").unwrap();
    let t = tree("gm-t6-inject-tree");
    let (rc, out, err) = run_stub(
        &[
            "verify",
            "-W",
            "-K",
            keyfile.to_str().unwrap(),
            path_str(&t),
        ],
        &tools,
        &[
            ("GEMATO_STUB_LOG", log.to_str().unwrap().into()),
            ("GEMATO_STUB_KEYS", keys.to_str().unwrap().into()),
            ("GEMATO_STUB_REFRESH_OK", refresh.to_str().unwrap().into()),
        ],
    );
    assert_ne!(rc, 0, "{out}{err}");
    assert!(err.contains("injected"), "{err}");
}

/// A failed refresh fails the command (`cli.py:738-740`).
#[test]
fn refresh_failure_fails_verify() {
    let tools = stub_tools("refresh-fail");
    let work = support::scratch("gm-t6-refresh-fail");
    let log = work.join("log");
    let keys = work.join("keys");
    fs::write(&keys, key_listing(&[(FPR1, "Joe <joe@example.org>")])).unwrap();
    let keyfile = work.join("keys.asc");
    fs::write(&keyfile, "keys").unwrap();
    let t = tree("gm-t6-refresh-fail-tree");
    let (rc, out, err) = run_stub(
        &[
            "verify",
            "-W",
            "-K",
            keyfile.to_str().unwrap(),
            path_str(&t),
        ],
        &tools,
        &[
            ("GEMATO_STUB_LOG", log.to_str().unwrap().into()),
            ("GEMATO_STUB_KEYS", keys.to_str().unwrap().into()),
            ("GEMATO_STUB_REFRESH_STATUS", "1".into()),
        ],
    );
    assert_ne!(rc, 0, "{out}{err}");
}

/// A key that is revoked on refresh must fail verification where it passed
/// before: the refreshed keyring is what the check uses.
#[test]
fn a_key_revoked_on_refresh_fails_verify() {
    let tools = stub_tools("revoked");
    let work = support::scratch("gm-t6-revoked");
    let log = work.join("log");
    let keys = work.join("keys");
    fs::write(&keys, key_listing(&[(FPR1, "Joe <joe@example.org>")])).unwrap();
    let import = work.join("import");
    fs::write(&import, format!("{FPR1}\n")).unwrap();
    let revoked = work.join("revoked");
    let keyfile = work.join("keys.asc");
    fs::write(&keyfile, "keys").unwrap();
    let t = tree("gm-t6-revoked-tree");
    let top = fs::read_to_string(t.join("Manifest")).unwrap();
    fs::write(
        t.join("Manifest"),
        format!(
            "-----BEGIN PGP SIGNED MESSAGE-----\nHash: SHA512\n\n{top}\
             -----BEGIN PGP SIGNATURE-----\n\nAAAA\n-----END PGP SIGNATURE-----\n"
        ),
    )
    .unwrap();
    let base = [
        ("GEMATO_STUB_LOG", log.to_str().unwrap().to_string()),
        ("GEMATO_STUB_KEYS", keys.to_str().unwrap().to_string()),
        (
            "GEMATO_STUB_IMPORT_OK",
            import.to_str().unwrap().to_string(),
        ),
        (
            "GEMATO_STUB_REFRESH_MARKER",
            revoked.to_str().unwrap().to_string(),
        ),
        (
            "GEMATO_STUB_VERIFY_REVOKED",
            revoked.to_str().unwrap().to_string(),
        ),
    ];
    let vars: Vec<(&str, String)> = base.iter().map(|(k, v)| (*k, v.clone())).collect();
    let (rc, out, err) = run_stub(
        &[
            "verify",
            "-R",
            "-K",
            keyfile.to_str().unwrap(),
            path_str(&t),
        ],
        &tools,
        &vars,
    );
    assert_eq!(rc, 0, "{out}{err}");
    let (rc, out, err) = run_stub(
        &["verify", "-K", keyfile.to_str().unwrap(), path_str(&t)],
        &tools,
        &vars,
    );
    assert_eq!(rc, 1, "{out}{err}");
    assert!(out.contains("revoked key"), "{out}");
}

/// `create` and `update` never refresh (`cli.py:326`, `:394`, `:478`), so
/// the refresh options are not theirs; refusing them is the decided D11.
#[test]
fn create_refuses_dash_r() {
    let t = repo_tree("gm-t6-create-refuses");
    for args in [
        vec!["create", "-p", "ebuild", "-R", path_str(&t)],
        vec!["create", "-p", "ebuild", "-W", path_str(&t)],
        vec![
            "create",
            "-p",
            "ebuild",
            "--keyserver",
            "hkps://k",
            path_str(&t),
        ],
    ] {
        let (rc, out, err) = gemato(&args);
        assert_eq!(rc, 2, "{args:?}: {out}{err}");
        assert!(
            err.contains("is not an option of create"),
            "{args:?}: {err}"
        );
    }
}

/// `--timeout` takes a fractional number on every command that has the
/// option (`cli.py:117-122`, `type=float`). gemato 20.15 accepts `2.5` on
/// all six; with a missing key it then fails on the key (rc 1, capture in
/// `LLM/evidence/09.968/t1-timeout.txt`), while sestante keeps its own exit
/// 2 for that I/O error. What this pins is that `--timeout 2.5` changes
/// nothing else: the run ends exactly as the same command without it.
#[test]
fn gemato_accepts_a_fractional_timeout() {
    let c = repo_tree("gm-t7-timeout-create");
    let u = repo_tree("gm-t7-timeout-update");
    assert_eq!(write_cmd("create", &u, &["-H", "SHA512"]).0, 0);
    let file = support::scratch("gm-t7-timeout-file").join("f");
    fs::write(&file, "x\n").unwrap();
    let file = path_str(&file);
    let cases: [(&str, &[&str]); 6] = [
        ("verify", &[file]),
        ("openpgp-verify", &[file]),
        ("openpgp-verify-detached", &[file, file]),
        ("gpg-wrap", &["-K", "/nonexistent/keys", "--", "true"]),
        ("create", &["-H", "SHA512", path_str(&c)]),
        ("update", &["-H", "SHA512", path_str(&u)]),
    ];
    for (cmd, base) in cases {
        let mut plain = vec![cmd];
        plain.extend(base);
        let (want, _, _) = gemato(&plain);
        let mut a = vec![cmd, "--timeout", "2.5"];
        a.extend(base);
        let (rc, out, err) = gemato(&a);
        assert_eq!(rc, want, "{cmd}: {out}{err}");
        assert!(!err.contains("--timeout"), "{cmd}: {out}{err}");
    }
}

/// gemato 20.15 parses `--timeout` with Python `float()`, so `inf`, `nan`,
/// `1e1`, `.5`, `5.`, `+3`, `2_5` and surrounding spaces are all accepted
/// there and fail later (some with a traceback; capture in
/// `LLM/evidence/09.968/t1-timeout.txt`). This is a decided difference: the
/// port takes a plain decimal greater than zero and refuses the rest up
/// front, because a traceback or a `curl --max-time` refusal serves nobody.
#[test]
fn gemato_refuses_a_bad_timeout() {
    let r = repo_tree("gm-t7-timeout-refuse");
    let c = repo_tree("gm-t7-timeout-ok-create");
    let u = repo_tree("gm-t7-timeout-ok-update");
    assert_eq!(write_cmd("create", &u, &["-H", "SHA512"]).0, 0);
    let file = support::scratch("gm-t7-timeout-ok-file").join("f");
    fs::write(&file, "x\n").unwrap();
    let file = path_str(&file);
    let cases: [(&str, &[&str]); 6] = [
        ("verify", &[file]),
        ("openpgp-verify", &[file]),
        ("openpgp-verify-detached", &[file, file]),
        ("gpg-wrap", &["-K", "/nonexistent/keys", "--", "true"]),
        ("create", &["-H", "SHA512", path_str(&r)]),
        ("update", &["-H", "SHA512", path_str(&r)]),
    ];
    for (cmd, base) in cases {
        for v in [
            "abc", "inf", "nan", "0", "-1", "2_5", " 3", "3 ", "1e1", ".5", "5.", "+3",
        ] {
            let mut a = vec![cmd, "--timeout", v];
            a.extend(base);
            let (rc, out, err) = gemato(&a);
            assert_eq!(rc, 2, "{cmd} {v:?}: {out}{err}");
            assert!(out.is_empty(), "{cmd} {v:?}: {out}{err}");
            assert_eq!(
                err,
                format!("gemato: argument --timeout: invalid value: '{v}'\n"),
                "{cmd} {v:?}"
            );
        }
    }
    assert!(
        !r.join("Manifest").exists(),
        "a refused create wrote a Manifest"
    );
    for (cmd, base) in [
        ("create", ["-H", "SHA512", path_str(&c)]),
        ("update", ["-H", "SHA512", path_str(&u)]),
    ] {
        for v in ["2.5", "3"] {
            let mut a = vec![cmd, "--timeout", v];
            a.extend(base);
            let (rc, out, err) = gemato(&a);
            assert_eq!(rc, 0, "{cmd} {v}: {out}{err}");
            assert!(!err.contains("--timeout"), "{cmd} {v}: {out}{err}");
        }
    }
}

/// The WKD request gets `curl --max-time` with the value as given, without
/// trailing zeros (`2.5`, `180`), and the isolated keyring's `dirmngr.conf`
/// carries `math.ceil` of it (`openpgp.py:609-615`); without `--timeout`
/// the default 180 is used and nothing is written for dirmngr.
#[test]
fn gemato_wkd_max_time_keeps_the_fraction() {
    for (i, value) in [Some("2.5"), None].into_iter().enumerate() {
        let tools = stub_tools(&format!("timeout-fraction-{i}"));
        let work = support::scratch(&format!("gm-t7-timeout-fraction-{i}"));
        let log = work.join("log");
        let keys = work.join("keys");
        fs::write(&keys, key_listing(&[(FPR1, "Joe <joe@example.org>")])).unwrap();
        let import = work.join("import");
        fs::write(&import, "").unwrap();
        let refresh = work.join("refresh");
        fs::write(&refresh, format!("{FPR1}\n")).unwrap();
        let keyfile = work.join("keys.asc");
        fs::write(&keyfile, "keys").unwrap();
        let dirmngr = work.join("dirmngr.conf");
        let t = tree(&format!("gm-t7-timeout-fraction-tree-{i}"));
        let mut a = vec!["verify"];
        if let Some(v) = value {
            a.extend(["--timeout", v]);
        }
        a.extend(["-K", keyfile.to_str().unwrap(), path_str(&t)]);
        let (rc, out, err) = run_stub(
            &a,
            &tools,
            &[
                ("GEMATO_STUB_LOG", log.to_str().unwrap().into()),
                ("GEMATO_STUB_KEYS", keys.to_str().unwrap().into()),
                ("GEMATO_STUB_IMPORT_OK", import.to_str().unwrap().into()),
                ("GEMATO_STUB_REFRESH_OK", refresh.to_str().unwrap().into()),
                ("GEMATO_STUB_DIRMNGR", dirmngr.to_str().unwrap().into()),
            ],
        );
        assert_eq!(rc, 0, "{value:?}: {out}{err}");
        let log = log_text(&log);
        let want = value.unwrap_or("180");
        assert!(log.contains(&format!("--max-time {want} ")), "{log}");
        match value {
            Some(_) => {
                let conf = fs::read_to_string(&dirmngr).unwrap_or_default();
                assert!(conf.contains("resolver-timeout 3\n"), "{conf}");
                assert!(conf.contains("connect-timeout 3\n"), "{conf}");
            }
            None => assert!(!dirmngr.exists(), "{}", dirmngr.display()),
        }
    }
}
