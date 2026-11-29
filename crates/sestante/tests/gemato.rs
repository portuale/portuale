//! `gemato` on hand-made Manifest trees; the digests are computed here.

mod support;

use std::ffi::OsString;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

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

#[test]
fn nested_manifest_tampering_is_caught_before_it_is_trusted() {
    let t = tree("gm-nested");
    put(&t, "app/Manifest", "DATA foo/foo-1.ebuild 0\n");
    let (rc, out, _) = verify(&t, &["-k"]);
    assert_eq!(rc, 1);
    assert!(out.contains("app/Manifest: size mismatch"), "{out}");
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

#[test]
fn writing_commands_are_refused() {
    for c in ["create", "update", "gpg-wrap"] {
        let (rc, _, err) = gemato(&[c]);
        assert_eq!(rc, 2);
        assert!(err.contains("is not implemented yet (it writes)"), "{err}");
    }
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
    let (rc, out, err) = verify(&t, &["-s", "-K", k]);
    assert_eq!(rc, 0, "{out}{err}");
    // A changed Manifest line breaks the signature.
    let bad = String::from_utf8(signed.stdout)
        .unwrap()
        .replace("IGNORE distfiles", "IGNORE distfilez");
    fs::write(&top, bad).unwrap();
    let (rc, out, _) = verify(&t, &["-K", k]);
    assert_eq!(rc, 1);
    assert!(out.contains("signature check failed"), "{out}");
    assert!(!verify(&t, &["-K", k, "-P"]).1.contains("signature"));
    // The standalone check on a fresh signature.
    fs::write(&top, "DATA a 1 SHA512 00\n").unwrap();
    let again = g(&["--clearsign", "--output", "-", top.to_str().unwrap()]);
    fs::write(&top, again.stdout).unwrap();
    let (rc, out, _) = gemato(&["openpgp-verify", "-K", k, top.to_str().unwrap()]);
    assert_eq!(rc, 0, "{out}");
}
