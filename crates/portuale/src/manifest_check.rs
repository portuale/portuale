//! GLEP 74 file verification for a thick package directory.
//!
//! Before any phase of a package from a thick repository, every file in
//! the package directory is checked against its package Manifest: a
//! listed file that is missing, or differs in size or any checksum,
//! fails, and a file present on disk but not listed fails (`MISC`
//! included). Dot names are always skipped and `IGNORE` entries always
//! succeed. A thick directory with no Manifest at all fails.
//!
//! Thin repositories list only `DIST` and skip the check entirely, like
//! directories outside any repository. `DIST` verification stays in the
//! fetch path.
// Portage: manifest.py, digestcheck.py; GLEP 74, File verification

use crate::ebuild_cli::Route;
use portage_fetch::manifest_write::{EntryType, ManifestEntries};
use std::path::{Path, PathBuf};

/// One failing file, or the Manifest itself.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum TreeDigestError {
    Unlisted {
        file: PathBuf,
        manifest: PathBuf,
    },
    Missing {
        file: PathBuf,
        manifest: PathBuf,
    },
    SizeMismatch {
        file: PathBuf,
        manifest: PathBuf,
        expected: u64,
        got: u64,
    },
    HashMismatch {
        file: PathBuf,
        manifest: PathBuf,
        algo: String,
        expected: String,
        got: String,
    },
    NoManifest {
        manifest: PathBuf,
        layout: PathBuf,
    },
    InvalidManifest {
        text: String,
    },
}

impl std::fmt::Display for TreeDigestError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            TreeDigestError::Unlisted { file, manifest } => write!(
                f,
                "!!! {}: not listed in the Manifest ({})",
                file.display(),
                manifest.display()
            ),
            TreeDigestError::Missing { file, manifest } => write!(
                f,
                "!!! {}: listed in the Manifest but missing ({})",
                file.display(),
                manifest.display()
            ),
            TreeDigestError::SizeMismatch {
                file,
                manifest,
                expected,
                got,
            } => write!(
                f,
                "!!! {}: size differs (expected {expected}, got {got}) ({})",
                file.display(),
                manifest.display()
            ),
            TreeDigestError::HashMismatch {
                file,
                manifest,
                algo,
                expected,
                got,
            } => write!(
                f,
                "!!! {}: {algo} differs (expected {expected}, got {got}) ({})",
                file.display(),
                manifest.display()
            ),
            TreeDigestError::NoManifest { manifest, layout } => write!(
                f,
                "!!! {}: missing; run 'ebuild <file> manifest' to write it, \
                 or set 'thin-manifests = true' in {}",
                manifest.display(),
                layout.display()
            ),
            TreeDigestError::InvalidManifest { text } => write!(f, "!!! {text}"),
        }
    }
}

/// Whether `route` reads the package directory and so needs the tree
/// check. Writers (`digest`/`manifest`), non-readers (`clean`, `help`),
/// image-only merges (`qmerge`), teardown (`unmerge`) and refusals skip.
pub(crate) fn route_needs_tree_check(route: &Route) -> bool {
    matches!(
        route,
        Route::Phase
            | Route::Standalone
            | Route::Merge
            | Route::Package
            | Route::Instprep
            | Route::Fetch
            | Route::Fetchall
            | Route::Nofetch
    )
}

