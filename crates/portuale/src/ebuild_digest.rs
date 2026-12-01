//! `ebuild <file> digest` and `manifest` (the same command): fetch the
//! distfiles that have no usable `Manifest` entry and write the package
//! `Manifest` in the shape Portage accepts.
//!
//! An existing `DIST` entry is kept, not re-hashed, unless `--force` names
//! this ebuild: a same-size file that differs from its entry is therefore
//! kept too, and `ebuild fetch` is what reports the mismatch.
// Portage: digestgen.py, manifest.py (Manifest.create)

use crate::ebuild_direct::DirectCtx;
use crate::ebuild_phases::{self, Environment};
use portage_fetch::manifest_write::{EntryType, ManifestEntries, hash_file, write_if_changed};
use std::collections::{BTreeSet, HashSet};
use std::path::{Path, PathBuf};

/// One ebuild of the package directory and the distfiles it names.
struct Version {
    pf: String,
    src_uri: String,
    restrict: String,
    names: Vec<String>,
}

/// Runs `digest`/`manifest`. `force` drops this ebuild's own `DIST` entries
/// first, so its files are hashed again.
// Portage: doebuild.py:1455-1462; bin/ebuild:221-247
pub(crate) fn run_digest(ctx: &DirectCtx<'_>, force: bool) -> Result<i32, String> {
    let env = ebuild_phases::compute_environment(ctx.ebuild_path, ctx.portage_tmpdir)?;
    let pkg_dir = env.pkg_dir.clone();
    let repo_root = ebuild_phases::repo_root_for(&pkg_dir)
        .ok_or_else(|| format!("{}: not inside a repository", pkg_dir.display()))?;
    let settings = portage_repo::manifest_settings(&repo_root);
    if !settings.use_manifests {
        println!(
            ">>> Skipping creating Manifest for {}; repository is configured to not use them",
            pkg_dir.display()
        );
        return Ok(0);
    }
    let versions = match read_versions(&pkg_dir, &repo_root, &env.category) {
        Ok(versions) => versions,
        Err(e) => {
            eprintln!("!!! {e}");
            return Ok(1);
        }
    };
    let manifest_path = pkg_dir.join("Manifest");
    let mut existing = ManifestEntries::read(&manifest_path)?;
    if force && let Some(own) = versions.iter().find(|v| v.pf == env.split.pf) {
        for name in &own.names {
            existing.map.remove(&(EntryType::Dist, name.clone()));
        }
    }
    let names: BTreeSet<&String> = versions.iter().flat_map(|v| &v.names).collect();
    let missing = files_to_fetch(&existing, &names, ctx.distdir, &settings.hashes);
    if let Err(code) = fetch_missing(ctx, &env, &versions, &missing, &existing) {
        return Ok(code);
    }
    let inputs = EntryInputs {
        pkg_dir: &pkg_dir,
        distdir: ctx.distdir,
        names: &names,
        existing: &existing,
        fetched: &missing,
    };
    let entries = match build_entries(&inputs, &settings) {
        Ok(entries) => entries,
        Err(e) => {
            eprintln!("!!! {e}");
            return Ok(1);
        }
    };
    println!(">>> Creating Manifest for {}", pkg_dir.display());
    match write_manifest(&manifest_path, &entries, settings.thin) {
        Ok(()) => Ok(0),
        Err(e) => {
            eprintln!("!!! Permission Denied: {e}");
            Ok(1)
        }
    }
}

fn read_versions(pkg_dir: &Path, repo_root: &Path, category: &str) -> Result<Vec<Version>, String> {
    let mut pfs: Vec<String> = std::fs::read_dir(pkg_dir)
        .map_err(|e| format!("{}: {e}", pkg_dir.display()))?
        .flatten()
        .filter_map(|e| {
            let name = e.file_name().to_string_lossy().into_owned();
            name.strip_suffix(".ebuild").map(str::to_string)
        })
        .collect();
    pfs.sort();
    let mut versions = Vec::new();
    for pf in pfs {
        let metadata = portage_repo::repo_aux_metadata(repo_root, category, &pf)
            .map_err(|e| format!("{category}/{pf}: {e}"))?;
        let src_uri = metadata.get("SRC_URI").cloned().unwrap_or_default();
        let names = portage_fetch::flatten_src_uri(&src_uri, |_, _| true)
            .map_err(|e| format!("{category}/{pf}: {e}"))?
            .into_iter()
            .map(|entry| entry.filename)
            .collect::<BTreeSet<_>>()
            .into_iter()
            .collect();
        versions.push(Version {
            pf,
            src_uri,
            restrict: metadata.get("RESTRICT").cloned().unwrap_or_default(),
            names,
        });
    }
    Ok(versions)
}

