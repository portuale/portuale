//! Which installed packages an `equery` query names: a bare name is the exact
//! package name (not a substring), anything else follows `pkgmatch::matches`;
//! with a regex, the pattern is searched in `category/name`.

use regex::Regex;

use crate::applets::pkgmatch::{Pkg, matches};
use crate::ctx::ReadDb;

/// The installed packages `arg` names, sorted by category, name, version.
///
/// # Errors
/// The database cannot be read, or `regex` is set and `arg` is not a pattern.
pub fn select(db: &ReadDb, arg: &str, regex: bool) -> Result<Vec<Pkg>, String> {
    let re = if regex {
        Some(Regex::new(arg).map_err(|e| format!("bad pattern '{arg}': {e}"))?)
    } else {
        None
    };
    let mut v: Vec<Pkg> = Pkg::all(db)?
        .into_iter()
        .filter(|p| match &re {
            Some(re) => re.is_match(&format!("{}/{}", p.key.category, p.pn)),
            None => matches(arg, p, true),
        })
        .collect();
    v.sort_by(|a, b| {
        (&a.key.category, &a.pn)
            .cmp(&(&b.key.category, &b.pn))
            .then_with(|| portage_versions::vercmp(&a.pv, &b.pv).unwrap_or(0).cmp(&0))
    });
    Ok(v)
}
