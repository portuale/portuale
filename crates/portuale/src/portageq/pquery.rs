//! `pquery`: Portage's package query (`bin/portageq`, the `pquery` branch).
//!
//! Prints one `cat/pkg-version` per visible version, oldest first; a miss
//! prints nothing and exits 0, an invalid atom exits 2 with Portage's
//! `ERROR: Invalid atom` line. `-n` collapses the versions to one `cat/pkg`.
// Portage: bin/portageq, pquery; dep/__init__.py, match_from_list

use std::collections::BTreeSet;

use portage_dep::AtomOptions;
use portage_repo::{Candidate, RepoConfig};
use regex::Regex;
use regex::RegexBuilder;

/// Per-context parse flags. `eapi = None` already permits `::repo`; the
/// wildcard branch is what pquery's `allow_wildcard=True` adds.
fn atom_options() -> AtomOptions {
    AtomOptions {
        allow_wildcard: true,
        allow_repo: Some(true),
        ..AtomOptions::default()
    }
}

/// Whether the first word of a bare `portageq` call is an atom, which makes
/// the call a `pquery` (Portage's `cmd is None` fallback). A word without a
/// category is not an atom here, so it keeps the unknown-command error.
pub(super) fn is_atom(word: &str) -> bool {
    portage_dep::parse_atom_with(word, &atom_options(), "").is_ok()
}

#[derive(Default)]
struct Opts {
    maintainer_emails: Vec<String>,
    no_regex: bool,
    orphaned: bool,
    no_version: bool,
    no_filters: bool,
}

/// One normalized query atom: the text matching is done with, plus the
/// category/package halves of its `cp` (either may be a `*` wildcard).
struct PkgAtom {
    text: String,
    category: String,
    package: String,
}

/// Portage `insert_category_into_atom` (`is_valid_package_atom.py`): insert
/// `category/` before the first `*` or word character, `None` when there is
/// neither (the string cannot be an atom).
fn insert_category(atom: &str, category: &str) -> Option<String> {
    let at = atom
        .char_indices()
        .find(|(_, c)| *c == '*' || c.is_ascii_alphanumeric() || *c == '_')
        .map(|(i, _)| i)?;
    Some(format!("{}{category}/{}", &atom[..at], &atom[at..]))
}

/// pquery's per-argument normalization: a missing category gets `*`, then
/// the string must parse as a (possibly wildcard, possibly repo) atom.
fn normalized_atom(arg: &str) -> Option<PkgAtom> {
    let text = if arg.split(':').next().is_some_and(|head| head.contains('/')) {
        arg.to_string()
    } else {
        insert_category(arg, "*")?
    };
    let atom = portage_dep::parse_atom_with(&text, &atom_options(), "").ok()?;
    Some(PkgAtom {
        text,
        category: atom.category,
        package: atom.package,
    })
}

/// `--maintainer-email` / `--orphaned` / `-n` and the positional atoms.
fn parse_args(args: &[String]) -> Result<(Opts, Vec<String>), u8> {
    let mut opts = Opts::default();
    let mut atoms = Vec::new();
    let mut iter = args.iter();
    while let Some(arg) = iter.next() {
        match arg.as_str() {
            "--maintainer-email" => {
                let Some(value) = iter.next() else {
                    eprintln!("ERROR: --maintainer-email requires an argument");
                    return Err(2);
                };
                opts.maintainer_emails
                    .extend(value.split(',').map(str::to_string));
            }
            "--orphaned" => opts.orphaned = true,
            "--no-regex" => opts.no_regex = true,
            "--no-filters" => opts.no_filters = true,
            "-n" | "--no-version" => opts.no_version = true,
            _ => match arg.strip_prefix("--maintainer-email=") {
                Some(value) => opts
                    .maintainer_emails
                    .extend(value.split(',').map(str::to_string)),
                None => atoms.push(arg.clone()),
            },
        }
    }
    Ok((opts, atoms))
}

