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
use std::process::Command;

/// One ebuild of the package directory and the distfiles it names.
struct Version {
    pf: String,
    src_uri: String,
    restrict: String,
    names: Vec<String>,
}

/// Plain inputs of [`digest_package`]: everything the digest run reads
/// from the invocation, so the scheduler's source-build entry can call it
/// without a `DirectCtx` (which exists only on the standalone path).
#[derive(Clone, Copy)]
pub(crate) struct DigestArgs<'a> {
    pub(crate) ebuild_path: &'a Path,
    pub(crate) portage_tmpdir: &'a Path,
    pub(crate) distdir: &'a Path,
    pub(crate) root: &'a Path,
    pub(crate) config_root: &'a Path,
    pub(crate) features: &'a str,
    pub(crate) shell: ebuild_phases::ShellBackend,
    pub(crate) debug: bool,
}

/// Runs `digest`/`manifest`. `force` drops this ebuild's own `DIST` entries
/// first, so its files are hashed again.
// Portage: doebuild.py:1455-1462; bin/ebuild:221-247
pub(crate) fn run_digest(ctx: &DirectCtx<'_>, force: bool) -> Result<i32, String> {
    digest_package(
        DigestArgs {
            ebuild_path: ctx.ebuild_path,
            portage_tmpdir: ctx.portage_tmpdir,
            distdir: ctx.distdir,
            root: ctx.root,
            config_root: ctx.config_root,
            features: ctx.features,
            shell: ctx.shell,
            debug: ctx.debug,
        },
        force,
    )
}

