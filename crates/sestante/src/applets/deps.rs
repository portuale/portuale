//! Dependency strings: a small parser for the `DEPEND`-style syntax, the
//! flat list of atoms in it, an indented printout, and the test whether a
//! dependency atom names a package.

use portage_dep::{Operator, extended_cp_match, parse_atom, parse_match_atom};

/// What a parenthesised group is prefixed with.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Kind {
    /// `( ... )` with no prefix.
    All,
    /// `|| ( ... )`.
    Any,
    /// `^^ ( ... )`.
    OneOf,
    /// `?? ( ... )`.
    AtMostOne,
    /// `flag? ( ... )` or `!flag? ( ... )`, the prefix as written.
    Use(String),
}

/// One element of a dependency string.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Node {
    Atom(String),
    Group(Kind, Vec<Node>),
}

/// Parses a dependency string.
///
/// # Errors
/// Unbalanced parentheses, or a group prefix without its `(`.
pub fn parse(text: &str) -> Result<Vec<Node>, String> {
    let mut stack: Vec<(Option<Kind>, Vec<Node>)> = vec![(None, Vec::new())];
    let mut pending: Option<Kind> = None;
    for tok in text.split_whitespace() {
        if let Some(k) = pending.take() {
            if tok != "(" {
                return Err(format!("{tok:?} where ( was expected"));
            }
            stack.push((Some(k), Vec::new()));
            continue;
        }
        match tok {
            "(" => stack.push((Some(Kind::All), Vec::new())),
            ")" => {
                let (kind, nodes) = stack.pop().ok_or("unbalanced )")?;
                let Some(kind) = kind else {
                    return Err("unbalanced )".into());
                };
                let top = stack.last_mut().ok_or("unbalanced )")?;
                top.1.push(Node::Group(kind, nodes));
            }
            "||" => pending = Some(Kind::Any),
            "^^" => pending = Some(Kind::OneOf),
            "??" => pending = Some(Kind::AtMostOne),
            t if t.ends_with('?') => pending = Some(Kind::Use(t.to_string())),
            t => stack
                .last_mut()
                .ok_or("unbalanced )")?
                .1
                .push(Node::Atom(t.to_string())),
        }
    }
    if pending.is_some() || stack.len() != 1 {
        return Err("unbalanced (".into());
    }
    Ok(stack.pop().map(|s| s.1).unwrap_or_default())
}

/// Every atom, in the order written, each once.
pub fn atoms(nodes: &[Node]) -> Vec<String> {
    fn walk(nodes: &[Node], out: &mut Vec<String>) {
        for n in nodes {
            match n {
                Node::Atom(a) => {
                    if !out.contains(a) {
                        out.push(a.clone());
                    }
                }
                Node::Group(_, c) => walk(c, out),
            }
        }
    }
    let mut out = Vec::new();
    walk(nodes, &mut out);
    out
}

/// The tree, one element per line, four spaces per level, starting `depth` levels in.
pub fn pretty_at(nodes: &[Node], depth: usize) -> String {
    fn walk(nodes: &[Node], depth: usize, out: &mut String) {
        let pad = "    ".repeat(depth);
        for n in nodes {
            match n {
                Node::Atom(a) => out.push_str(&format!("{pad}{a}\n")),
                Node::Group(k, c) => {
                    let head = match k {
                        Kind::All => "(".to_string(),
                        Kind::Any => "|| (".to_string(),
                        Kind::OneOf => "^^ (".to_string(),
                        Kind::AtMostOne => "?? (".to_string(),
                        Kind::Use(u) => format!("{u} ("),
                    };
                    out.push_str(&format!("{pad}{head}\n"));
                    walk(c, depth + 1, out);
                    out.push_str(&format!("{pad})\n"));
                }
            }
        }
    }
    let mut out = String::new();
    walk(nodes, depth, &mut out);
    out
}

/// Whether the dependency atom `dep` names what `arg` names.
///
/// `arg` is a name (`sed`, `sys-apps/sed`, a glob) or an atom with an
/// operator and version; its category is optional. A name matches every
/// version; an atom with a version needs the same operator and version.
pub fn names(arg: &str, dep: &str) -> bool {
    let Some(d) = parse_atom(dep.trim_start_matches('!')) else {
        return false;
    };
    let cp = format!("{}/{}", d.category, d.package);
    let Some(a) = parse_match_atom(arg) else {
        let (cat, pn) = arg.split_once('/').unwrap_or(("", arg));
        let pat = format!("{}/{pn}", if cat.is_empty() { "*" } else { cat });
        return extended_cp_match(&pat, &cp);
    };
    let same_cp = if a.extended {
        extended_cp_match(&format!("{}/{}", a.category, a.package), &cp)
    } else {
        a.category == d.category && a.package == d.package
    };
    if !same_cp {
        return false;
    }
    if a.slot.is_some() && d.slot.is_some() && a.slot != d.slot {
        return false;
    }
    a.operator == Operator::None
        || (a.operator == d.operator && a.version == d.version && a.revision == d.revision)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn groups_and_conditionals_parse_and_print() {
        let t = parse("a/b || ( c/d e/f ) !x? ( g/h )").unwrap();
        assert_eq!(atoms(&t), ["a/b", "c/d", "e/f", "g/h"]);
        assert_eq!(
            pretty_at(&t, 0),
            "a/b\n|| (\n    c/d\n    e/f\n)\n!x? (\n    g/h\n)\n"
        );
        assert!(parse("a/b )").is_err());
        assert!(parse("|| ( a/b").is_err());
        assert!(parse("x? a/b").is_err());
    }

    #[test]
    fn atoms_repeat_once() {
        assert_eq!(atoms(&parse("a/b a/b").unwrap()), ["a/b"]);
    }

    #[test]
    fn a_name_matches_any_version_of_the_dependency() {
        assert!(names("sed", ">=sys-apps/sed-4.0.5"));
        assert!(names("sys-apps/sed", "sys-apps/sed:0"));
        assert!(!names("sys-apps/sed", "sys-apps/sedx"));
        assert!(!names("app-text/sed", "sys-apps/sed"));
        assert!(names("sys-apps/*", "sys-apps/sed"));
        assert!(names("!sys-apps/sed", "!sys-apps/sed"));
        assert!(names(">=sys-apps/sed-4", ">=sys-apps/sed-4"));
        assert!(!names(">=sys-apps/sed-5", ">=sys-apps/sed-4"));
    }
}