/// `MaintainerEmailMatcher` (bin/portageq): the comma-separated list is one
/// anchored, case-insensitive alternation over `<maintainer>` e-mails.
fn email_matcher(opts: &Opts) -> Result<Option<Regex>, ()> {
    if opts.maintainer_emails.is_empty() {
        return Ok(None);
    }
    let alts: Vec<String> = opts
        .maintainer_emails
        .iter()
        .map(|e| {
            if opts.no_regex {
                regex::escape(e)
            } else {
                e.clone()
            }
        })
        .collect();
    RegexBuilder::new(&format!("^({})$", alts.join("|")))
        .case_insensitive(true)
        .build()
        .map(Some)
        .map_err(|_| ())
}

/// The XML filters for one `(repo, cp)`. A missing or unreadable
/// `metadata.xml` makes every matcher fail; the package-level
/// `<maintainer>` blocks are matched, as in Portage's `MetaDataXML`
/// (`findall("maintainer")` does not descend into `<upstream>`).
fn xml_matches(repo: &RepoConfig, cp: &str, opts: &Opts, matcher: Option<&Regex>) -> bool {
    if matcher.is_none() && !opts.orphaned {
        return true;
    }
    let path = repo.location.join(cp).join("metadata.xml");
    let Ok(xml) = std::fs::read_to_string(path) else {
        return false;
    };
    let maintainers = portage_repo::maintainers(&portage_repo::without_upstream(&xml));
    if let Some(re) = matcher
        && !maintainers
            .iter()
            .any(|m| !m.email.is_empty() && re.is_match(&m.email))
    {
        return false;
    }
    if opts.orphaned && !maintainers.is_empty() {
        return false;
    }
    true
}

/// Portage `_cpv_sort_ascending`: oldest version first.
fn sort_matches(matches: &mut Vec<String>, cp: &str) {
    let version = |cpv: &String| -> String {
        cpv.strip_prefix(cp)
            .and_then(|s| s.strip_prefix('-'))
            .unwrap_or(cpv)
            .to_string()
    };
    matches.sort_by(|a, b| {
        let (va, vb) = (version(a), version(b));
        match portage_versions::vercmp(&va, &vb) {
            Some(order) => order.cmp(&0),
            None => va.cmp(&vb),
        }
    });
    matches.dedup();
}