/// The digest run over plain inputs; [`run_digest`] is the thin wrapper
/// for the standalone path.
pub(crate) fn digest_package(args: DigestArgs<'_>, force: bool) -> Result<i32, String> {
    let DigestArgs {
        ebuild_path,
        portage_tmpdir,
        distdir,
        ..
    } = args;
    let env = ebuild_phases::compute_environment(ebuild_path, portage_tmpdir)?;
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
    let mut existing = read_existing(&manifest_path)?;
    if force && let Some(own) = versions.iter().find(|v| v.pf == env.split.pf) {
        for name in &own.names {
            existing.map.remove(&(EntryType::Dist, name.clone()));
        }
    }
    let names: BTreeSet<&String> = versions.iter().flat_map(|v| &v.names).collect();
    let missing = files_to_fetch(&existing, &names, distdir, &settings.hashes);
    if let Err(code) = fetch_missing(&args, &env, &versions, &missing, &existing) {
        return Ok(code);
    }
    let inputs = EntryInputs {
        pkg_dir: &pkg_dir,
        distdir,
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
    let write_result = if settings.sign_manifests {
        write_manifest_signed(&manifest_path, &entries, settings.thin, &repo_root)
    } else {
        write_manifest(&manifest_path, &entries, settings.thin)
            .map_err(|e| format!("Permission Denied: {e}"))
    };
    match write_result {
        Ok(()) => Ok(0),
        Err(e) => {
            eprintln!("!!! {e}");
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
    args: &DigestArgs<'_>,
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
            root: args.root,
            distdir: args.distdir,
            config_root: args.config_root,
            features: args.features,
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
            report_fetch_failure(args, env, &e, existing, version);
            return Err(1);
        }
        done.extend(version.names.iter().filter(|n| wanted.contains(*n)));
    }
    Ok(())
}

fn report_fetch_failure(
    args: &DigestArgs<'_>,
    env: &Environment,
    error: &str,
    existing: &ManifestEntries,
    version: &Version,
) {
    let restrict_fetch = ebuild_phases::restrict_fetch_from_restrict(&version.restrict);
    if let Ok(runtime) = ebuild_phases::shared_runtime() {
        runtime.block_on(ebuild_phases::run_nofetch(ebuild_phases::RunNofetchArgs {
            env,
            root: args.root,
            debug: args.debug,
            config_root: args.config_root,
            shell: args.shell,
            restrict_fetch,
        }));
    }
    ebuild_phases::remove_nofetch_scratch(env);
    let file = error.split_once(": ").map_or(error, |(file, _)| file);
    eprintln!("!!! Fetch failed for {file}, can't update Manifest");
    let had_entry = existing
        .map
        .contains_key(&(EntryType::Dist, file.to_string()));
    if had_entry && file_size(&args.distdir.join(file)).is_some() {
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

/// Reads the on-disk Manifest for the keep-decisions, through a clearsigned
/// file when the repo signs: armor lines are dropped like Portage's
/// `_strip_sig` (only `AUX MISC DIST EBUILD` lines are entries) and the
/// survivors parse with [`ManifestEntries::read`]'s rules, so an unsigned
/// file takes the exact old path.
fn read_existing(path: &Path) -> Result<ManifestEntries, String> {
    let raw = match std::fs::read(path) {
        Ok(raw) => raw,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            return Ok(ManifestEntries::default());
        }
        Err(e) => return Err(format!("{}: {e}", path.display())),
    };
    if !is_signed(&raw) {
        return ManifestEntries::read(path);
    }
    let text = String::from_utf8_lossy(&raw);
    let mut entries = ManifestEntries::default();
    for (number, line) in text.lines().enumerate() {
        if !is_entry_line(line) {
            continue;
        }
        let parts: Vec<&str> = line.split_whitespace().collect();
        let bad = || {
            format!(
                "{}:{}: cannot keep Manifest line {line:?} (only AUX, DIST, EBUILD and MISC entries are written)",
                path.display(),
                number + 1
            )
        };
        let kind = match parts[0] {
            "AUX" => EntryType::Aux,
            "DIST" => EntryType::Dist,
            "EBUILD" => EntryType::Ebuild,
            _ => EntryType::Misc,
        };
        let size = parts
            .get(2)
            .and_then(|s| s.parse::<u64>().ok())
            .ok_or_else(bad)?;
        let hashes = parts[3..]
            .chunks(2)
            .filter(|pair| pair.len() == 2)
            .map(|pair| (pair[0].to_string(), pair[1].to_string()))
            .collect();
        entries.map.insert(
            (kind, parts[1].to_string()),
            portage_fetch::DistfileDigests { size, hashes },
        );
    }
    Ok(entries)
}

/// Whether `raw` is a clearsigned Manifest: its first line carries the PGP
/// header.
// Portage: ManifestTask._need_signature, ManifestTask.py:232-244
fn is_signed(raw: &[u8]) -> bool {
    raw.split(|b| *b == b'\n')
        .next()
        .is_some_and(|first| String::from_utf8_lossy(first).contains("BEGIN PGP SIGNED MESSAGE"))
}

/// Whether `line` is a Manifest entry line, the keep-rule of Portage's
/// signature strip: only the four entry tags followed by a space.
// Portage: ManifestTask._manifest_line_re, ManifestTask._strip_sig
fn is_entry_line(line: &str) -> bool {
    ["AUX ", "MISC ", "DIST ", "EBUILD "]
        .iter()
        .any(|prefix| line.starts_with(prefix))
}

/// The entry lines of a clearsigned Manifest, in file order: the unsigned
/// text a fresh render is compared against for the re-sign decision.
fn strip_signature(text: &str) -> String {
    let mut out = String::new();
    for line in text.lines() {
        if is_entry_line(line) {
            out.push_str(line);
            out.push('\n');
        }
    }
    out
}

/// The `PORTAGE_GPG_KEY` signing key (fingerprint or key id), or an error
/// naming it and what to set: signing was requested by the repo but no key
/// is configured.
fn signing_key(manifest_path: &Path) -> Result<String, String> {
    std::env::var("PORTAGE_GPG_KEY")
        .ok()
        .map(|key| key.trim().to_string())
        .filter(|key| !key.is_empty())
        .ok_or_else(|| {
            format!(
                "{}: sign-manifests is set but no signing key is configured; set PORTAGE_GPG_KEY to the fingerprint (or key id) of the key to sign with, and PORTAGE_GPG_DIR to the keyring directory holding it",
                manifest_path.display()
            )
        })
}

/// The `PORTAGE_GPG_DIR` keyring: honored as given when absolute, resolved
/// against the repo when relative, so a digest run never depends on the
/// caller's working directory. `None` when unset: gpg uses its own default.
fn gpg_homedir(repo_root: &Path) -> Option<PathBuf> {
    let dir = std::env::var("PORTAGE_GPG_DIR")
        .ok()
        .filter(|dir| !dir.trim().is_empty())?;
    let path = PathBuf::from(&dir);
    Some(if path.is_absolute() {
        path
    } else {
        repo_root.join(path)
    })
}

/// Clear-signs `plain` with the system `gpg`, mirroring
/// `PORTAGE_GPG_SIGNING_COMMAND`: SHA512 clearsign, `--yes`, the key as
/// `--default-key`, the keyring as `--homedir`. The text rides on stdin and
/// the signed bytes come back on stdout, so the Manifest on disk is only
/// replaced on success, by the caller's atomic write.
// Portage: cnf/make.globals:153, ManifestTask._start_gpg_proc
fn clearsign(plain: &[u8], key: &str, homedir: Option<&Path>) -> Result<Vec<u8>, String> {
    let mut command = Command::new("gpg");
    command.args([
        "--sign",
        "--digest-algo",
        "SHA512",
        "--clearsign",
        "--yes",
        "--default-key",
        key,
    ]);
    if let Some(home) = homedir {
        command.arg("--homedir").arg(home);
    }
    let mut child = command
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .map_err(|e| format!("cannot run gpg ({e}); install GnuPG to sign Manifests"))?;
    if let Some(mut stdin) = child.stdin.take() {
        use std::io::Write;
        let _ = stdin.write_all(plain);
    }
    let output = child
        .wait_with_output()
        .map_err(|e| format!("waiting for gpg: {e}"))?;
    if output.status.success() {
        return Ok(output.stdout);
    }
    Err(format!(
        "signing the Manifest failed ({}): {}",
        output.status,
        String::from_utf8_lossy(&output.stderr).trim()
    ))
}

/// The key id the on-disk Manifest is signed with, parsed from
/// `gpg --verify` output like Portage's `_check_sig_key`: the first
/// all-uppercase-hex token of key-id length. `None` when gpg is missing,
/// the signature does not verify, or no key id is found, so the caller
/// re-signs instead of skipping.
// Portage: ManifestTask._check_sig_key, _parse_gpg_key
fn existing_signature_key(path: &Path, homedir: Option<&Path>) -> Option<String> {
    let mut command = Command::new("gpg");
    if let Some(home) = homedir {
        command.arg("--homedir").arg(home);
    }
    let output = command
        .arg("--verify")
        .arg(path)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .output()
        .ok()?;
    if !output.status.success() {
        return None;
    }
    let mut combined = output.stdout;
    combined.extend_from_slice(&output.stderr);
    String::from_utf8_lossy(&combined)
        .split_whitespace()
        .find(|token| is_gpg_key_id(token))
        .map(normalize_gpg_key)
}

/// Whether `token` looks like a GPG key id to Portage's parser: hex of
/// 8/16/24/32/40 characters.
fn is_gpg_key_id(token: &str) -> bool {
    matches!(token.len(), 8 | 16 | 24 | 32 | 40)
        && token
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'A'..=b'F').contains(&b))
}

