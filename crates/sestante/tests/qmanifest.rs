//! `qmanifest` on hand-built Manifests; the digests are computed here.

mod support;

use std::fs;
use std::path::Path;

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
    use std::io::Write;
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
    for a in [
        vec!["-g"],
        vec!["-g", "-p", "gentoo"],
        vec!["-s", "key", "gentoo"],
    ] {
        let mut v = vec!["qmanifest"];
        v.extend(a);
        let (rc, _, err) = support::on(&root, &v);
        assert_eq!(rc, 2, "{err}");
    }
    assert!(!root.join("var/db/repos/gentoo/Manifest").exists());
}
