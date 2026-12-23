//! The package repositories: which ebuilds exist and what their cached
//! metadata says. Shared by every applet that looks at the tree rather than
//! at the installed packages.

use std::cell::RefCell;
use std::collections::{BTreeSet, HashMap};
use std::fs;
use std::path::{Path, PathBuf};

use crate::applets::atom_split::split_pnv;

/// One ebuild of one repository.
#[derive(Clone, Debug)]
pub struct Ebuild {
    pub repo: String,
    /// The repository's root directory.
    pub location: PathBuf,
    pub category: String,
    pub pn: String,
    /// Version with revision, `1.2-r1`.
    pub pv: String,
}

impl Ebuild {
    /// `name-version`.
    pub fn pf(&self) -> String {
        format!("{}-{}", self.pn, self.pv)
    }

    /// `category/name-version`.
    pub fn cpv(&self) -> String {
        format!("{}/{}", self.category, self.pf())
    }

    /// `category/name`.
    pub fn cp(&self) -> String {
        format!("{}/{}", self.category, self.pn)
    }

    /// The ebuild file.
    pub fn path(&self) -> PathBuf {
        self.location
            .join(&self.category)
            .join(&self.pn)
            .join(format!("{}.ebuild", self.pf()))
    }

    /// Where the repository's cache entry of this ebuild is, if it has one.
    pub fn cache_path(&self) -> PathBuf {
        self.location
            .join("metadata/md5-cache")
            .join(&self.category)
            .join(self.pf())
    }

    /// The cached metadata (`KEY=value` lines of `metadata/md5-cache`):
    /// empty when the repository has no cache entry for this ebuild.
    pub fn metadata(&self) -> HashMap<String, String> {
        let text = fs::read_to_string(self.cache_path()).unwrap_or_default();
        text.lines()
            .filter_map(|l| l.split_once('='))
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect()
    }
}

thread_local! {
    /// What [`Tree::ebuilds`] could not read during the applet now running.
    static UNREAD: RefCell<BTreeSet<String>> = const { RefCell::new(BTreeSet::new()) };
}

/// The `path: error` of everything left out since the last call, once each.
/// The caller of the applet prints these as warnings.
pub(crate) fn take_unread() -> BTreeSet<String> {
    UNREAD.with_borrow_mut(std::mem::take)
}

/// The configured repositories, lowest priority first.
pub struct Tree {
    repos: Vec<(String, PathBuf)>,
}

impl Tree {
    /// The repositories `repos.conf` under `root` names.
    ///
    /// # Errors
    /// `repos.conf` cannot be read.
    pub fn open(root: &Path) -> Result<Tree, String> {
        let repos = portage_repo::find_repos(root).map_err(|e| e.to_string())?;
        Ok(Tree {
            repos: repos.into_iter().map(|r| (r.name, r.location)).collect(),
        })
    }

    /// A tree of exactly these repositories (tests).
    pub fn of(repos: Vec<(String, PathBuf)>) -> Tree {
        Tree { repos }
    }

    /// Every ebuild of every repository, sorted by category, name, version, repository.
    /// What cannot be read is left out and noted for a warning.
    pub fn ebuilds(&self) -> Vec<Ebuild> {
        self.ebuilds_and_unread().0
    }

    /// [`Tree::ebuilds`] and what it could not read, for a caller that must
    /// not act on an incomplete list.
    pub fn ebuilds_and_unread(&self) -> (Vec<Ebuild>, Vec<String>) {
        let mut bad = Vec::new();
        let ebuilds = self.walk(&mut bad);
        UNREAD.with_borrow_mut(|unread| unread.extend(bad.iter().cloned()));
        (ebuilds, bad)
    }

    /// Like [`Tree::open`] and [`Tree::ebuilds`], for a caller that deletes
    /// what the tree does not name.
    ///
    /// # Errors
    /// A repository `repos.conf` names is missing, empty or unused, or a
    /// directory in one cannot be read.
    pub fn ebuilds_of_all(root: &Path) -> Result<Vec<Ebuild>, String> {
        let tree = Tree::open(root)?;
        let mut bad = tree.missing_repos(root)?;
        let ebuilds = tree.walk(&mut bad);
        if bad.is_empty() {
            Ok(ebuilds)
        } else {
            Err(format!(
                "cannot read the whole tree, nothing was deleted: {}",
                bad.join("; ")
            ))
        }
    }

