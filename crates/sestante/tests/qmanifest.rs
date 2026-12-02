//! `qmanifest` on hand-built Manifests; the digests are computed here.
//!
//! `-p` grounding: portage-utils 0.97.1, `man qmanifest` (`GENERATING A
//! SIGNED TREE`) plus probes of the host `qmanifest` binary.

mod support;

use std::fs;
use std::io::Write;
use std::path::Path;
use std::process::{Command, Stdio};

use portage_binpkg::bytes_hex_digest;

fn put(base: &Path, rel: &str, body: &str) {
    let p = base.join(rel);
    fs::create_dir_all(p.parent().unwrap()).unwrap();
    fs::write(p, body).unwrap();
}

/// `NAME size SHA512 x BLAKE2B y` for the bytes.
fn sums(body: &str) -> String {
    let b = body.as_bytes();
    format!(
        "{} SHA512 {} BLAKE2B {}",
        b.len(),
        bytes_hex_digest(b, "SHA512").unwrap(),
        bytes_hex_digest(b, "BLAKE2B").unwrap()
    )
}

/// A thick package directory with a good Manifest.
fn thick(root: &Path) -> std::path::PathBuf {
    let repo = support::repo(root, "gentoo");
    put(&repo, "app/foo/foo-1.ebuild", "EAPI=8\n");
    put(&repo, "app/foo/metadata.xml", "<pkgmetadata/>\n");
    put(&repo, "app/foo/files/p.patch", "patch\n");
    let m = format!(
        "EBUILD foo-1.ebuild {}\nMISC metadata.xml {}\nAUX p.patch {}\nDIST foo.tgz {}\n",
        sums("EAPI=8\n"),
        sums("<pkgmetadata/>\n"),
        sums("patch\n"),
        sums("tarball")
    );
    put(&repo, "app/foo/Manifest", &m);
    repo
}

#[test]
fn good_thick_manifest_passes() {
    let root = support::scratch("qm-good");
    thick(&root);
    let (rc, out, _) = support::on(&root, &["qmanifest"]);
    assert_eq!(rc, 0, "{out}");
    assert!(
        out.contains("checked 1 Manifests, 3 files, 0 failures"),
        "{out}"
    );
}

#[test]
fn changed_file_missing_file_and_unlisted_file_fail() {
    let root = support::scratch("qm-bad");
    let repo = thick(&root);
    put(&repo, "app/foo/foo-1.ebuild", "EAPI=7\n");
    fs::remove_file(repo.join("app/foo/files/p.patch")).unwrap();
    put(&repo, "app/foo/extra.txt", "x");
    let (rc, out, _) = support::on(&root, &["qmanifest"]);
    assert_eq!(rc, 1);
    assert!(
        out.contains("foo-1.ebuild: size mismatch")
            || out.contains("foo-1.ebuild: SHA512 mismatch"),
        "{out}"
    );
    assert!(
        out.contains("files/p.patch: listed in Manifest, but not found"),
        "{out}"
    );
    assert!(
        out.contains("extra.txt: file not listed in Manifest"),
        "{out}"
    );
}

#[test]
fn same_size_edit_is_a_hash_mismatch() {
    let root = support::scratch("qm-hash");
    let repo = thick(&root);
    put(&repo, "app/foo/foo-1.ebuild", "EAPI=7\n");
    let (rc, out, _) = support::on(&root, &["qmanifest"]);
    assert_eq!(rc, 1);
    assert!(out.contains("SHA512 mismatch"), "{out}");
    assert!(out.contains("BLAKE2B mismatch"), "{out}");
}

#[test]
fn dist_is_checked_only_with_distdir() {
    let root = support::scratch("qm-dist");
    thick(&root);
    let dd = root.join("distfiles");
    put(&dd, "foo.tgz", "tarball");
    let (rc, out, _) = support::on(&root, &["qmanifest", "--distdir", dd.to_str().unwrap()]);
    assert_eq!(rc, 0, "{out}");
    assert!(out.contains("4 files"), "{out}");
    put(&dd, "foo.tgz", "tarbal!");
    let (rc, out, _) = support::on(&root, &["qmanifest", "--distdir", dd.to_str().unwrap()]);
    assert_eq!(rc, 1);
    assert!(out.contains("foo.tgz: SHA512 mismatch"), "{out}");
}

