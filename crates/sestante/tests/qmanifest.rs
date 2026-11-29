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
fn signed_manifest_digests_are_checked_and_signature_noted() {
    let root = support::scratch("qm-signed");
    let repo = support::repo(&root, "gentoo");
    put(&repo, "f", "data");
    let m = format!(
        "-----BEGIN PGP SIGNED MESSAGE-----\nHash: SHA512\n\nIGNORE profiles\nIGNORE metadata\nDATA f {}\n-----BEGIN PGP SIGNATURE-----\nxx\n-----END PGP SIGNATURE-----\n",
        sums("data")
    );
    put(&repo, "Manifest", &m);
    let (rc, out, err) = support::on(&root, &["qmanifest", "-q"]);
    assert_eq!(rc, 0, "{out}");
    assert!(err.contains("signature check not implemented yet"), "{err}");
}

#[test]
fn writing_options_and_gz_are_refused() {
    let root = support::scratch("qm-refuse");
    thick(&root);
    for o in ["-g", "--generate", "-s"] {
        let args: Vec<&str> = if o == "-s" {
            vec!["qmanifest", o, "key"]
        } else {
            vec!["qmanifest", o]
        };
        let (rc, _, err) = support::on(&root, &args);
        assert_eq!(rc, 2);
        assert!(err.contains("writes files: not implemented yet"), "{err}");
    }
    let gz = support::scratch("qm-gz");
    let repo = support::repo(&gz, "gentoo");
    put(&repo, "Manifest.gz", "x");
    let (rc, out, _) = support::on(&gz, &["qmanifest"]);
    assert_eq!(rc, 2, "{out}");
    assert!(
        out.contains("compressed Manifest: not implemented yet"),
        "{out}"
    );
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
