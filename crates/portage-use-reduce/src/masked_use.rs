//! `MASKED_USE` evaluation (Portage `portage.dep.get_masked_use` and
//! `get_masked_use_reasons`).
//!
//! `MASKED_USE` holds USE flags inside USE conditional groups. A flag is
//! masked when the conditionals enclosing it are satisfied against the
//! configured USE set; the `REQUIRED_USE` operators (`||`, `^^`, `??`) are
//! not allowed. Conditionals are evaluated in one pass, before any masked
//! flag is disabled.

use std::collections::HashSet;

use crate::{Error, MatchMode, is_active, is_active_validated, is_valid_useflag, walk_flat};

/// Error raised for an invalid `MASKED_USE` expression or flag.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MaskedUseError(pub String);

impl std::fmt::Display for MaskedUseError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for MaskedUseError {}

/// Why each flag is masked: flag -> conditionals from the outermost inwards,
/// in the order the reasons first appear in the `MASKED_USE` string. A
/// negated conditional is prefixed with `-`; a flag outside any conditional
/// maps to `()`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct MaskedUseReasons {
    entries: Vec<(String, Vec<String>)>,
}

impl MaskedUseReasons {
    pub fn get(&self, flag: &str) -> Option<&[String]> {
        self.entries
            .iter()
            .find(|(f, _)| f == flag)
            .map(|(_, r)| r.as_slice())
    }