fn file_size(path: &Path) -> Option<u64> {
    std::fs::metadata(path)
        .ok()
        .filter(|m| m.is_file() && m.len() > 0)
        .map(|m| m.len())
}

/// Whether an entry holds a size and every required hash.
fn entry_is_complete(entry: &portage_fetch::DistfileDigests, required: &[String]) -> bool {
    entry.size > 0 && required.iter().all(|h| entry.hashes.contains_key(h))
}

/// The distfiles to download: no entry and no file; an entry whose file has
/// another size; an incomplete entry and no file.
// Portage: digestgen.py:99-127
fn files_to_fetch(
    existing: &ManifestEntries,
    names: &BTreeSet<&String>,
    distdir: &Path,
    required: &[String],
) -> HashSet<String> {
    let mut missing = HashSet::new();
    for name in names {
        let entry = existing.map.get(&(EntryType::Dist, (*name).clone()));
        let size = file_size(&distdir.join(name));
        let needed = match (entry, size) {
            (None, None) => true,
            (None, Some(_)) => false,
            (Some(e), Some(len)) => e.size != len,
            (Some(e), None) => !entry_is_complete(e, required),
        };
        if needed {
            missing.insert((*name).clone());
        }
    }
    missing
}

/// Downloads the missing files, version by version, without digest checks
/// (the Manifest is made from what arrives). On failure runs `pkg_nofetch`
/// and returns the exit code.
// Portage: digestgen.py:129-183
fn fetch_missing(
    ctx: &DirectCtx<'_>,
    env: &Environment,
    versions: &[Version],
    missing: &HashSet<String>,
    existing: &ManifestEntries,
) -> Result<(), i32> {
    let mut done: HashSet<&String> = HashSet::new();
    for version in versions {
        let wanted: HashSet<String> = version
            .names
            .iter()
            .filter(|n| missing.contains(*n) && !done.contains(n))
            .cloned()
            .collect();
        if wanted.is_empty() {
            continue;
        }
        let options = ebuild_phases::fetch_options_for(ebuild_phases::FetchOptionsForArgs {
            env,
            root: ctx.root,
            distdir: ctx.distdir,
            config_root: ctx.config_root,
            features: ctx.features,
            use_flags: "",
            restrict_mirror: ebuild_phases::restrict_mirror_from_restrict(&version.restrict),
            restrict_fetch: ebuild_phases::restrict_fetch_from_restrict(&version.restrict),
            restrict_primaryuri: ebuild_phases::restrict_primaryuri_from_restrict(
                &version.restrict,
            ),
        });
        let result =
            crate::fetch::fetch_unverified(&env.pkg_dir, &version.src_uri, &wanted, &options);
        if let Err(e) = result {
            report_fetch_failure(ctx, env, &e, existing, version);
            return Err(1);
        }
        done.extend(version.names.iter().filter(|n| wanted.contains(*n)));
    }
    Ok(())
}

fn report_fetch_failure(
    ctx: &DirectCtx<'_>,
    env: &Environment,
    error: &str,
    existing: &ManifestEntries,
    version: &Version,
) {
    let restrict_fetch = ebuild_phases::restrict_fetch_from_restrict(&version.restrict);
    if let Ok(runtime) = ebuild_phases::shared_runtime() {
        runtime.block_on(ebuild_phases::run_nofetch(ebuild_phases::RunNofetchArgs {
            env,
            root: ctx.root,
            debug: ctx.debug,
            config_root: ctx.config_root,
            shell: ctx.shell,
            restrict_fetch,
        }));
    }
    ebuild_phases::remove_nofetch_scratch(env);
    let file = error.split_once(": ").map_or(error, |(file, _)| file);
    eprintln!("!!! Fetch failed for {file}, can't update Manifest");
    let had_entry = existing
        .map
        .contains_key(&(EntryType::Dist, file.to_string()));
    if had_entry && file_size(&ctx.distdir.join(file)).is_some() {
        eprintln!("!!! If you would like to forcefully replace the existing Manifest entry");
        eprintln!("!!! for {file}, use the following command:");
        eprintln!("!!!    ebuild --force {}.ebuild manifest", version.pf);
    }
}

