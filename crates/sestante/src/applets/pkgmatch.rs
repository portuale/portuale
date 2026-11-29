//! Which installed packages a command-line name stands for, shared by the
//! applets that take package names.

use portage_vdb::EntryKey;

use super::atom_split::{Split, split_pnv};
use crate::ctx::ReadDb;

/// One installed package with the parts the options ask about.
pub struct Pkg {
    pub key: EntryKey,
    pub pn: String,
    pub pv: String,
    pub slot: String,
}

impl Pkg {
    /// The installed package `key`; `None` when its `pf` is not `name-version`.
    ///
    /// # Errors
    /// The database cannot be read.
    pub fn load(db: &ReadDb, key: EntryKey) -> Result<Option<Pkg>, String> {
        let Some((pn, v, r)) = split_pnv(&key.pf) else {
            return Ok(None);
        };
        let (pn, pv) = (
            pn.to_string(),
            r.map_or(v.to_string(), |r| format!("{v}-{r}")),
        );
        let slot = db.field(&key, "SLOT")?;
        Ok(Some(Pkg { key, pn, pv, slot }))
    }

    /// Every installed package whose `pf` is `name-version`, in database order.
    ///
    /// # Errors
    /// The database cannot be read.
    pub fn all(db: &ReadDb) -> Result<Vec<Pkg>, String> {
        let mut v = Vec::new();
        for key in db.entries()? {
            v.extend(Pkg::load(db, key)?);
        }
        Ok(v)
    }

    /// The slot without its sub-slot.
    pub fn slot_only(&self) -> &str {
        self.slot.split('/').next().unwrap_or("")
    }

    /// `category/pf`.
    pub fn cpv(&self) -> String {
        format!("{}/{}", self.key.category, self.key.pf)
    }

    /// `category/name`, or `category/pf` when `verbose`.
    pub fn name(&self, verbose: bool) -> String {
        if verbose {
            self.cpv()
        } else {
            format!("{}/{}", self.key.category, self.pn)
        }
    }
}

/// Whether `arg` names `pkg`.
///
/// An atom with an operator, or with a glob, is matched as the PMS says. A
/// versioned name matches that version. A name without a version is a
/// substring of `category/name`, or the whole name or `category/name` with
/// `-e`.
pub fn matches(arg: &str, pkg: &Pkg, exact: bool) -> bool {
    let cat = &pkg.key.category;
    if arg.starts_with(['<', '>', '=', '~', '!']) {
        let cand = format!("{cat}/{}:{}", pkg.key.pf, pkg.slot);
        return portage_dep::match_from_list(arg, &[cand.as_str()]).is_some_and(|m| !m.is_empty());
    }
    if arg.contains('*') {
        let pat = if arg.contains('/') {
            arg.to_string()
        } else {
            format!("*/{arg}")
        };
        return portage_dep::extended_cp_match(&pat, &format!("{cat}/{}", pkg.pn));
    }
    let Ok(a) = Split::parse(arg) else {
        return false;
    };
    if a.slot
        .as_deref()
        .is_some_and(|s| Some(s) != pkg.slot.split('/').next())
    {
        return false;
    }
    if a.pv.is_some() {
        let pvr = a.pvr();
        return a.pn == pkg.pn
            && a.category.as_ref().is_none_or(|c| c == cat)
            && pvr.as_deref() == Some(pkg.pv.as_str());
    }
    let cp = format!("{cat}/{}", pkg.pn);
    let text = arg.split(':').next().unwrap_or(arg);
    if exact {
        text == cp || text == pkg.pn
    } else {
        cp.contains(text)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pkg(cat: &str, pf: &str, slot: &str) -> Pkg {
        let (n, v, r) = split_pnv(pf).unwrap();
        Pkg {
            key: EntryKey::new(cat, pf),
            pn: n.into(),
            pv: r.map_or(v.into(), |r| format!("{v}-{r}")),
            slot: slot.into(),
        }
    }

    #[test]
    fn bare_name_is_a_substring_unless_exact() {
        let sed = pkg("sys-apps", "sed-4.10-r1", "0");
        let flpsed = pkg("app-text", "flpsed-0.7.3", "0");
        assert!(matches("sed", &sed, false) && matches("sed", &flpsed, false));
        assert!(matches("sed", &sed, true) && !matches("sed", &flpsed, true));
        assert!(matches("sys-apps/sed", &sed, true) && !matches("apps/sed", &sed, true));
    }

    #[test]
    fn versions_slots_operators_and_globs_follow_the_pms() {
        let sed = pkg("sys-apps", "sed-4.10-r1", "0");
        assert!(matches("sed-4.10-r1", &sed, false));
        assert!(!matches("sed-4.10", &sed, false));
        assert!(matches(">=sys-apps/sed-4", &sed, false));
        assert!(!matches(">=sys-apps/sed-5", &sed, false));
        assert!(matches("sed:0", &sed, true) && !matches("sed:1", &sed, true));
        assert!(matches("sed*", &sed, false) && matches("sys-*/s*d", &sed, false));
    }
}