    pub fn contains_key(&self, flag: &str) -> bool {
        self.entries.iter().any(|(f, _)| f == flag)
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn iter(&self) -> impl Iterator<Item = (&str, &[String])> {
        self.entries.iter().map(|(f, r)| (f.as_str(), r.as_slice()))
    }

    pub fn keys(&self) -> impl Iterator<Item = &str> {
        self.entries.iter().map(|(f, _)| f.as_str())
    }

    pub fn retain(&mut self, mut f: impl FnMut(&str) -> bool) {
        self.entries.retain(|(flag, _)| f(flag));
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum Entry {
    Flag(String),
    Unsatisfied,
}

/// Returns the masked USE flags for `use`: those inside conditionals that
/// are satisfied by `use` (which may include flags not in the package's
/// IUSE). With `matchall`, returns every flag that could be masked after
/// validating the whole expression.
///
/// # Errors
/// Returns [`MaskedUseError`] for malformed syntax, `REQUIRED_USE`
/// operators, tokens that are not valid USE flag names, or (when
/// `is_valid_flag` is given) flags not in the package's IUSE.
// Portage: lib/portage/dep/__init__.py, get_masked_use
pub fn get_masked_use(
    masked_use: &str,
    use_flags: &HashSet<String>,
    is_valid_flag: Option<&dyn Fn(&str) -> bool>,
    matchall: bool,
) -> Result<std::collections::BTreeSet<String>, MaskedUseError> {
    let tokens: Vec<String> = masked_use.split_whitespace().map(String::from).collect();
    let empty = HashSet::new();
    let mut on_conditional = |conditional: &str| -> Result<bool, Error> {
        if let Some(valid) = is_valid_flag {
            is_active_validated(conditional, valid)?;
            Ok(true)
        } else {
            is_active(conditional, &empty, MatchMode::All)
        }
    };
    let flat =
        walk_flat(&tokens, &mut on_conditional, None).map_err(|e| MaskedUseError(e.to_string()))?;
    for token in &flat {
        if !is_valid_useflag(token) {
            return Err(MaskedUseError(format!(
                "invalid MASKED_USE token: '{token}'"
            )));
        }
        if let Some(valid) = is_valid_flag
            && !valid(token)
        {
            return Err(MaskedUseError(format!(
                "MASKED_USE flag '{token}' is not in IUSE"
            )));
        }
    }
    if matchall {
        return Ok(flat.into_iter().collect());
    }
    Ok(get_masked_use_reasons(masked_use, use_flags)
        .keys()
        .map(String::from)
        .collect())
}

/// Maps each masked flag to the conditionals that mask it, evaluating them
/// against `use` before any masking. Expects an expression already validated
/// by [`get_masked_use`].
// Portage: lib/portage/dep/__init__.py, get_masked_use_reasons
pub fn get_masked_use_reasons(masked_use: &str, use_flags: &HashSet<String>) -> MaskedUseReasons {
    let mut reasons = MaskedUseReasons::default();
    // Each entry is the conditional of an open group, or `None` for a group
    // without one, or `Unsatisfied` when its conditional is false.
    let mut stack: Vec<Option<Entry>> = Vec::new();
    let mut conditional: Option<Entry> = None;
    for token in masked_use.split_whitespace() {
        if token == "(" {
            stack.push(conditional.take());
        } else if token == ")" {
            stack.pop();
        } else if let Some(flag_token) = token.strip_suffix('?') {
            let (flag, negated) = match flag_token.strip_prefix('!') {
                Some(rest) => (rest, true),
                None => (flag_token, false),
            };
            let active = use_flags.contains(flag);
            conditional = Some(match (negated, active) {
                (false, true) => Entry::Flag(flag.to_string()),
                (true, false) => Entry::Flag(format!("-{flag}")),
                _ => Entry::Unsatisfied,
            });
        } else if !stack
            .iter()
            .any(|entry| matches!(entry, Some(Entry::Unsatisfied)))
            && !reasons.contains_key(token)
        {
            let cause: Vec<String> = stack
                .iter()
                .filter_map(|entry| match entry {
                    Some(Entry::Flag(f)) => Some(f.clone()),
                    _ => None,
                })
                .collect();
            reasons.entries.push((token.to_string(), cause));
        }
    }
    reasons
}

#[cfg(test)]
mod tests {
    use super::*;

    fn set(v: &[&str]) -> HashSet<String> {
        v.iter().map(|s| s.to_string()).collect()
    }

    fn ids(v: &[&str]) -> Vec<String> {
        v.iter().map(|s| s.to_string()).collect()
    }

    fn masked(masked_use: &str, use_flags: &[&str]) -> Vec<String> {
        get_masked_use(masked_use, &set(use_flags), None, false)
            .unwrap()
            .into_iter()
            .collect()
    }

    #[test]
    fn get_masked_use_matches_portage() {
        // Portage: lib/portage/dep/__init__.py, get_masked_use (3.0.84).
        let cases: &[(&str, &[&str], &[&str])] = &[
            ("", &["a"], &[]),
            ("a", &["a"], &["a"]),
            ("a", &[], &["a"]),
            ("!a? ( b c )", &["b"], &["b", "c"]),
            ("!a? ( b c )", &["a", "b"], &[]),
            ("a? ( b )", &["a", "b"], &["b"]),
            ("a? ( b )", &["b"], &[]),
            ("!a? ( b ) !c? ( d )", &["c", "d"], &["b"]),
            ("!a? ( b ) !a? ( c )", &[], &["b", "c"]),
            ("( a b )", &[], &["a", "b"]),
            ("!a? ( b !c? ( d ) )", &[], &["b", "d"]),
            ("!a? ( b !c? ( d ) )", &["c"], &["b"]),
            ("!a? ( b !c? ( d ) )", &["a"], &[]),
            ("!a? ( b ) !b? ( c )", &["b", "c"], &["b"]),
            ("!b? ( c ) !a? ( b )", &["b", "c"], &["b"]),
            ("!c? ( d ) !b? ( c ) !a? ( b )", &["b", "c", "d"], &["b"]),
            ("!c? ( d ) !b? ( c ) !a? ( b )", &["a", "b", "c", "d"], &[]),
            ("!a? ( b c ) !b? ( c )", &["b", "c"], &["b", "c"]),
            ("a? ( b ) b? ( c )", &["a", "b", "c"], &["b", "c"]),
            ("!a? ( b ) !b? ( a )", &["a"], &["a"]),
            ("!a? ( b ) !b? ( a )", &[], &["a", "b"]),
            ("a? ( b ) !b? ( a )", &["a", "b"], &["b"]),
            ("a? ( a )", &["a"], &["a"]),
        ];
        for (s, use_flags, want) in cases {
            let mut want = ids(want);
            want.sort();
            assert_eq!(masked(s, use_flags), want, "{s} {use_flags:?}");
        }
    }

    #[test]
    fn invalid_masked_use_raises_in_both_modes() {
        // Portage: lib/portage/dep/__init__.py, get_masked_use (3.0.84).
        let bad = [
            "|| ( a b )",
            "^^ ( a b )",
            "?? ( a b )",
            "!a? ( || ( b c ) )",
            "!a",
            "-a",
            "!a? ( !b )",
            "!a? ( cat/pkg )",
            "!a? b",
            "!a? ( b",
            "!a? ( b ) )",
            "!a?( b )",
        ];
        for s in bad {
            for matchall in [false, true] {
                assert!(
                    get_masked_use(s, &set(&[]), None, matchall).is_err(),
                    "{s} matchall={matchall}"
                );
            }
        }
    }

    #[test]
    fn matchall_returns_every_possible_flag() {
        let got: Vec<String> =
            get_masked_use("!a? ( b !c? ( d ) ) e? ( f )", &set(&["a"]), None, true)
                .unwrap()
                .into_iter()
                .collect();
        assert_eq!(got, ids(&["b", "d", "f"]));
    }

    #[test]
    fn valid_flag_checks_conditionals_and_masked_flags() {
        let valid = |f: &str| f == "a" || f == "b";
        assert_eq!(
            get_masked_use("!a? ( b )", &set(&[]), Some(&valid), false).unwrap(),
            std::collections::BTreeSet::from(["b".to_string()])
        );
        for s in ["!a? ( c )", "!c? ( b )", "c"] {
            for matchall in [false, true] {
                assert!(
                    get_masked_use(s, &set(&[]), Some(&valid), matchall).is_err(),
                    "{s} matchall={matchall}"
                );
            }
        }
    }

    #[test]
    fn reasons_map_flags_to_conditionals() {
        // Portage: lib/portage/dep/__init__.py, get_masked_use_reasons.
        type ReasonRow<'a> = (&'a str, &'a [&'a str]);
        let cases: &[(&str, &[&str], &[ReasonRow<'_>])] = &[
            ("", &["a"], &[]),
            ("a", &[], &[("a", &[])]),
            ("( a )", &[], &[("a", &[])]),
            ("!a? ( b c )", &[], &[("b", &["-a"]), ("c", &["-a"])]),
            ("a? ( b )", &["a"], &[("b", &["a"])]),
            (
                "!a? ( b !c? ( d ) )",
                &[],
                &[("b", &["-a"]), ("d", &["-a", "-c"])],
            ),
            ("a? ( ( b? ( c ) ) )", &["a", "b"], &[("c", &["a", "b"])]),
            ("!a? ( c ) !b? ( c )", &["a"], &[("c", &["-b"])]),
            ("!a? ( c ) !b? ( c )", &[], &[("c", &["-a"])]),
            ("a? ( b ) !b? ( c )", &["a", "b", "c"], &[("b", &["a"])]),
        ];
        for (s, use_flags, want) in cases {
            let got = get_masked_use_reasons(s, &set(use_flags));
            let got_pairs: Vec<(&str, Vec<&str>)> = got
                .iter()
                .map(|(f, r)| (f, r.iter().map(String::as_str).collect()))
                .collect();
            let want_pairs: Vec<(&str, Vec<&str>)> =
                want.iter().map(|(f, r)| (*f, r.to_vec())).collect();
            assert_eq!(got_pairs, want_pairs, "{s}");
        }
    }
}