/// What [`build_entries`] reads.
#[derive(Clone, Copy)]
struct EntryInputs<'a> {
    pkg_dir: &'a Path,
    distdir: &'a Path,
    names: &'a BTreeSet<&'a String>,
    existing: &'a ManifestEntries,
    fetched: &'a HashSet<String>,
}

/// The new entry set: kept or freshly hashed `DIST` lines, and on a thick
/// repo the `EBUILD`, `MISC` and `AUX` lines.
// Portage: manifest.py:536-647 (create, _update_thick_pkgdir)
fn build_entries(
    inputs: &EntryInputs<'_>,
    settings: &portage_repo::ManifestSettings,
) -> Result<ManifestEntries, String> {
    let EntryInputs {
        pkg_dir,
        distdir,
        names,
        existing,
        fetched,
    } = *inputs;
    let mut entries = ManifestEntries::default();
    for name in names {
        let path = distdir.join(name);
        let old = existing.map.get(&(EntryType::Dist, (*name).clone()));
        let size = file_size(&path);
        let keep = old.filter(|e| {
            !fetched.contains(*name)
                && entry_is_complete(e, &settings.hashes)
                && size.is_none_or(|len| len == e.size)
        });
        let digests = match (keep, size) {
            (Some(entry), _) => entry.clone(),
            (None, Some(_)) => hash_file(&path, &settings.hashes)?,
            (None, None) => {
                return Err(format!(
                    "File {} doesn't exist, can't update Manifest",
                    path.display()
                ));
            }
        };
        entries
            .map
            .insert((EntryType::Dist, (*name).clone()), digests);
    }
    if !settings.thin {
        for (kind, name, path) in package_files(pkg_dir) {
            entries
                .map
                .insert((kind, name), hash_file(&path, &settings.hashes)?);
        }
    }
    Ok(entries)
}

/// `EBUILD`, `MISC` and `AUX` files of a thick package directory.
// Portage: manifest.py:32-44, 603-647
fn package_files(pkg_dir: &Path) -> Vec<(EntryType, String, PathBuf)> {
    let mut out = Vec::new();
    let mut top: Vec<_> = std::fs::read_dir(pkg_dir)
        .into_iter()
        .flatten()
        .flatten()
        .collect();
    top.sort_by_key(|e| e.file_name());
    for entry in top {
        let name = entry.file_name().to_string_lossy().into_owned();
        if name.starts_with('.') || name == "Manifest" || !entry.path().is_file() {
            continue;
        }
        let kind = if name.ends_with(".ebuild") {
            EntryType::Ebuild
        } else {
            EntryType::Misc
        };
        out.push((kind, name, entry.path()));
    }
    walk_aux(&pkg_dir.join("files"), "", &mut out);
    out
}

fn walk_aux(dir: &Path, prefix: &str, out: &mut Vec<(EntryType, String, PathBuf)>) {
    let mut children: Vec<_> = std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .collect();
    children.sort_by_key(|e| e.file_name());
    for child in children {
        let name = child.file_name().to_string_lossy().into_owned();
        if name.starts_with('.') || name == "CVS" {
            continue;
        }
        let rel = format!("{prefix}{name}");
        if child.path().is_dir() {
            walk_aux(&child.path(), &format!("{rel}/"), out);
        } else if child.path().is_file() && !name.starts_with("digest-") {
            out.push((EntryType::Aux, rel, child.path()));
        }
    }
}

/// Writes the Manifest; an empty set on a thin repo removes an existing
/// file instead of writing an empty one.
// Portage: manifest.py:300-346
fn write_manifest(path: &Path, entries: &ManifestEntries, thin: bool) -> Result<(), String> {
    if entries.map.is_empty() && thin {
        return match std::fs::remove_file(path) {
            Ok(()) => Ok(()),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
            Err(e) => Err(format!("{}: {e}", path.display())),
        };
    }
    write_if_changed(path, &entries.render()).map(|_| ())
}