#[test]
fn nested_manifests_and_ignore() {
    let root = support::scratch("qm-nested");
    let repo = support::repo(&root, "gentoo");
    put(&repo, "app/foo/foo-1.ebuild", "EAPI=8\n");
    let inner = format!("EBUILD foo-1.ebuild {}\n", sums("EAPI=8\n"));
    put(&repo, "app/foo/Manifest", &inner);
    put(&repo, "skip/junk", "whatever");
    let top = format!(
        "MANIFEST app/foo/Manifest {}\nIGNORE skip\nIGNORE profiles\nIGNORE metadata\nTIMESTAMP 2026-01-01T00:00:00Z\n",
        sums(&inner)
    );
    put(&repo, "Manifest", &top);
    let (rc, out, _) = support::on(&root, &["qmanifest"]);
    assert_eq!(rc, 0, "{out}");
    assert!(
        out.contains("checked 2 Manifests, 2 files, 0 failures"),
        "{out}"
    );
    put(&repo, "app/foo/foo-1.ebuild", "EAPI=7\n");
    let (rc, out, _) = support::on(&root, &["qmanifest"]);
    assert_eq!(rc, 1);
    assert!(out.contains("app/foo/Manifest: foo-1.ebuild:"), "{out}");
}

#[test]
fn thin_tree_without_top_manifest_checks_each_package() {
    let root = support::scratch("qm-thin");
    let repo = support::repo(&root, "gentoo");
    put(
        &repo,
        "app/foo/Manifest",
        &format!("DIST a.tgz {}\n", sums("a")),
    );
    let (rc, out, _) = support::on(&root, &["qmanifest"]);
    assert_eq!(rc, 0, "{out}");
    assert!(out.contains("checked 1 Manifests, 0 files"), "{out}");
}

#[test]
fn signed_manifest_with_a_fake_signature_is_not_a_pass() {
    let root = support::scratch("qm-signed");
    let repo = support::repo(&root, "gentoo");
    put(&repo, "f", "data");
    let m = format!(
        "-----BEGIN PGP SIGNED MESSAGE-----\nHash: SHA512\n\nIGNORE profiles\nIGNORE metadata\nDATA f {}\n-----BEGIN PGP SIGNATURE-----\nxx\n-----END PGP SIGNATURE-----\n",
        sums("data")
    );
    put(&repo, "Manifest", &m);
    let (rc, out, err) = support::on(&root, &["qmanifest", "-q"]);
    // Either the keyring is missing (2) or gpg refuses the junk signature (1).
    assert_ne!(rc, 0, "{out}");
    assert!(err.contains("signature"), "{err}");
}

