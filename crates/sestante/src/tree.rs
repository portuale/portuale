//! The package repositories: which ebuilds exist and what their cached
//! metadata says. Shared by every applet that looks at the tree rather than
//! at the installed packages.

use std::collections::HashMap;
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

    /// The cached metadata (`KEY=value` lines of `metadata/md5-cache`):
    /// empty when the repository has no cache entry for this ebuild.
    pub fn metadata(&self) -> HashMap<String, String> {
        let p = self
            .location
            .join("metadata/md5-cache")
            .join(&self.category)
            .join(self.pf());
        let text = fs::read_to_string(p).unwrap_or_default();
        text.lines()
            .filter_map(|l| l.split_once('='))
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect()
    }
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
    pub fn ebuilds(&self) -> Vec<Ebuild> {
        let mut all = Vec::new();
        for (repo, loc) in &self.repos {
            for cat in dirs(loc) {
                if cat.starts_with('.')
                    || matches!(cat.as_str(), "profiles" | "metadata" | "eclass")
                {
                    continue;
                }
                for pn in dirs(&loc.join(&cat)) {
                    let Ok(rd) = fs::read_dir(loc.join(&cat).join(&pn)) else {
                        continue;
                    };
                    for f in rd.flatten() {
                        let name = f.file_name().to_string_lossy().into_owned();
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

/// The sub-directory names of `p`, sorted.
fn dirs(p: &Path) -> Vec<String> {
    let mut v: Vec<String> = fs::read_dir(p)
        .into_iter()
        .flatten()
        .flatten()
        .filter(|e| e.path().is_dir())
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .collect();
    v.sort();
    v
}
