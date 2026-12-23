//! The little of the profile and the repositories' mask files that the eix
//! applets need: the profile chain, `ARCH`, `USE_EXPAND` and `package.mask`.

use std::fs;
use std::path::{Path, PathBuf};

/// The profile directories, parents first, ending with the selected profile;
/// none without a `make.profile`.
///
/// # Errors
/// A `parent` line of the profile does not resolve.
pub fn chain(root: &Path) -> Result<Vec<PathBuf>, String> {
    let found = portage_repo::find_repos(root).unwrap_or_default();
    let repos: Vec<(String, PathBuf)> = found
        .iter()
        .map(|r| (r.name.clone(), r.location.clone()))
        .collect();
    let aliases: Vec<(String, PathBuf)> = found
        .iter()
        .flat_map(|r| r.aliases.iter().map(|a| (a.clone(), r.location.clone())))
        .collect();
    ["etc/portage/make.profile", "etc/make.profile"]
        .iter()
        .map(|p| root.join(p))
        .find(|p| p.exists())
        .map_or_else(
            || Ok(Vec::new()),
            |link| chain_from(&link, &repos, &aliases),
        )
}

/// [`chain`] of the profile `link` points at, with these `(name, location)`
/// repositories and aliases for `repo:path` parents. A dangling `link` has
/// no chain.
///
/// # Errors
/// A `parent` line of the profile does not resolve.
pub fn chain_from(
    link: &Path,
    repos: &[(String, PathBuf)],
    aliases: &[(String, PathBuf)],
) -> Result<Vec<PathBuf>, String> {
    let Ok(start) = fs::canonicalize(link) else {
        return Ok(Vec::new());
    };
    portage_profile::profile_dirs(&start, repos, aliases).map_err(|e| e.to_string())
}

/// The meaningful lines of a file: no comments, no blanks.
pub fn lines(path: &Path) -> Vec<String> {
    fs::read_to_string(path)
        .unwrap_or_default()
        .lines()
        .map(|l| l.split('#').next().unwrap_or("").trim().to_string())
        .filter(|l| !l.is_empty())
        .collect()
}

/// `KEY=value` assignments of a `make.defaults` file, in order; values may
/// be quoted and span lines.
fn assignments(path: &Path) -> Vec<(String, String)> {
    let text = fs::read_to_string(path).unwrap_or_default();
    let mut out = Vec::new();
    let mut rest = text.as_str();
    while let Some(eq) = rest.find('=') {
        let line_start = rest[..eq].rfind('\n').map_or(0, |i| i + 1);
        let key = rest[line_start..eq].trim();
        let after = &rest[eq + 1..];
        let (value, used) = match after.chars().next() {
            Some(q @ ('"' | '\'')) => {
                let end = after[1..].find(q).unwrap_or(after.len() - 1);
                (&after[1..1 + end], (2 + end).min(after.len()))
            }
            _ => {
                let end = after.find('\n').unwrap_or(after.len());
                (&after[..end], end)
            }
        };
        if !key.starts_with('#') && !key.is_empty() && !key.contains(char::is_whitespace) {
            out.push((key.to_string(), value.trim().to_string()));
        }
        rest = &after[used..];
    }
    out
}

/// The value of an ordinary variable: the last profile that sets it wins.
pub fn variable(chain: &[PathBuf], name: &str) -> Option<String> {
    chain
        .iter()
        .flat_map(|d| assignments(&d.join("make.defaults")))
        .filter(|(k, _)| k == name)
        .map(|(_, v)| v)
        .next_back()
}

/// The words of an incremental variable such as `USE_EXPAND`.
pub fn incremental(chain: &[PathBuf], name: &str) -> Vec<String> {
    let mut words: Vec<String> = Vec::new();
    for (_, v) in chain
        .iter()
        .flat_map(|d| assignments(&d.join("make.defaults")))
        .filter(|(k, _)| k == name)
    {
        for w in v.split_whitespace() {
            if w == "-*" {
                words.clear();
            } else if let Some(minus) = w.strip_prefix('-') {
                words.retain(|x| x != minus);
            } else if !words.iter().any(|x| x == w) {
                words.push(w.to_string());
            }
        }
    }
    words
}

/// The mask atoms of `package.mask` files or directories of them, read in
/// order; a `-atom` line removes an earlier one.
pub fn mask_atoms(paths: &[PathBuf]) -> Vec<String> {
    let mut atoms: Vec<String> = Vec::new();
    for path in paths {
        let mut files = Vec::new();
        if path.is_dir() {
            collect(path, &mut files);
            files.sort();
        } else {
            files.push(path.clone());
        }
        for f in files {
            for l in lines(&f) {
                if let Some(minus) = l.strip_prefix('-') {
                    atoms.retain(|a| a != minus);
                } else {
                    atoms.push(l);
                }
            }
        }
    }
    atoms
}

/// Like [`mask_atoms`], but each atom comes with the comment lines above it
/// (without the `#`), which say why it is masked.
pub fn mask_entries(paths: &[PathBuf]) -> Vec<(String, Vec<String>)> {
    let mut out: Vec<(String, Vec<String>)> = Vec::new();
    for path in paths {
        let mut files = Vec::new();
        if path.is_dir() {
            collect(path, &mut files);
            files.sort();
        } else {
            files.push(path.clone());
        }
        for f in files {
            let mut comment: Vec<String> = Vec::new();
            let mut after_atom = false;
            for raw in fs::read_to_string(&f).unwrap_or_default().lines() {
                let line = raw.trim();
                if let Some(c) = line.strip_prefix('#') {
                    if after_atom {
                        comment.clear();
                        after_atom = false;
                    }
                    comment.push(c.trim_start().to_string());
                } else if line.is_empty() {
                    comment.clear();
                    after_atom = false;
                } else if let Some(minus) = line.strip_prefix('-') {
                    out.retain(|(a, _)| a != minus);
                } else {
                    out.push((line.to_string(), comment.clone()));
                    after_atom = true;
                }
            }
        }
    }
    out
}

fn collect(dir: &Path, out: &mut Vec<PathBuf>) {
    for e in fs::read_dir(dir).into_iter().flatten().flatten() {
        let p = e.path();
        let name = e.file_name().to_string_lossy().into_owned();
        if name.starts_with('.') || name.ends_with('~') {
            continue;
        }
        if p.is_dir() {
            collect(&p, out);
        } else {
            out.push(p);
        }
    }
}