/// GLEP 74 rules 1-3 for the package directory: every on-disk tree file
/// must be listed with matching size and checksums, every listed tree
/// entry must exist, `IGNORE` and dot names always succeed.
pub(crate) fn check_tree_digests(
    pkg_dir: &Path,
    manifest: &Path,
) -> Result<(), Vec<TreeDigestError>> {
    let Some(repo_root) = crate::ebuild_phases::repo_root_for(pkg_dir) else {
        return Ok(());
    };
    let settings = portage_repo::manifest_settings(&repo_root);
    if settings.thin || !settings.use_manifests {
        return Ok(());
    }
    let (entries, ignores) = read_tree_manifest(manifest, &repo_root)?;
    let mut errors = Vec::new();
    let mut seen = std::collections::BTreeSet::new();
    for (kind, name, path) in disk_files(pkg_dir) {
        let pkg_rel = display_rel(kind, &name);
        if is_dotted(&pkg_rel) || is_ignored(&pkg_rel, &name, &ignores) {
            continue;
        }
        seen.insert((kind, name.clone()));
        let Some(digests) = entries.map.get(&(kind, name.clone())) else {
            errors.push(TreeDigestError::Unlisted {
                file: path,
                manifest: manifest.to_path_buf(),
            });
            continue;
        };
        match portage_fetch::verify_digests(&path, digests) {
            Ok(()) => {}
            Err(portage_fetch::Error::SizeMismatch { expected, got, .. }) => {
                errors.push(TreeDigestError::SizeMismatch {
                    file: path,
                    manifest: manifest.to_path_buf(),
                    expected,
                    got: got as u64,
                });
            }
            Err(portage_fetch::Error::HashMismatch {
                algo,
                expected,
                actual,
                ..
            }) => errors.push(TreeDigestError::HashMismatch {
                file: path,
                manifest: manifest.to_path_buf(),
                algo,
                expected,
                got: actual,
            }),
            Err(_) => errors.push(TreeDigestError::Missing {
                file: path,
                manifest: manifest.to_path_buf(),
            }),
        }
    }
    for (kind, name) in entries.map.keys() {
        if *kind == EntryType::Dist {
            continue;
        }
        let pkg_rel = display_rel(*kind, name);
        if is_dotted(&pkg_rel)
            || is_ignored(&pkg_rel, name, &ignores)
            || seen.contains(&(*kind, name.clone()))
        {
            continue;
        }
        errors.push(TreeDigestError::Missing {
            file: pkg_dir.join(&pkg_rel),
            manifest: manifest.to_path_buf(),
        });
    }
    if errors.is_empty() {
        Ok(())
    } else {
        Err(errors)
    }
}

/// The merge-path guard shared by the scheduler's source-build funnels
/// (`build_one_source_entry` for `-jN` and captured serial builds,
/// `merge_one_source_entry` for the foreground serial loop): after the
/// pre-build `clean`, before the `install` chain, the package directory
/// must verify against its Manifest. Binary merges never reach here (no
/// repository package directory is used); `--buildpkgonly` source builds
/// and the up-front `pkg_pretend` pass do not pass either funnel.
pub(crate) fn check_source_build(ebuild_path: &Path) -> Result<(), String> {
    let Some(pkg_dir) = ebuild_path.parent() else {
        return Ok(());
    };
    check_tree_digests(pkg_dir, &pkg_dir.join("Manifest")).map_err(|errors| {
        errors
            .iter()
            .map(|error| error.to_string())
            .collect::<Vec<_>>()
            .join("\n")
    })
}