#[cfg(test)]
mod tests {
    use std::path::{Path, PathBuf};
    use std::process::{Command, Output};

    const FIXTURES: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../../fixtures");

    /// A scratch repo holding the fixture package `dev-libs/p863digest`
    /// (two versions sharing one distfile, no Manifest), plus empty
    /// `distdir` and `tmp`.
    struct Scratch {
        dir: tempfile::TempDir,
    }

    impl Scratch {
        fn new(layout: &str) -> Self {
            let dir = tempfile::tempdir().unwrap();
            let repo = dir.path().join("repo");
            let cache = repo.join("metadata/md5-cache/dev-libs");
            std::fs::create_dir_all(&cache).unwrap();
            std::fs::create_dir_all(repo.join("profiles")).unwrap();
            std::fs::write(repo.join("metadata/layout.conf"), layout).unwrap();
            std::fs::write(repo.join("profiles/repo_name"), "p863scratch\n").unwrap();
            std::fs::write(repo.join("profiles/categories"), "dev-libs\n").unwrap();
            for v in ["1.0", "2.0"] {
                let name = format!("p863digest-{v}");
                std::fs::copy(
                    format!("{FIXTURES}/repo/metadata/md5-cache/dev-libs/{name}"),
                    cache.join(&name),
                )
                .unwrap();
            }
            copy_dir(
                &Path::new(FIXTURES).join("repo/dev-libs/p863digest"),
                &repo.join("dev-libs/p863digest"),
            );
            std::fs::create_dir_all(dir.path().join("distdir")).unwrap();
            std::fs::create_dir_all(dir.path().join("tmp")).unwrap();
            Self { dir }
        }

        fn thin() -> Self {
            Self::new("thin-manifests = true\n")
        }

        fn thick() -> Self {
            Self::new("profile-formats = portage-2\n")
        }

        fn path(&self, rel: &str) -> PathBuf {
            self.dir.path().join(rel)
        }

        fn manifest(&self) -> PathBuf {
            self.path("repo/dev-libs/p863digest/Manifest")
        }

        fn seed_distfiles(&self) {
            for name in ["p863-a-1.0.tar.gz", "p863-c-2.0.tar.gz"] {
                std::fs::copy(
                    format!("{FIXTURES}/distfiles/{name}"),
                    self.path("distdir").join(name),
                )
                .unwrap();
            }
        }

        fn run(&self, version: &str, args: &[&str], mirror: Option<&Path>) -> Output {
            let ebuild = self.path(&format!(
                "repo/dev-libs/p863digest/p863digest-{version}.ebuild"
            ));
            let default_mirror = PathBuf::from(FIXTURES).join("distfiles");
            Command::new(crate::self_exe::built_portuale_bin())
                .arg("ebuild")
                .args(args.iter().filter(|a| a.starts_with("--")))
                .arg(ebuild)
                .args(args.iter().filter(|a| !a.starts_with("--")))
                .env("PORTAGE_TMPDIR", self.path("tmp"))
                .env("DISTDIR", self.path("distdir"))
                .env("GENTOO_MIRRORS", mirror.unwrap_or(&default_mirror))
                .output()
                .unwrap()
        }
    }

    fn copy_dir(from: &Path, to: &Path) {
        std::fs::create_dir_all(to).unwrap();
        for entry in std::fs::read_dir(from).unwrap().flatten() {
            let dest = to.join(entry.file_name());
            if entry.path().is_dir() {
                copy_dir(&entry.path(), &dest);
            } else {
                std::fs::copy(entry.path(), dest).unwrap();
            }
        }
    }

    fn expected(kind: &str) -> String {
        std::fs::read_to_string(format!("{FIXTURES}/digest-expected/{kind}.Manifest")).unwrap()
    }

    fn stderr(out: &Output) -> String {
        String::from_utf8_lossy(&out.stderr).into_owned()
    }