pub(super) fn pquery(args: &[String]) -> u8 {
    let (opts, raw_atoms) = match parse_args(args) {
        Ok(parsed) => parsed,
        Err(code) => return code,
    };
    let mut atoms = Vec::with_capacity(raw_atoms.len());
    for arg in &raw_atoms {
        match normalized_atom(arg) {
            Some(atom) => atoms.push(atom),
            None => {
                eprintln!("ERROR: Invalid atom: '{arg}'");
                return 2;
            }
        }
    }
    let matcher = match email_matcher(&opts) {
        Ok(m) => m,
        Err(()) => {
            eprintln!("portageq: invalid --maintainer-email regular expression");
            return 1;
        }
    };

    let config_root = portage_repo::config_root_from_env();
    let root = portage_repo::root_from_env();
    let repos = match portage_repo::find_repos_quiet(&config_root) {
        Ok(repos) => repos,
        Err(e) => {
            eprintln!("portageq: {e}");
            return 1;
        }
    };
    let config = match crate::pretend::resolve_config_for_root(&config_root, &repos, &root) {
        Ok(config) => config,
        Err(e) => {
            eprintln!("portageq: {e}");
            return 1;
        }
    };

    // Portage: a category or name `*` widens that half to every category or
    // package; `categories.sort()` fixes the output order.
    let (categories, names): (BTreeSet<String>, Option<BTreeSet<String>>) = if atoms.is_empty() {
        (portage_repo::repo_categories(&repos, &config_root), None)
    } else {
        let categories = if atoms.iter().any(|a| a.category.contains('*')) {
            portage_repo::repo_categories(&repos, &config_root)
        } else {
            atoms.iter().map(|a| a.category.clone()).collect()
        };
        let names = if atoms.iter().any(|a| a.package.contains('*')) {
            None
        } else {
            Some(atoms.iter().map(|a| a.package.clone()).collect())
        };
        (categories, names)
    };

    for category in &categories {
        let cps: Vec<String> = match &names {
            Some(names) => names
                .iter()
                .map(|package| format!("{category}/{package}"))
                .collect(),
            None => {
                let one: BTreeSet<String> = std::iter::once(category.clone()).collect();
                portage_repo::all_cp(&repos, &one)
            }
        };
        for cp in cps {
            let Some((cat, package)) = cp.split_once('/') else {
                continue;
            };
            let candidates = portage_repo::list_candidates(&repos, cat, package)
                .map(|c| c.to_vec())
                .unwrap_or_default();
            let mut matches: Vec<String> = Vec::new();
            for repo in &repos {
                if !xml_matches(repo, &cp, &opts, matcher.as_ref()) {
                    continue;
                }
                let mut repo_hit = false;
                for candidate in candidates
                    .iter()
                    .filter(|c| c.repo_location == repo.location)
                {
                    if !opts.no_filters
                        && !portage_repo::is_visible(candidate, cat, package, &config)
                    {
                        continue;
                    }
                    if atoms.is_empty() || atom_matches(&atoms, candidate, cat, package) {
                        matches.push(format!("{cp}-{}", candidate.version));
                        repo_hit = true;
                        if opts.no_version {
                            break;
                        }
                    }
                }
                if opts.no_version && repo_hit {
                    break;
                }
            }
            if matches.is_empty() {
                continue;
            }
            if opts.no_version {
                println!("{cp}");
            } else {
                sort_matches(&mut matches, &cp);
                for cpv in matches {
                    println!("{cpv}");
                }
            }
        }
    }
    0
}