/// The Manifest entries plus the `IGNORE` paths. A clearsigned Manifest
/// parses like the digest keep-path (armor lines dropped); an unsigned
/// one refuses a foreign tag naming the line, like the entry reader.
fn read_tree_manifest(
    manifest: &Path,
    repo_root: &Path,
) -> Result<(ManifestEntries, Vec<String>), Vec<TreeDigestError>> {
    let raw = match std::fs::read(manifest) {
        Ok(raw) => raw,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            return Err(vec![TreeDigestError::NoManifest {
                manifest: manifest.to_path_buf(),
                layout: repo_root.join("metadata/layout.conf"),
            }]);
        }
        Err(e) => {
            return Err(vec![TreeDigestError::InvalidManifest {
                text: format!("{}: {e}", manifest.display()),
            }]);
        }
    };
    let signed = raw
        .split(|b| *b == b'\n')
        .next()
        .is_some_and(|first| String::from_utf8_lossy(first).contains("BEGIN PGP SIGNED MESSAGE"));
    let text = String::from_utf8_lossy(&raw);
    let mut entries = ManifestEntries::default();
    let mut ignores = Vec::new();
    for (number, line) in text.lines().enumerate() {
        if line.trim().is_empty() {
            continue;
        }
        let parts: Vec<&str> = line.split_whitespace().collect();
        if parts.is_empty() {
            continue;
        }
        if parts[0] == "IGNORE" {
            if let Some(path) = parts.get(1) {
                ignores.push(path.to_string());
            }
            continue;
        }
        let kind = match parts[0] {
            "AUX" => EntryType::Aux,
            "DIST" => EntryType::Dist,
            "EBUILD" => EntryType::Ebuild,
            "MISC" => EntryType::Misc,
            _ => {
                if signed {
                    continue;
                }
                return Err(vec![TreeDigestError::InvalidManifest {
                    text: format!(
                        "{}:{}: cannot verify Manifest line {line:?} \
                         (only AUX, DIST, EBUILD, MISC and IGNORE entries are read)",
                        manifest.display(),
                        number + 1
                    ),
                }]);
            }
        };
        let size = match parts.get(2).and_then(|s| s.parse::<u64>().ok()) {
            Some(size) => size,
            None => {
                if signed {
                    continue;
                }
                return Err(vec![TreeDigestError::InvalidManifest {
                    text: format!(
                        "{}:{}: cannot verify Manifest line {line:?} \
                         (only AUX, DIST, EBUILD, MISC and IGNORE entries are read)",
                        manifest.display(),
                        number + 1
                    ),
                }]);
            }
        };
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
    Ok((entries, ignores))
}