    /// Bytes captured from host Portage 3.0.83 `ebuild ... digest` on the
    /// same package in a thin repo (`LLM/evidence/02.863/s0-portage-digest.txt`).
    #[test]
    fn digest_on_a_thin_repo_writes_dist_lines_for_every_version() {
        let s = Scratch::thin();
        let out = s.run("1.0", &["digest"], None);
        assert!(out.status.success(), "{}", stderr(&out));
        assert_eq!(
            std::fs::read_to_string(s.manifest()).unwrap(),
            expected("thin")
        );
    }

    /// Same, thick repo: AUX, DIST, EBUILD and MISC lines.
    #[test]
    fn digest_on_a_thick_repo_writes_ebuild_aux_misc_and_dist_lines() {
        let s = Scratch::thick();
        let out = s.run("1.0", &["digest"], None);
        assert!(out.status.success(), "{}", stderr(&out));
        assert_eq!(
            std::fs::read_to_string(s.manifest()).unwrap(),
            expected("thick")
        );
        assert!(String::from_utf8_lossy(&out.stdout).contains(">>> Creating Manifest for"));
    }

    #[test]
    fn manifest_is_the_same_command_as_digest() {
        let (a, b) = (Scratch::thin(), Scratch::thin());
        assert!(a.run("1.0", &["digest"], None).status.success());
        assert!(b.run("1.0", &["manifest"], None).status.success());
        assert_eq!(
            std::fs::read(a.manifest()).unwrap(),
            std::fs::read(b.manifest()).unwrap()
        );
    }

    /// D2: an existing complete entry is kept even when a same-size file differs.
    #[test]
    fn digest_keeps_an_entry_whose_same_size_file_differs() {
        let s = Scratch::thin();
        std::fs::write(s.manifest(), expected("thin")).unwrap();
        std::fs::write(s.path("distdir/p863-a-1.0.tar.gz"), "0123456789abcdef").unwrap();
        std::fs::write(s.path("distdir/p863-c-2.0.tar.gz"), "x".repeat(30)).unwrap();
        let out = s.run("1.0", &["digest"], None);
        assert!(out.status.success(), "{}", stderr(&out));
        assert_eq!(
            std::fs::read_to_string(s.manifest()).unwrap(),
            expected("thin")
        );
    }

    #[test]
    fn digest_without_force_keeps_the_entry_of_a_file_it_cannot_see() {
        let s = Scratch::thin();
        std::fs::write(s.manifest(), expected("thin")).unwrap();
        let empty = s.path("empty-mirror");
        let out = s.run("1.0", &["digest"], Some(&empty));
        assert!(out.status.success(), "{}", stderr(&out));
        assert_eq!(
            std::fs::read_to_string(s.manifest()).unwrap(),
            expected("thin")
        );
        assert!(!String::from_utf8_lossy(&out.stdout).contains("Downloading"));
    }

    #[test]
    fn digest_refuses_with_the_force_hint_when_the_file_size_changed() {
        let s = Scratch::thin();
        std::fs::write(s.manifest(), expected("thin")).unwrap();
        std::fs::write(s.path("distdir/p863-a-1.0.tar.gz"), "short").unwrap();
        let empty = s.path("empty-mirror");
        let out = s.run("1.0", &["digest"], Some(&empty));
        assert_eq!(out.status.code(), Some(1));
        let err = stderr(&out);
        assert!(
            err.contains("!!! Fetch failed for p863-a-1.0.tar.gz, can't update Manifest"),
            "{err}"
        );
        assert!(
            err.contains("ebuild --force p863digest-1.0.ebuild manifest"),
            "{err}"
        );
        assert_eq!(
            std::fs::read_to_string(s.manifest()).unwrap(),
            expected("thin")
        );
    }

    fn bogus_manifest() -> String {
        expected("thin")
            .lines()
            .map(|l| format!("{}00\n", &l[..l.len() - 2]))
            .collect()
    }

    #[test]
    fn digest_force_rehashes_and_replaces_the_entry() {
        let s = Scratch::thin();
        s.seed_distfiles();
        std::fs::write(s.manifest(), bogus_manifest()).unwrap();
        assert!(s.run("1.0", &["digest"], None).status.success());
        assert_eq!(
            std::fs::read_to_string(s.manifest()).unwrap(),
            bogus_manifest()
        );
        assert!(s.run("1.0", &["--force", "digest"], None).status.success());
        let got = std::fs::read_to_string(s.manifest()).unwrap();
        let a_line = expected("thin").lines().next().unwrap().to_string();
        assert!(got.starts_with(&a_line), "{got}");
    }

