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
fn gpg_wrap_is_refused() {
    let (rc, _, err) = gemato(&["gpg-wrap"]);
    assert_eq!(rc, 2);
    assert!(err.contains("gpg-wrap is not implemented"), "{err}");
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
    assert_eq!(write_cmd("create", &t, &["-p", "ebuild", "-C", "xz"]).0, 2);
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
    fs::write(&keys, g(&["--armor", "--export", "gm@example.org"]).stdout).unwrap();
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
    let (rc, out, err) = verify(&t, &["-s", "-k", "-K", keys.to_str().unwrap()]);
    assert_eq!(rc, 0, "{out}{err}");
    // An update without -s says that the signature is gone.
    let o = Command::new(env!("CARGO_BIN_EXE_sestante"))
        .args(["gemato", "update", "-p", "ebuild"])
        .arg(&t)
        .output()
        .unwrap();
    assert!(String::from_utf8_lossy(&o.stderr).contains("was signed"));
    assert!(
        !fs::read_to_string(t.join("Manifest"))
            .unwrap()
            .contains("PGP")
    );
    let _ = Command::new("gpgconf")
        .env("GNUPGHOME", &home)
        .args(["--kill", "gpg-agent"])
        .output();
}