/// The key-id comparison form: uppercase, no `0x` prefix, no trailing `!`.
// Portage: ManifestTask._normalize_gpg_key
fn normalize_gpg_key(key: &str) -> String {
    key.to_uppercase()
        .strip_prefix("0X")
        .map(str::to_string)
        .unwrap_or_else(|| key.to_uppercase())
        .trim_end_matches('!')
        .to_string()
}

/// Writes the Manifest clear-signed: a thin repo with no entries keeps the
/// unsigned removal; an on-disk Manifest already signed by this key over
/// these entries is left untouched (byte-identical, mtime kept); anything
/// else is signed fresh, which strips a stale signature by replacing it.
fn write_manifest_signed(
    path: &Path,
    entries: &ManifestEntries,
    thin: bool,
    repo_root: &Path,
) -> Result<(), String> {
    if entries.map.is_empty() && thin {
        return match std::fs::remove_file(path) {
            Ok(()) => Ok(()),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
            Err(e) => Err(format!("{}: {e}", path.display())),
        };
    }
    let plain = entries.render();
    let key = signing_key(path)?;
    let homedir = gpg_homedir(repo_root);
    if let Ok(raw) = std::fs::read(path)
        && is_signed(&raw)
        && strip_signature(&String::from_utf8_lossy(&raw)) == plain
        && existing_signature_key(path, homedir.as_deref()) == Some(normalize_gpg_key(&key))
    {
        return Ok(());
    }
    let signed = clearsign(plain.as_bytes(), &key, homedir.as_deref())?;
    portage_fetch::manifest_write::write_atomic(path, &signed)
}