    /// `--force` on 1.0 drops only 1.0's files (a); 2.0's private file (c) keeps its entry.
    #[test]
    fn digest_force_discards_only_this_versions_entries() {
        let s = Scratch::thin();
        s.seed_distfiles();
        std::fs::write(s.manifest(), bogus_manifest()).unwrap();
        assert!(s.run("1.0", &["--force", "digest"], None).status.success());
        let got = std::fs::read_to_string(s.manifest()).unwrap();
        let want: Vec<&str> = expected("thin")
            .lines()
            .map(str::to_owned)
            .collect::<Vec<_>>()
            .leak()
            .iter()
            .map(String::as_str)
            .collect();
        assert_eq!(got.lines().next().unwrap(), want[0]);
        assert_eq!(
            got.lines().nth(1).unwrap(),
            bogus_manifest().lines().nth(1).unwrap()
        );
    }

    #[test]
    fn digest_drops_an_entry_no_ebuild_references() {
        let s = Scratch::thin();
        let extra = format!("{}DIST gone-9.tar.gz 3 SHA512 aa\n", expected("thin"));
        std::fs::write(s.manifest(), extra).unwrap();
        assert!(s.run("1.0", &["digest"], None).status.success());
        assert_eq!(
            std::fs::read_to_string(s.manifest()).unwrap(),
            expected("thin")
        );
    }

    #[test]
    fn digest_with_use_manifests_false_skips() {
        let s = Scratch::new("use-manifests = false\n");
        let out = s.run("1.0", &["digest"], None);
        assert!(out.status.success());
        assert!(
            String::from_utf8_lossy(&out.stdout)
                .contains("; repository is configured to not use them")
        );
        assert!(!s.manifest().exists());
    }

    #[test]
    fn digest_refuses_a_manifest_with_a_foreign_tag_naming_the_line() {
        let s = Scratch::thin();
        std::fs::write(s.manifest(), "DATA x 1 SHA512 aa\n").unwrap();
        let out = s.run("1.0", &["digest"], None);
        assert_eq!(out.status.code(), Some(1));
        assert!(
            stderr(&out).contains("DATA x 1 SHA512 aa"),
            "{}",
            stderr(&out)
        );
    }

    /// D3: a file with no entry is downloaded and gets one.
    #[test]
    fn digest_accepts_a_file_with_no_entry_and_creates_it() {
        let s = Scratch::thin();
        let out = s.run("2.0", &["digest"], None);
        assert!(out.status.success(), "{}", stderr(&out));
        assert!(s.path("distdir/p863-c-2.0.tar.gz").is_file());
        assert!(
            std::fs::read_to_string(s.manifest())
                .unwrap()
                .contains("DIST p863-c-2.0.tar.gz 30 ")
        );
    }

    /// Property check: what `digest` wrote is what `fetch` verifies.
    #[test]
    fn manifest_written_by_digest_is_accepted_by_fetch() {
        let s = Scratch::thick();
        assert!(s.run("2.0", &["digest"], None).status.success());
        for f in ["p863-a-1.0.tar.gz", "p863-c-2.0.tar.gz"] {
            std::fs::remove_file(s.path("distdir").join(f)).unwrap();
        }
        let out = s.run("2.0", &["fetch"], None);
        assert!(out.status.success(), "{}", stderr(&out));
        assert!(s.path("distdir/p863-c-2.0.tar.gz").is_file());
    }

    /// D6: `--skip-manifest` fetches a file that has no entry, with a notice.
    #[test]
    fn fetch_skip_manifest_accepts_a_file_without_an_entry() {
        let s = Scratch::thin();
        let refused = s.run("1.0", &["fetch"], None);
        assert_eq!(refused.status.code(), Some(1));
        let out = s.run("1.0", &["--skip-manifest", "fetch"], None);
        assert!(out.status.success(), "{}", stderr(&out));
        assert!(stderr(&out).contains("!!! --skip-manifest: distfile digests are not verified"));
        assert!(s.path("distdir/p863-a-1.0.tar.gz").is_file());
    }
}
