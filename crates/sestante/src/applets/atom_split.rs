//! Splits an atom or a `pf` into its named parts, as qatom prints them.

use portage_versions::ververify;

/// The parts of `[op]cat/pn[-ver[-rN]][:slot[/sub]][::repo][*]`.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Split {
    /// Leading operator and blocker characters, e.g. `>=` or `!`.
    pub pfx: String,
    /// A trailing `*` of an `=` atom.
    pub sfx: String,
    pub category: Option<String>,
    pub pn: String,
    pub pv: Option<String>,
    /// The revision with its `r`, e.g. `r1`.
    pub pr: Option<String>,
    pub slot: Option<String>,
    pub subslot: Option<String>,
    pub repo: Option<String>,
    /// The binpkg-multi-instance build id (`0` when none).
    pub build_id: u64,
}

impl Split {
    /// Parses `s`.
    ///
    /// # Errors
    /// An empty name, or a character no category, name or slot may hold.
    pub fn parse(s: &str) -> Result<Split, String> {
        let bad = || format!("invalid atom {s:?}");
        let body = s.trim_start_matches(['<', '>', '=', '~', '!']);
        let pfx = s[..s.len() - body.len()].to_string();
        let (body, sfx) = match body.strip_suffix('*') {
            Some(b) if pfx.contains('=') => (b, "*".to_string()),
            _ => (body, String::new()),
        };
        let (body, repo) = match body.split_once("::") {
            Some((b, r)) if !r.is_empty() => (b, Some(r.to_string())),
            Some(_) => return Err(bad()),
            None => (body, None),
        };
        let (body, slot_part) = match body.split_once(':') {
            Some((b, sl)) if !sl.is_empty() => (b, Some(sl)),
            Some(_) => return Err(bad()),
            None => (body, None),
        };
        let (slot, subslot) = match slot_part.map(|sl| sl.split_once('/')) {
            Some(Some((a, b))) => (Some(a.to_string()), Some(b.to_string())),
            Some(None) => (slot_part.map(str::to_string), None),
            None => (None, None),
        };
        let (category, rest) = match body.split_once('/') {
            Some((c, r)) => (Some(c.to_string()), r),
            None => (None, body),
        };
        if category.as_deref().is_some_and(|c| !valid(c, "+_.-")) {
            return Err(bad());
        }
        let (pn, pv, pr) = match split_pnv(rest) {
            Some((n, v, r)) => (n.to_string(), Some(v.to_string()), r),
            None => (rest.to_string(), None, None),
        };
        if pn.is_empty() || !valid(&pn, "+_-") {
            return Err(bad());
        }
        Ok(Split {
            pfx,
            sfx,
            category,
            pn,
            pv,
            pr,
            slot,
            subslot,
            repo,
            build_id: 0,
        })
    }

    /// `1.2` or `1.2-r1`, `None` without a version.
    pub fn pvr(&self) -> Option<String> {
        let pv = self.pv.as_ref()?;
        Some(match &self.pr {
            Some(r) => format!("{pv}-{r}"),
            None => pv.clone(),
        })
    }

    /// The atom written back: operator, `cat/`, name, version, slot, repo.
    pub fn render(&self) -> String {
        let mut o = self.pfx.clone();
        if let Some(c) = &self.category {
            o.push_str(c);
            o.push('/');
        }
        o.push_str(&self.pn);
        if let Some(v) = self.pvr() {
            o.push('-');
            o.push_str(&v);
        }
        o.push_str(&self.sfx);
        if let Some(s) = &self.slot {
            o.push(':');
            o.push_str(s);
            if let Some(b) = &self.subslot {
                o.push('/');
                o.push_str(b);
            }
        }
        if let Some(r) = &self.repo {
            o.push_str("::");
            o.push_str(r);
        }
        o
    }
}

fn valid(s: &str, extra: &str) -> bool {
    !s.is_empty()
        && s.chars()
            .all(|c| c.is_ascii_alphanumeric() || extra.contains(c))
}

/// Splits `pn-ver[-rN]` into name, version and `rN`. `None` when the text
/// does not end in a valid version.
pub fn split_pnv(s: &str) -> Option<(&str, &str, Option<String>)> {
    let (head, rev) = match s.rsplit_once("-r") {
        Some((h, r)) if !r.is_empty() && r.bytes().all(|b| b.is_ascii_digit()) => {
            (h, Some(format!("r{r}")))
        }
        _ => (s, None),
    };
    let (pn, ver) = head.rsplit_once('-')?;
    (!pn.is_empty() && ververify(ver)).then_some((pn, ver, rev))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn full_atom_is_split_and_rendered_back() {
        let a = Split::parse(">=dev-lang/python-3.12.1-r2:3.12/3.12::gentoo").unwrap();
        assert_eq!(a.pfx, ">=");
        assert_eq!(a.category.as_deref(), Some("dev-lang"));
        assert_eq!(
            (a.pn.as_str(), a.pv.as_deref(), a.pr.as_deref()),
            ("python", Some("3.12.1"), Some("r2"))
        );
        assert_eq!(
            (a.slot.as_deref(), a.subslot.as_deref(), a.repo.as_deref()),
            (Some("3.12"), Some("3.12"), Some("gentoo"))
        );
        assert_eq!(a.render(), ">=dev-lang/python-3.12.1-r2:3.12/3.12::gentoo");
    }

    #[test]
    fn names_that_look_like_versions_are_names() {
        assert_eq!(Split::parse("dev-python/python-exec").unwrap().pv, None);
        let g = Split::parse("x11-libs/gtk+-3.24.1").unwrap();
        assert_eq!((g.pn.as_str(), g.pv.as_deref()), ("gtk+", Some("3.24.1")));
    }

    #[test]
    fn category_is_optional_and_junk_is_refused() {
        assert_eq!(Split::parse("foo-1.2").unwrap().category, None);
        assert!(Split::parse("cat/@@bad").is_err());
        assert!(Split::parse("a/b:").is_err());
        assert!(Split::parse("").is_err());
    }

    #[test]
    fn glob_suffix_belongs_to_equals_atoms() {
        let a = Split::parse("=a/b-1.2*").unwrap();
        assert_eq!(a.sfx, "*");
        assert_eq!(a.render(), "=a/b-1.2*");
    }
}
