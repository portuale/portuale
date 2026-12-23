//! The exclude files of `eclean-dist` and `eclean-pkg`, in gentoolkit's format.
//!
//! A line that cannot be understood is an error: deleting what the user meant
//! to keep is worse than not cleaning.

use std::collections::{BTreeSet, HashSet};
use std::fs;
use std::io;
use std::path::Path;

use regex::Regex;

use super::atom_split::split_pnv;

/// What the user wants kept.
#[derive(Default)]
pub(super) struct Exclude {
    categories: HashSet<String>,
    packages: HashSet<String>,
    /// `!category/name`: not kept, even when its category is.
    unprotected: HashSet<String>,
    /// Distfile names, matched from the start.
    files: Vec<Regex>,
}

impl Exclude {
    /// Reads `given`, or else `etc/eclean/<name>.exclude` below `root`, where
    /// `name` is `distfiles` or `packages`. No default file means nothing is
    /// excluded.
    ///
    /// # Errors
    /// The file cannot be read, or has a line that cannot be understood.
    pub(super) fn load(root: &Path, name: &str, given: Option<&str>) -> Result<Exclude, String> {
        let path = given.map_or_else(
            || root.join(format!("etc/eclean/{name}.exclude")),
            Into::into,
        );
        let text = match fs::read_to_string(&path) {
            Ok(text) => text,
            // A dangling link is a file that exists and cannot be read.
            Err(e)
                if given.is_none()
                    && e.kind() == io::ErrorKind::NotFound
                    && fs::symlink_metadata(&path).is_err() =>
            {
                return Ok(Exclude::default());
            }
            Err(e) => return Err(format!("{}: {e}", path.display())),
        };
        let mut categories = None;
        let mut exclude = Exclude::default();
        for (number, line) in text.lines().map(str::trim).enumerate() {
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            let categories = categories.get_or_insert_with(|| known_categories(root));
            exclude
                .add(line, name == "distfiles", categories)
                .map_err(|why| format!("{}: line {}: {line}: {why}", path.display(), number + 1))?;
        }
        Ok(exclude)
    }

    fn add(
        &mut self,
        line: &str,
        distfiles: bool,
        categories: &BTreeSet<String>,
    ) -> Result<(), String> {
        if let Some(cp) = line.strip_prefix('!') {
            if !is_package(cp) {
                return Err("`!` takes a category/name".to_string());
            }
            self.unprotected.insert(cp.to_string());
            return Ok(());
        }
        let whole = line.strip_suffix("/*").unwrap_or(line);
        if categories.contains(whole) {
            self.categories.insert(whole.to_string());
        } else if is_package(line) {
            self.packages.insert(line.to_string());
        } else if line.contains('/') {
            return Err(
                "not a category or a category/name (no versions, slots or wildcards)".to_string(),
            );
        } else if looks_like_category(line) {
            return Err("no such category".to_string());
        } else if !distfiles {
            return Err("not a category or a category/name".to_string());
        } else if line.contains(char::is_whitespace) {
            return Err("a file name has no spaces".to_string());
        } else {
            // Compiled alone first, so the wrapping cannot repair a bad line.
            Regex::new(line).map_err(|e| e.to_string())?;
            let anchored = Regex::new(&format!("^(?:{line})")).map_err(|e| e.to_string())?;
            self.files.push(anchored);
        }
        Ok(())
    }

    /// Whether the package `category/name` is to be kept.
    pub(super) fn protects(&self, cp: &str) -> bool {
        !self.unprotected.contains(cp)
            && (self.packages.contains(cp)
                || cp
                    .split_once('/')
                    .is_some_and(|(category, _)| self.categories.contains(category)))
    }

    /// The package names to keep distfiles of, from the listed packages and
    /// from those of `known` that are protected.
    pub(super) fn package_names<'a>(
        &'a self,
        known: impl Iterator<Item = &'a str>,
    ) -> HashSet<String> {
        known
            .chain(self.packages.iter().map(String::as_str))
            .filter(|cp| self.protects(cp))
            .filter_map(|cp| cp.split_once('/'))
            .map(|(_, name)| name.to_string())
            .collect()
    }

    /// Whether the distfile `file` is to be kept: it matches a file line, or it
    /// starts like a file of one of the packages `names`.
    pub(super) fn protects_file(&self, file: &str, names: &HashSet<String>) -> bool {
        self.files.iter().any(|r| r.is_match(file))
            || names.iter().any(|name| {
                file.strip_prefix(name.as_str()).is_some_and(|rest| {
                    rest.starts_with(|c: char| "-_.".contains(c) || c.is_ascii_digit())
                })
            })
    }
}

/// The categories of the repositories and the user's `categories` file.
fn known_categories(root: &Path) -> BTreeSet<String> {
    portage_repo::find_repos(root)
        .map(|repos| portage_repo::repo_categories(&repos, root))
        .unwrap_or_default()
}

/// A `category/name` with no version.
fn is_package(s: &str) -> bool {
    let word = |w: &str, extra: &str| {
        !w.starts_with(['-', '+', '.'])
            && !w.is_empty()
            && w.chars()
                .all(|c| c.is_ascii_alphanumeric() || extra.contains(c))
    };
    s.split_once('/').is_some_and(|(category, name)| {
        word(category, "+_.-") && word(name, "+_-") && split_pnv(name).is_none()
    })
}

/// The shape gentoolkit reads as a category: `word-word`.
fn looks_like_category(s: &str) -> bool {
    let plain = |w: &str| !w.is_empty() && w.chars().all(|c| c.is_ascii_alphanumeric());
    s.split_once('-').is_some_and(|(a, b)| plain(a) && plain(b))
}