/// The tree files a thick Manifest lists, mirroring the digest writer:
// Portage: manifest.py:32-44, 603-647
///
/// The `String` is the Manifest-form name: the basename for `EBUILD` and
/// `MISC`, the `files/`-relative path for `AUX` (Portage writes bare
/// `p.patch`, never `files/p.patch`).
fn disk_files(pkg_dir: &Path) -> Vec<(EntryType, String, PathBuf)> {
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

/// The package-dir-relative path: `AUX` names resolve under `files/`.
fn display_rel(kind: EntryType, name: &str) -> String {
    if kind == EntryType::Aux {
        format!("files/{name}")
    } else {
        name.to_string()
    }
}

/// Whether any path segment starts with a dot; GLEP 74 skips those names.
fn is_dotted(rel: &str) -> bool {
    rel.split('/').any(|part| part.starts_with('.'))
}

/// Whether `rel` (package-dir-relative, plus the bare `AUX` name) is the
/// ignored path itself or inside an ignored directory. GLEP 74 paths are
/// relative to the Manifest directory, so `IGNORE files/extra.patch` and
/// the bare `IGNORE extra.patch` both cover an `AUX` file.
fn is_ignored(pkg_rel: &str, name: &str, ignores: &[String]) -> bool {
    ignores.iter().any(|ignore| {
        pkg_rel == ignore
            || pkg_rel.starts_with(&format!("{ignore}/"))
            || name == ignore
            || name.starts_with(&format!("{ignore}/"))
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use portage_fetch::manifest_write::hash_file;

    const HASHES: [&str; 2] = ["BLAKE2B", "SHA512"];

    struct Scratch {
        dir: tempfile::TempDir,
    }

    impl Scratch {
        fn new(layout: &str) -> Self {
            let dir = tempfile::tempdir().unwrap();
            let repo = dir.path().join("repo");
            std::fs::create_dir_all(repo.join("profiles")).unwrap();
            std::fs::create_dir_all(repo.join("metadata")).unwrap();
            std::fs::write(repo.join("metadata/layout.conf"), layout).unwrap();
            std::fs::write(repo.join("profiles/repo_name"), "checkscratch\n").unwrap();
            std::fs::write(repo.join("profiles/categories"), "dev-libs\n").unwrap();
            std::fs::create_dir_all(repo.join("dev-libs/checkpkg/files")).unwrap();
            std::fs::write(
                repo.join("dev-libs/checkpkg/checkpkg-1.0.ebuild"),
                "EAPI=8\nDESCRIPTION=\"check\"\nSLOT=\"0\"\n",
            )
            .unwrap();
            Self { dir }
        }

        fn thick() -> Self {
            Self::new("profile-formats = portage-2\n")
        }

        fn thin() -> Self {
            Self::new("thin-manifests = true\n")
        }

        fn pkg(&self) -> PathBuf {
            self.dir.path().join("repo/dev-libs/checkpkg")
        }

        fn manifest(&self) -> PathBuf {
            self.pkg().join("Manifest")
        }

        fn check(&self) -> Result<(), Vec<TreeDigestError>> {
            check_tree_digests(&self.pkg(), &self.manifest())
        }

        fn manifest_path_of(&self, rel: &str) -> PathBuf {
            if rel.ends_with(".ebuild") || !self.pkg().join("files").join(rel).is_file() {
                self.pkg().join(rel)
            } else {
                self.pkg().join("files").join(rel)
            }
        }

        fn hashes_of(&self, rel: &str) -> portage_fetch::DistfileDigests {
            let wanted: Vec<String> = HASHES.iter().map(|s| s.to_string()).collect();
            hash_file(&self.manifest_path_of(rel), &wanted).unwrap()
        }

        /// A Manifest listing exactly `rels` (Manifest-form names: bare for
        /// `AUX`, plus optional extra lines such as `IGNORE`).
        fn write_manifest(&self, rels: &[&str], extra: &str) {
            let mut entries = ManifestEntries::default();
            for rel in rels {
                let kind = if rel.ends_with(".ebuild") {
                    EntryType::Ebuild
                } else if self.pkg().join("files").join(rel).is_file() {
                    EntryType::Aux
                } else {
                    EntryType::Misc
                };
                entries
                    .map
                    .insert((kind, rel.to_string()), self.hashes_of(rel));
            }
            std::fs::write(self.manifest(), entries.render().to_string() + extra).unwrap();
        }
    }

    fn messages(errors: &[TreeDigestError]) -> Vec<String> {
        errors.iter().map(|e| e.to_string()).collect()
    }

    #[test]
    fn unlisted_ebuild_fails_naming_the_file() {
        let s = Scratch::thick();
        std::fs::write(s.pkg().join("metadata.xml"), "<xml/>\n").unwrap();
        s.write_manifest(&["metadata.xml"], "");
        let errors = s.check().expect_err("unlisted ebuild must fail");
        assert_eq!(errors.len(), 1);
        let text = messages(&errors).join("\n");
        assert!(text.contains("checkpkg-1.0.ebuild"), "{text}");
        assert!(text.contains("not listed in the Manifest"), "{text}");
        assert!(text.contains("Manifest"), "{text}");
    }

    #[test]
    fn unlisted_aux_file_fails() {
        let s = Scratch::thick();
        std::fs::write(s.pkg().join("files/p.patch"), "diff\n").unwrap();
        s.write_manifest(&["checkpkg-1.0.ebuild"], "");
        let errors = s.check().expect_err("unlisted AUX must fail");
        let text = messages(&errors).join("\n");
        assert!(text.contains("files/p.patch"), "{text}");
        assert!(text.contains("not listed in the Manifest"), "{text}");
    }

    /// GLEP 74 rule 3 covers every present-but-unlisted file; Portage walks
    /// only `files/` and stays silent about an unlisted `metadata.xml`.
    #[test]
    fn unlisted_misc_file_fails() {
        let s = Scratch::thick();
        std::fs::write(s.pkg().join("metadata.xml"), "<xml/>\n").unwrap();
        s.write_manifest(&["checkpkg-1.0.ebuild"], "");
        let errors = s.check().expect_err("unlisted MISC must fail");
        let text = messages(&errors).join("\n");
        assert!(text.contains("metadata.xml"), "{text}");
        assert!(text.contains("not listed in the Manifest"), "{text}");
    }

    #[test]
    fn listed_but_missing_file_fails() {
        let s = Scratch::thick();
        std::fs::write(s.pkg().join("files/p.patch"), "diff\n").unwrap();
        s.write_manifest(&["checkpkg-1.0.ebuild", "p.patch"], "");
        std::fs::remove_file(s.pkg().join("files/p.patch")).unwrap();
        let errors = s.check().expect_err("listed-but-missing must fail");
        let text = messages(&errors).join("\n");
        assert!(text.contains("files/p.patch"), "{text}");
        assert!(
            text.contains("listed in the Manifest but missing"),
            "{text}"
        );
    }

    #[test]
    fn size_or_hash_mismatch_fails() {
        let s = Scratch::thick();
        std::fs::write(s.pkg().join("files/p.patch"), "diff\n").unwrap();
        s.write_manifest(&["checkpkg-1.0.ebuild", "p.patch"], "");
        std::fs::write(s.pkg().join("files/p.patch"), "diff with more bytes\n").unwrap();
        let errors = s.check().expect_err("changed file must fail");
        let text = messages(&errors).join("\n");
        assert!(text.contains("files/p.patch"), "{text}");
        assert!(text.contains("differs"), "{text}");
    }

    #[test]
    fn ignore_entry_skips_the_file() {
        let s = Scratch::thick();
        std::fs::write(s.pkg().join("files/extra.patch"), "diff\n").unwrap();
        s.write_manifest(&["checkpkg-1.0.ebuild"], "IGNORE files/extra.patch\n");
        assert!(s.check().is_ok(), "{:?}", s.check().unwrap_err());
    }

    #[test]
    fn thin_repository_is_not_checked() {
        let s = Scratch::thin();
        assert!(s.check().is_ok());
    }

    /// The owner decision runs the check unconditionally: no strict input
    /// exists, so an unlisted file fails however the features read.
    #[test]
    fn strict_off_still_checks() {
        let s = Scratch::thick();
        std::fs::write(s.pkg().join("metadata.xml"), "<xml/>\n").unwrap();
        s.write_manifest(&["checkpkg-1.0.ebuild"], "");
        let errors = s.check().expect_err("no strict opt-out exists");
        assert!(
            messages(&errors)
                .join("\n")
                .contains("not listed in the Manifest")
        );
    }

    #[test]
    fn dot_files_are_skipped() {
        let s = Scratch::thick();
        std::fs::write(s.pkg().join(".swp"), "swap\n").unwrap();
        std::fs::write(s.pkg().join("files/.hidden"), "hidden\n").unwrap();
        s.write_manifest(&["checkpkg-1.0.ebuild"], "");
        assert!(s.check().is_ok(), "{:?}", s.check().unwrap_err());
    }

    #[test]
    fn thick_directory_without_a_manifest_fails() {
        let s = Scratch::thick();
        assert!(!s.manifest().exists());
        let errors = s.check().expect_err("missing Manifest must fail");
        let text = messages(&errors).join("\n");
        assert!(text.contains("Manifest"), "{text}");
        assert!(text.contains("ebuild <file> manifest"), "{text}");
        assert!(text.contains("thin-manifests = true"), "{text}");
    }

    #[test]
    fn digest_and_manifest_commands_skip_the_check() {
        assert!(!route_needs_tree_check(&Route::Digest));
    }

    #[test]
    fn clean_and_help_skip_the_check() {
        for route in [
            Route::Clean,
            Route::Help,
            Route::Qmerge,
            Route::Unmerge,
            Route::Refused("rpm"),
        ] {
            assert!(!route_needs_tree_check(&route), "{route:?}");
        }
        for route in [
            Route::Phase,
            Route::Standalone,
            Route::Merge,
            Route::Package,
            Route::Instprep,
            Route::Fetch,
            Route::Fetchall,
            Route::Nofetch,
        ] {
            assert!(route_needs_tree_check(&route), "{route:?}");
        }
    }
}