#[cfg(test)]
mod tests {
    use super::strip_signature;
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

        fn signed() -> Self {
            Self::new("profile-formats = portage-2\nsign-manifests = true\n")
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
            self.run_env(version, args, mirror, &[])
        }

        /// [`run`] with the child's environment adjusted (`Some` sets, `None`
        /// removes), so signing tests control `PORTAGE_GPG_KEY` and
        /// `PORTAGE_GPG_DIR` without touching the process environment.
        fn run_env(
            &self,
            version: &str,
            args: &[&str],
            mirror: Option<&Path>,
            env: &[(&str, Option<&str>)],
        ) -> Output {
            self.run_env_in(version, args, mirror, env, None)
        }

        /// [`run_env`] from `cwd` (`None` keeps the test process's own), so a
        /// test can prove a path is resolved against the repo, not the caller.
        // The four run knobs plus cwd are all distinct test intents; a struct
        // would only move them one line down.
        #[allow(clippy::too_many_arguments)]
        fn run_env_in(
            &self,
            version: &str,
            args: &[&str],
            mirror: Option<&Path>,
            env: &[(&str, Option<&str>)],
            cwd: Option<&Path>,
        ) -> Output {
            let ebuild = self.path(&format!(
                "repo/dev-libs/p863digest/p863digest-{version}.ebuild"
            ));
            let default_mirror = PathBuf::from(FIXTURES).join("distfiles");
            let mut command = Command::new(crate::self_exe::built_portuale_bin());
            command
                .arg("ebuild")
                .args(args.iter().filter(|a| a.starts_with("--")))
                .arg(ebuild)
                .args(args.iter().filter(|a| !a.starts_with("--")))
                .env_remove("EBUILD_DEFAULT_OPTS")
                .env("PORTAGE_TMPDIR", self.path("tmp"))
                .env("DISTDIR", self.path("distdir"))
                .env("GENTOO_MIRRORS", mirror.unwrap_or(&default_mirror));
            if let Some(dir) = cwd {
                command.current_dir(dir);
            }
            for (key, value) in env {
                match value {
                    Some(value) => {
                        command.env(key, value);
                    }
                    None => {
                        command.env_remove(key);
                    }
                }
            }
            command.output().unwrap()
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

    /// Property check (always pinned): a Manifest written under a
    /// `manifest-hashes` list naming hashes beyond the old BLAKE2B/SHA512
    /// pair is accepted by `fetch`'s verify. Host Portage 3.0.83 with
    /// `manifest-hashes = "SHA256 WHIRLPOOL BLAKE2B SHA512"` wrote all four
    /// on every entry and accepted them (`LLM/evidence/02.941`,
    /// `host-digest-4hashes.Manifest.txt`), so that output is the oracle:
    /// no old-pair-only assumption may survive in the verify path.
    #[test]
    fn manifest_written_with_new_hash_names_is_accepted_by_fetch() {
        let s = Scratch::new(
            "thin-manifests = true\nmanifest-hashes = SHA256 WHIRLPOOL BLAKE2B SHA512\n",
        );
        assert!(s.run("2.0", &["digest"], None).status.success());
        let text = std::fs::read_to_string(s.manifest()).unwrap();
        for name in ["BLAKE2B", "SHA256", "SHA512", "WHIRLPOOL"] {
            assert!(
                text.contains(&format!(" {name} ")),
                "{name} missing: {text}"
            );
        }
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

    /// A throwaway OpenPGP signing key in `home`, returning its fingerprint:
    /// `gpg --gen-key` with `%no-protection` needs no agent or passphrase.
    fn generate_signing_key(home: &Path) -> String {
        std::fs::create_dir_all(home).unwrap();
        let params = home.join("gen-params");
        std::fs::write(
            &params,
            "Key-Type: RSA\nKey-Length: 2048\nName-Real: Portuale Test\nName-Email: portuale-944-test@example.invalid\nExpire-Date: 0\n%no-protection\n%commit\n",
        )
        .unwrap();
        let generated = Command::new("gpg")
            .args(["--batch", "--pinentry-mode", "loopback", "--homedir"])
            .arg(home)
            .arg("--gen-key")
            .arg(&params)
            .output()
            .unwrap();
        assert!(
            generated.status.success(),
            "gen-key: {}",
            String::from_utf8_lossy(&generated.stderr)
        );
        let listed = Command::new("gpg")
            .args(["--batch", "--homedir"])
            .arg(home)
            .args([
                "--with-colons",
                "--list-keys",
                "portuale-944-test@example.invalid",
            ])
            .output()
            .unwrap();
        assert!(listed.status.success());
        String::from_utf8_lossy(&listed.stdout)
            .lines()
            .filter(|line| line.starts_with("fpr:"))
            .find_map(|line| {
                line.split(':')
                    .nth(9)
                    .filter(|fp| fp.len() == 40)
                    .map(str::to_string)
            })
            .expect("gen-key left no fingerprint")
    }

    /// Best-effort `gpg-agent` shutdown for a test homedir: signing
    /// daemonizes one, and a `TempDir` drop must not leave it running.
    fn kill_gpg_agent(home: &Path) {
        let _ = Command::new("gpgconf")
            .arg("--homedir")
            .arg(home)
            .args(["--kill", "all"])
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .status();
    }

    /// [`generate_signing_key`] in a scratch homedir. `None` when `gpg` is
    /// missing; callers skip with a note.
    fn test_signing_key() -> Option<(tempfile::TempDir, String)> {
        if Command::new("gpg").arg("--version").output().is_err() {
            return None;
        }
        let home = tempfile::tempdir().unwrap();
        let fingerprint = generate_signing_key(home.path());
        Some((home, fingerprint))
    }

    /// Without the `sign-manifests` key the Manifest is today's unsigned
    /// bytes, with the signing variables absent from the environment.
    #[test]
    fn digest_unsigned_is_byte_identical_without_the_key() {
        let s = Scratch::thick();
        let out = s.run_env(
            "1.0",
            &["digest"],
            None,
            &[("PORTAGE_GPG_KEY", None), ("PORTAGE_GPG_DIR", None)],
        );
        assert!(out.status.success(), "{}", stderr(&out));
        let text = std::fs::read_to_string(s.manifest()).unwrap();
        assert_eq!(text, expected("thick"));
        assert!(
            !text.contains("BEGIN PGP"),
            "unsigned Manifest carries a signature"
        );
    }

    /// With `sign-manifests = true` and a key, digest clear-signs the
    /// package Manifest inline, and host `gpg --verify` accepts it; a
    /// second run with the same key leaves the bytes untouched. Skipped
    /// with a note when `gpg` is missing.
    #[test]
    fn digest_signs_and_portage_verifies() {
        let Some((home, fingerprint)) = test_signing_key() else {
            eprintln!("note: skipping: gpg is not installed");
            return;
        };
        let dir = home.path().to_str().unwrap().to_string();
        let s = Scratch::signed();
        let key_env = || {
            [
                ("PORTAGE_GPG_KEY", Some(fingerprint.as_str())),
                ("PORTAGE_GPG_DIR", Some(dir.as_str())),
            ]
        };
        let out = s.run_env("1.0", &["digest"], None, &key_env());
        assert!(out.status.success(), "{}", stderr(&out));
        let signed = std::fs::read_to_string(s.manifest()).unwrap();
        assert!(
            signed.starts_with("-----BEGIN PGP SIGNED MESSAGE-----\n"),
            "{signed}"
        );
        assert_eq!(strip_signature(&signed), expected("thick"));
        let verify = Command::new("gpg")
            .arg("--homedir")
            .arg(home.path())
            .args(["--status-fd", "2", "--verify"])
            .arg(s.manifest())
            .output()
            .unwrap();
        assert!(
            verify.status.success(),
            "gpg --verify: {}",
            String::from_utf8_lossy(&verify.stderr)
        );
        // Locale-independent verdict (`[GNUPG:] GOODSIG`), not gpg's translated line.
        assert!(
            String::from_utf8_lossy(&verify.stderr).contains("[GNUPG:] GOODSIG"),
            "{}",
            String::from_utf8_lossy(&verify.stderr)
        );
        let before = std::fs::read(s.manifest()).unwrap();
        let again = s.run_env("1.0", &["digest"], None, &key_env());
        assert!(again.status.success(), "{}", stderr(&again));
        assert_eq!(std::fs::read(s.manifest()).unwrap(), before);
        kill_gpg_agent(home.path());
    }

    /// With `sign-manifests = true` but no `PORTAGE_GPG_KEY`, digest
    /// refuses with a message naming the missing key and what to set.
    #[test]
    fn digest_without_a_key_fails_with_an_actionable_message() {
        let s = Scratch::signed();
        let out = s.run_env(
            "1.0",
            &["digest"],
            None,
            &[("PORTAGE_GPG_KEY", None), ("PORTAGE_GPG_DIR", None)],
        );
        assert_eq!(out.status.code(), Some(1));
        let err = stderr(&out);
        assert!(err.contains("PORTAGE_GPG_KEY"), "{err}");
        assert!(err.contains("PORTAGE_GPG_DIR"), "{err}");
        assert!(!s.manifest().exists());
    }

    /// A relative `PORTAGE_GPG_DIR` resolves against the repo root, never the
    /// caller's working directory: `keys` signs from an unrelated cwd.
    #[test]
    fn digest_resolves_a_relative_keyring_against_the_repo_not_the_cwd() {
        let s = Scratch::signed();
        let fingerprint = generate_signing_key(&s.path("repo/keys"));
        std::fs::create_dir_all(s.path("elsewhere")).unwrap();
        let out = s.run_env_in(
            "1.0",
            &["digest"],
            None,
            &[
                ("PORTAGE_GPG_KEY", Some(fingerprint.as_str())),
                ("PORTAGE_GPG_DIR", Some("keys")),
            ],
            Some(&s.path("elsewhere")),
        );
        assert!(out.status.success(), "{}", stderr(&out));
        let signed = std::fs::read_to_string(s.manifest()).unwrap();
        assert!(
            signed.starts_with("-----BEGIN PGP SIGNED MESSAGE-----\n"),
            "{signed}"
        );
        assert_eq!(strip_signature(&signed), expected("thick"));
        kill_gpg_agent(&s.path("repo/keys"));
    }
}