    /// The configured repositories that would contribute nothing by mistake.
    fn missing_repos(&self, root: &Path) -> Result<Vec<String>, String> {
        let configured = portage_repo::configured_repos(root).map_err(|e| e.to_string())?;
        let mut bad = Vec::new();
        for (name, location) in configured {
            let Some(location) = location else {
                bad.push(format!("repository {name}: no location in repos.conf"));
                continue;
            };
            // Relative locations are below the config root, as in `find_repos`.
            let location = root.join(location);
            let shown = location.display();
            match fs::read_dir(&location) {
                Err(e) => bad.push(format!("repository {name}: {shown}: {e}")),
                // An unmounted file system leaves an empty directory.
                Ok(_) if is_bare(&location) => {
                    bad.push(format!("repository {name}: {shown} is empty"));
                }
                Ok(_) if !self.repos.iter().any(|(_, l)| *l == location) => {
                    bad.push(format!("repository {name}: {shown} is not used"));
                }
                Ok(_) => {}
            }
        }
        Ok(bad)
    }

    /// Every ebuild; what cannot be read is added to `bad`.
    fn walk(&self, bad: &mut Vec<String>) -> Vec<Ebuild> {
        let mut all = Vec::new();
        for (repo, loc) in &self.repos {
            let not_categories = |name: &str| {
                matches!(
                    name,
                    "profiles" | "metadata" | "eclass" | "distfiles" | "packages" | "lost+found"
                )
            };
            for cat in dirs(loc, &not_categories, bad) {
                for pn in dirs(&loc.join(&cat), &|_| false, bad) {
                    let dir = loc.join(&cat).join(&pn);
                    for name in names(&dir, bad) {
                        let Some(pf) = name.strip_suffix(".ebuild") else {
                            continue;
                        };
                        if let Some((n, v, r)) = split_pnv(pf)
                            && n == pn
                        {
                            all.push(Ebuild {
                                repo: repo.clone(),
                                location: loc.clone(),
                                category: cat.clone(),
                                pn: pn.clone(),
                                pv: r.map_or(v.to_string(), |r| format!("{v}-{r}")),
                            });
                        }
                    }
                }
            }
        }
        all.sort_by(|a, b| {
            (&a.category, &a.pn)
                .cmp(&(&b.category, &b.pn))
                .then_with(|| portage_versions::vercmp(&a.pv, &b.pv).unwrap_or(0).cmp(&0))
                .then_with(|| a.repo.cmp(&b.repo))
        });
        all
    }
}

/// Whether the directory `p` holds no visible entry.
fn is_bare(p: &Path) -> bool {
    fs::read_dir(p).is_ok_and(|rd| {
        rd.flatten()
            .all(|e| e.file_name().as_encoded_bytes().starts_with(b"."))
    })
}

/// The entry names of `p`, sorted.
fn names(p: &Path, bad: &mut Vec<String>) -> Vec<String> {
    let listed = fs::read_dir(p).and_then(|rd| {
        rd.map(|e| e.map(|e| e.file_name().to_string_lossy().into_owned()))
            .collect::<std::io::Result<Vec<_>>>()
    });
    let mut v = listed.unwrap_or_else(|e| {
        bad.push(format!("{}: {e}", p.display()));
        Vec::new()
    });
    v.sort();
    v
}

/// The sub-directory names of `p` that are not hidden and not `skipped`, sorted.
fn dirs(p: &Path, skipped: &dyn Fn(&str) -> bool, bad: &mut Vec<String>) -> Vec<String> {
    let mut v = names(p, bad);
    v.retain(|name| {
        if name.starts_with('.') || skipped(name) {
            return false;
        }
        let path = p.join(name);
        // A dangling link or a closed parent: it may hold packages.
        fs::metadata(&path).map_or_else(
            |e| {
                bad.push(format!("{}: {e}", path.display()));
                false
            },
            |m| m.is_dir(),
        )
    });
    v
}