/// Portage's first pass is `match_from_list(atom, [cpv])`; the candidate
/// string carries the slot and repo the atom may filter on.
fn atom_matches(atoms: &[PkgAtom], candidate: &Candidate, cat: &str, package: &str) -> bool {
    let candidate = candidate.match_str(cat, package);
    atoms.iter().any(|atom| {
        portage_dep::match_from_list(&atom.text, &[candidate.as_str()])
            .is_some_and(|matched| !matched.is_empty())
    })
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::path::{Path, PathBuf};
    use std::process::Command;

    fn fixtures() -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures")
    }

    fn binary() -> PathBuf {
        crate::self_exe::built_portuale_bin()
    }

    fn write(path: &Path, text: &str) {
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, text).unwrap();
    }

    fn copy_dir(from: &Path, to: &Path) {
        fs::create_dir_all(to).unwrap();
        for entry in fs::read_dir(from).unwrap() {
            let entry = entry.unwrap();
            let dest = to.join(entry.file_name());
            if entry.file_type().unwrap().is_dir() {
                copy_dir(&entry.path(), &dest);
            } else {
                fs::copy(entry.path(), &dest).unwrap();
            }
        }
    }

    /// A hermetic config root and one-repo tree. `metadata` writes each
    /// package's `metadata.xml`; a package not named there has none, which
    /// is *not* the same as an empty `<pkgmetadata/>`.
    fn scratch_root(packages: &[&str], metadata: &[(&str, &str)]) -> portage_util::TempDir {
        let dir = portage_util::TempDir::new("portageq_pquery");
        let fx = fixtures();
        let repo = dir.join("repo");
        write(
            &repo.join("profiles/default/make.defaults"),
            "ARCH=\"amd64\"\nACCEPT_KEYWORDS=\"${ARCH}\"\n",
        );
        write(&repo.join("profiles/repo_name"), "testrepo\n");
        write(&repo.join("profiles/categories"), "dev-libs\n");
        write(
            &repo.join("metadata/layout.conf"),
            "profile-formats = portage-2\n",
        );
        write(
            &dir.join("etc/portage/make.conf"),
            "ARCH=\"amd64\"\nACCEPT_KEYWORDS=\"amd64\"\n",
        );
        #[cfg(unix)]
        std::os::unix::fs::symlink(
            "../../repo/profiles/default",
            dir.join("etc/portage/make.profile"),
        )
        .unwrap();
        for package in packages {
            let (cat, pn) = package.split_once('/').unwrap();
            copy_dir(
                &fx.join("repo").join(cat).join(pn),
                &repo.join(cat).join(pn),
            );
            // The fixture package directory may carry a metadata.xml; the
            // caller decides this root's metadata below.
            let _ = fs::remove_file(repo.join(cat).join(pn).join("metadata.xml"));
            let cache_src = fx.join("repo/metadata/md5-cache").join(cat);
            let cache_dst = repo.join("metadata/md5-cache").join(cat);
            fs::create_dir_all(&cache_dst).unwrap();
            for entry in fs::read_dir(&cache_src).unwrap() {
                let entry = entry.unwrap();
                let name = entry.file_name().to_string_lossy().into_owned();
                if name.starts_with(&format!("{pn}-")) {
                    fs::copy(entry.path(), cache_dst.join(entry.file_name())).unwrap();
                }
            }
        }
        for (package, text) in metadata {
            let (cat, pn) = package.split_once('/').unwrap();
            write(&repo.join(cat).join(pn).join("metadata.xml"), text);
        }
        dir
    }

    fn run(root: &Path, args: &[&str]) -> (i32, String, String) {
        let o = Command::new(binary())
            .arg("portageq")
            .args(args)
            .env_clear()
            .env("PATH", std::env::var_os("PATH").unwrap_or_default())
            .env("PORTAGE_CONFIGROOT", root)
            .env("ROOT", root)
            .env(
                "PORTAGE_REPOSITORIES",
                "[DEFAULT]\nmain-repo = testrepo\n\n[testrepo]\nlocation = repo\n",
            )
            .output()
            .expect("portuale portageq spawns");
        (
            o.status.code().unwrap(),
            String::from_utf8_lossy(&o.stdout).into_owned(),
            String::from_utf8_lossy(&o.stderr).into_owned(),
        )
    }

    const ALICE: &str = "<pkgmetadata><maintainer type=\"person\">\
        <email>alice@example.com</email><name>Alice</name></maintainer></pkgmetadata>";

    /// S0 leg 1's shape: one CPV line per version, oldest first.
    #[test]
    fn pquery_lists_cpv_lines_per_version() {
        let root = scratch_root(&["dev-libs/p863digest"], &[]);
        let (rc, out, err) = run(&root, &["pquery", "dev-libs/p863digest"]);
        assert_eq!(
            (rc, out.as_str(), err.as_str()),
            (0, "dev-libs/p863digest-1.0\ndev-libs/p863digest-2.0\n", "")
        );
    }

    /// S0 leg 6: `-n` / `--no-version` collapses the versions to one cp line.
    #[test]
    fn pquery_n_collapses_to_cp() {
        let root = scratch_root(&["dev-libs/p863digest"], &[("dev-libs/p863digest", ALICE)]);
        for flag in ["-n", "--no-version"] {
            let (rc, out, err) = run(
                &root,
                &["pquery", flag, "--maintainer-email", "alice@example.com"],
            );
            assert_eq!(
                (rc, out.as_str(), err.as_str()),
                (0, "dev-libs/p863digest\n", ""),
                "{flag}"
            );
        }
    }

    /// S0 legs 1, 2 and 9.
    #[test]
    fn pquery_maintainer_email_filters() {
        let root = scratch_root(&["dev-libs/p863digest"], &[("dev-libs/p863digest", ALICE)]);
        let (rc, out, err) = run(
            &root,
            &["pquery", "--maintainer-email", "alice@example.com"],
        );
        assert_eq!(
            (rc, out.as_str(), err.as_str()),
            (0, "dev-libs/p863digest-1.0\ndev-libs/p863digest-2.0\n", "")
        );
        let (rc, out, err) = run(
            &root,
            &["pquery", "--maintainer-email", "nobody@example.com"],
        );
        assert_eq!((rc, out.as_str(), err.as_str()), (0, "", ""));
        // S0 leg 9: `--no-filters` does not undo the maintainer filter.
        let (rc, out, _) = run(
            &root,
            &[
                "pquery",
                "--no-filters",
                "--maintainer-email",
                "alice@example.com",
            ],
        );
        assert_eq!(
            (rc, out.as_str()),
            (0, "dev-libs/p863digest-1.0\ndev-libs/p863digest-2.0\n")
        );
    }

    /// S0 legs 4 and 5 (plus the missing-file/empty-`<pkgmetadata/>` split).
    #[test]
    fn pquery_orphaned_lists_unmaintained() {
        let root = scratch_root(
            &["dev-libs/abk0a", "dev-libs/p863digest", "dev-libs/abk0b"],
            &[
                ("dev-libs/abk0a", "<pkgmetadata/>"),
                ("dev-libs/p863digest", ALICE),
            ],
        );
        let (rc, out, err) = run(&root, &["pquery", "--orphaned", "dev-libs/abk0a"]);
        assert_eq!(
            (rc, out.as_str(), err.as_str()),
            (
                0,
                "dev-libs/abk0a-1\ndev-libs/abk0a-2\ndev-libs/abk0a-3\n",
                ""
            )
        );
        let (rc, out, err) = run(&root, &["pquery", "--orphaned", "dev-libs/p863digest"]);
        assert_eq!((rc, out.as_str(), err.as_str()), (0, "", ""));
        // No metadata.xml at all: not orphaned.
        let (rc, out, err) = run(&root, &["pquery", "--orphaned", "dev-libs/abk0b"]);
        assert_eq!((rc, out.as_str(), err.as_str()), (0, "", ""));
    }

    /// S0 legs 2 and 3: a miss prints 0 bytes and exits 0.
    #[test]
    fn pquery_miss_is_silent_empty_rc_0() {
        let root = scratch_root(&["dev-libs/p863digest"], &[("dev-libs/p863digest", ALICE)]);
        for args in [
            vec!["pquery", "dev-libs/nonexistent"],
            // A bare herd name is a package-name atom (`*/testherd`), not a
            // herd-membership search.
            vec!["pquery", "testherd"],
            vec!["pquery", "--maintainer-email", "nobody@example.com"],
        ] {
            let (rc, out, err) = run(&root, &args);
            assert_eq!((rc, out.as_str(), err.as_str()), (0, "", ""), "{args:?}");
        }
    }

    /// S0 leg 8.
    #[test]
    fn pquery_invalid_atom_is_rc_2() {
        let root = scratch_root(&[], &[]);
        for args in [
            vec!["pquery", "!!!"],
            // All atoms are validated before anything is printed.
            vec!["pquery", "dev-libs/p863digest", "!!!"],
        ] {
            let (rc, out, err) = run(&root, &args);
            assert_eq!(
                (rc, out.as_str(), err.as_str()),
                (2, "", "ERROR: Invalid atom: '!!!'\n"),
                "{args:?}"
            );
        }
    }

    /// S0 leg 7, and a non-atom first word still hits unknown-command.
    #[test]
    fn bare_atom_dispatches_pquery() {
        let root = scratch_root(&["dev-libs/p863digest"], &[]);
        let (rc, out, err) = run(&root, &["dev-libs/p863digest*"]);
        assert_eq!(
            (rc, out.as_str(), err.as_str()),
            (0, "dev-libs/p863digest-1.0\ndev-libs/p863digest-2.0\n", "")
        );
        let (rc, out, err) = run(&root, &["nosuchcommand", "dev-libs/p863digest"]);
        assert_eq!(
            (rc, out.as_str(), err.as_str()),
            (1, "", "unknown command: nosuchcommand (see --help)\n")
        );
    }
}