#[test]
fn json_and_directory_argument() {
    let root = support::scratch("qm-json");
    let repo = thick(&root);
    put(&repo, "app/foo/extra", "x");
    let (rc, out, _) = support::on(
        &root,
        &["qmanifest", "--json", "-d", repo.to_str().unwrap()],
    );
    assert_eq!(rc, 1);
    assert!(out.contains(r#""manifest":"app/foo/Manifest","path":"extra","problem":"file not listed in Manifest""#), "{out}");
    assert!(
        out.lines()
            .last()
            .unwrap()
            .contains(r#""checked_manifests":1"#),
        "{out}"
    );
    let (rc, out, _) = support::on(&root, &["qmanifest", "-d", repo.to_str().unwrap()]);
    assert_eq!(rc, 1);
    assert!(
        out.starts_with(&format!("verifying {}...", repo.display())),
        "{out}"
    );
}

#[test]
fn gzip_top_manifest_is_read() {
    let root = support::scratch("qm-gzip");
    let repo = thick(&root);
    let plain = fs::read(repo.join("app/foo/Manifest")).unwrap();
    fs::remove_file(repo.join("app/foo/Manifest")).unwrap();
    let mut enc = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
    enc.write_all(&plain).unwrap();
    let pkg = repo.join("app/foo");
    fs::write(pkg.join("Manifest.gz"), enc.finish().unwrap()).unwrap();
    let (rc, out, err) = support::on(&root, &["qmanifest", "-d", pkg.to_str().unwrap()]);
    assert_eq!(rc, 0, "{out}{err}");
    assert!(out.contains("checked 1 Manifests, 3 files"), "{out}");
    // A Manifest.gz that is not gzip is an error finding, not a pass.
    fs::write(pkg.join("Manifest.gz"), "plain").unwrap();
    let (rc, out, _) = support::on(&root, &["qmanifest", "-d", pkg.to_str().unwrap()]);
    assert_eq!(rc, 1, "{out}");
    assert!(out.contains("bad gzip data"), "{out}");
}

#[test]
fn signed_manifest_is_verified() {
    use std::process::Command;
    if Command::new("gpg").arg("--version").output().is_err() {
        return;
    }
    let root = support::scratch("qm-verified");
    let repo = thick(&root);
    let home = support::scratch("qm-verified-home");
    let _agent = support::GpgAgent::of(&home);
    fs::set_permissions(&home, std::os::unix::fs::PermissionsExt::from_mode(0o700)).unwrap();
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
    if !g(&[
        "--quick-generate-key",
        "qm@example.org",
        "ed25519",
        "sign",
        "1d",
    ])
    .status
    .success()
    {
        return;
    }
    // Verification runs with --no-auto-check-trustdb, so build the trust database now.
    g(&["--check-trustdb"]);
    let m = repo.join("app/foo/Manifest");
    let signed = g(&["--clearsign", "--output", "-", m.to_str().unwrap()]);
    assert!(signed.status.success());
    fs::write(&m, &signed.stdout).unwrap();
    // The check reads the keyring from the binpkg settings; only this test sets them.
    unsafe { std::env::set_var("BINPKG_GPG_VERIFY_GPG_HOME", &home) };
    let (rc, out, err) = support::on(&root, &["qmanifest", repo.to_str().unwrap()]);
    assert_eq!(rc, 0, "{out}{err}");
    // A line the digests do not care about still breaks the signature.
    let bad = String::from_utf8(signed.stdout.clone())
        .unwrap()
        .replace("\nEBUILD ", "\nTIMESTAMP 2020-01-01T00:00:00Z\nEBUILD ");
    fs::write(&m, bad).unwrap();
    let (rc, _, err) = support::on(&root, &["qmanifest", repo.to_str().unwrap()]);
    assert_eq!(rc, 1, "{err}");
    assert!(err.contains("bad signature"), "{err}");
    // No keyring at all is reported and exits 2, never passes.
    unsafe { std::env::set_var("BINPKG_GPG_VERIFY_GPG_HOME", root.join("none")) };
    fs::write(&m, &signed.stdout).unwrap();
    let (rc, _, err) = support::on(&root, &["qmanifest", repo.to_str().unwrap()]);
    assert_eq!(rc, 2, "{err}");
    assert!(err.contains("signature not checked"), "{err}");
}

#[test]
fn generate_writes_a_tree_that_checks_and_keeps_dist() {
    let root = support::scratch("qm-gen");
    let repo = thick(&root);
    put(&repo, "eclass/a.eclass", "# a\n");
    put(
        &repo,
        "metadata/layout.conf",
        "manifest-hashes = BLAKE2B SHA512\n",
    );
    let outside = root.join("elsewhere");
    put(&outside, "f", "x");
    let (rc, out, err) = support::on(&root, &["qmanifest", "-g", "gentoo"]);
    assert_eq!(rc, 0, "{out}{err}");
    assert!(out.contains("generated gentoo"), "{out}");
    let top = fs::read_to_string(repo.join("Manifest")).unwrap();
    assert!(
        top.contains("TIMESTAMP ") && top.contains("IGNORE distfiles"),
        "{top}"
    );
    let pkg = repo.join("app/foo/Manifest.gz");
    let mut text = Vec::new();
    std::io::Read::read_to_end(
        &mut flate2::read::MultiGzDecoder::new(&fs::read(pkg).unwrap()[..]),
        &mut text,
    )
    .unwrap();
    assert!(String::from_utf8(text).unwrap().contains("DIST foo.tgz "));
    let (rc, out, _) = support::on(&root, &["qmanifest", "gentoo"]);
    assert_eq!(rc, 0, "{out}");
    assert!(!outside.join("Manifest").exists());
}

#[test]
fn generate_needs_a_named_tree_and_refuses_the_rest() {
    let root = support::scratch("qm-gen-bad");
    thick(&root);
    // `-g -p` without `-s` is no longer here: it is accepted and writes an
    // unsigned tree (see generate_with_p_but_no_key_writes_an_unsigned_tree).
    for a in [vec!["-g"], vec!["-s", "key", "gentoo"]] {
        let mut v = vec!["qmanifest"];
        v.extend(a);
        let (rc, _, err) = support::on(&root, &v);
        assert_eq!(rc, 2, "{err}");
    }
    assert!(!root.join("var/db/repos/gentoo/Manifest").exists());
}

/// `-p` while checking is accepted and changes nothing: the original reads
/// the passphrase only when it signs (`man qmanifest`, GENERATING A SIGNED
/// TREE), and host probes show `-p` leaves check output identical.
#[test]
fn passphrase_flag_is_accepted_and_ignored_when_checking() {
    let root = support::scratch("qm-pass-check");
    thick(&root);
    let (rc, out, _) = support::on(&root, &["qmanifest", "-p"]);
    assert_eq!(rc, 0, "{out}");
    assert!(
        out.contains("checked 1 Manifests, 3 files, 0 failures"),
        "{out}"
    );
    let (rc, out, _) = support::on(&root, &["qmanifest", "--passphrase", "-q"]);
    assert_eq!(rc, 0, "{out}");
}

/// `-g -p` without `-s` is accepted and writes an unsigned tree: the host
/// original proceeds to generation with no password complaint (it warns
/// only when a key is actually signed), so stdin stays unread here.
#[test]
fn generate_with_p_but_no_key_writes_an_unsigned_tree() {
    let root = support::scratch("qm-pass-nokey");
    let repo = thick(&root);
    let (rc, out, err) = support::on(&root, &["qmanifest", "-g", "-p", "gentoo"]);
    assert_eq!(rc, 0, "{out}{err}");
    assert!(!err.contains("no GPG password"), "{err}");
    assert!(
        !fs::read_to_string(repo.join("Manifest"))
            .unwrap()
            .starts_with("-----BEGIN PGP SIGNED MESSAGE-----")
    );
}

/// A scratch `GNUPGHOME` holding one signing key for `id`, or `None`
/// without `gpg` or when key generation fails; `passphrase` may be empty.
fn keyring(name: &str, id: &str, passphrase: &str) -> Option<std::path::PathBuf> {
    if Command::new("gpg").arg("--version").output().is_err() {
        return None;
    }
    let home = support::scratch(name);
    fs::set_permissions(&home, std::os::unix::fs::PermissionsExt::from_mode(0o700)).unwrap();
    let made = Command::new("gpg")
        .env("GNUPGHOME", &home)
        .args([
            "--batch",
            "--yes",
            "--pinentry-mode",
            "loopback",
            "--passphrase",
            passphrase,
            "--quick-generate-key",
            id,
            "ed25519",
            "sign",
            "1d",
        ])
        .output()
        .unwrap();
    made.status.success().then_some(home)
}

/// The arguments that run the `qmanifest -g -s <id> -p` generation of the
/// `gentoo` repository under `root` as a subprocess (stdin must be a pipe,
/// which the in-process runner cannot provide).
fn sign_args<'a>(root: &'a Path, id: &'a str) -> Vec<&'a str> {
    vec![
        "qmanifest",
        "--root",
        root.to_str().unwrap(),
        "-g",
        "-s",
        id,
        "-p",
        "gentoo",
    ]
}

/// `-g -s KEY -p` reads the passphrase from stdin and hands it to `gpg`:
/// the top Manifest comes out clear-signed. (`man qmanifest`, GENERATING
/// A SIGNED TREE: "qmanifest attempts to read the passphrase from stdin
/// and then pass that passphrase onto gpg"; verified end to end against
/// the host `qmanifest`.)
#[test]
fn generate_signs_with_the_passphrase_from_stdin() {
    let Some(home) = keyring("qm-p-home", "qm-p@example.org", "qmtestpw") else {
        return;
    };
    let _agent = support::GpgAgent::of(&home);
    let root = support::scratch("qm-p-sign");
    let repo = thick(&root);
    let mut child = Command::new(env!("CARGO_BIN_EXE_sestante"))
        .env("GNUPGHOME", &home)
        .args(sign_args(&root, "qm-p@example.org"))
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    child
        .stdin
        .take()
        .unwrap()
        .write_all(b"qmtestpw\n")
        .unwrap();
    let o = child.wait_with_output().unwrap();
    let err = String::from_utf8_lossy(&o.stderr);
    assert!(o.status.success(), "{err}");
    assert!(!err.contains("no GPG password"), "{err}");
    assert!(
        fs::read_to_string(repo.join("Manifest"))
            .unwrap()
            .starts_with("-----BEGIN PGP SIGNED MESSAGE-----")
    );
}

/// An empty stdin with `-p` warns on stderr and lets `gpg` ask again: with
/// a key that needs no unlocking (here: an empty passphrase) the tree
/// still signs. (Host oracle: `-p` with stdin at EOF prints `qmanifest:
/// no GPG password given, gpg might ask for it again` on stderr, rc 0.)
#[test]
fn empty_passphrase_warns_and_signs_without_it() {
    let Some(home) = keyring("qm-p-empty-home", "qm-e@example.org", "") else {
        return;
    };
    let _agent = support::GpgAgent::of(&home);
    let root = support::scratch("qm-p-empty");
    let repo = thick(&root);
    let o = Command::new(env!("CARGO_BIN_EXE_sestante"))
        .env("GNUPGHOME", &home)
        .args(sign_args(&root, "qm-e@example.org"))
        .stdin(Stdio::null())
        .output()
        .unwrap();
    let (out, err) = (
        String::from_utf8_lossy(&o.stdout),
        String::from_utf8_lossy(&o.stderr),
    );
    assert!(o.status.success(), "{out}{err}");
    assert!(err.contains("no GPG password given"), "{err}");
    assert!(
        fs::read_to_string(repo.join("Manifest"))
            .unwrap()
            .starts_with("-----BEGIN PGP SIGNED MESSAGE-----")
    );
}
