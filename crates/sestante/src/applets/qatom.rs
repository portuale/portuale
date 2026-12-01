//! `qatom`: split atoms into their parts, compare two atoms, or look an atom
//! up in the tree. Only the lookup reads a repository.

use std::io::Write;

use super::args;
use super::atom_split::Split;
use super::format::expand;
use crate::common::{Common, Output};
use crate::json;
use crate::tree::{Ebuild, Tree};

const DEFAULT_FORMAT: &str = "%{CATEGORY} %{PN} %{PV} %[PR] %[SLOT] %[pfx] %[sfx]";
const USAGE: &str = "usage: qatom [-F FORMAT] [-c|-s|-p|-l] [-q] [-v] [-C] <atom>...  : split atoms into their parts, compare or look up atoms";
const KNOWN: &[&str] = &[
    "F", "format", "c", "compare", "s", "scompare", "p", "print", "l", "lookup", "q", "quiet", "v",
    "verbose", "C", "nocolor", "color", "h", "help",
];

/// What the options asked for; the last of `-c -s -p -l` wins.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Action {
    Explode,
    Compare,
    SCompare,
    Print,
    Lookup,
}

impl Action {
    /// The action the flags name, in the order they were given.
    fn of(p: &args::Parsed) -> Action {
        let mut a = Action::Explode;
        for (name, _) in &p.opts {
            a = match name.as_str() {
                "c" | "compare" => Action::Compare,
                "s" | "scompare" => Action::SCompare,
                "p" | "print" => Action::Print,
                "l" | "lookup" => Action::Lookup,
                _ => a,
            };
        }
        a
    }
}

/// Runs `qatom`; 0 when every atom parsed, 1 on a wrong number of atoms for
/// `-c`/`-s`, 2 on a bad atom or option.
pub fn run(common: &Common, argv: &[String], out: &mut dyn Write, err: &mut dyn Write) -> u8 {
    let p = match args::parse(argv, &["F", "format"]) {
        Ok(p) => p,
        Err(e) => return fail(err, &e),
    };
    if p.has(&["h", "help"]) {
        let _ = writeln!(out, "{USAGE}");
        return 0;
    }
    if let Some(bad) = p.unknown(KNOWN) {
        return fail(err, &format!("{bad} is not an option of qatom"));
    }
    if p.pos.is_empty() {
        let _ = writeln!(err, "{USAGE}");
        return 1;
    }
    let action = Action::of(&p);
    if matches!(action, Action::Compare | Action::SCompare) && p.pos.len() % 2 == 1 {
        let _ = writeln!(err, "qatom: compare needs even number of arguments");
        return 1;
    }
    let format = p.value(&["F", "format"]).unwrap_or(DEFAULT_FORMAT);
    let quiet = p.has(&["q", "quiet"]);
    let lookup = if action == Action::Lookup {
        match Tree::open(&common.root) {
            Ok(t) => Some(Lookup::new(t)),
            Err(e) => return fail(err, &format!("failed to open tree: {e}")),
        }
    } else {
        None
    };

    let mut status = 0;
    let mut i = 0;
    while i < p.pos.len() {
        let first = match Split::parse(&p.pos[i]) {
            Ok(s) => s,
            Err(e) => {
                let _ = writeln!(err, "qatom: {e}");
                status = 2;
                i += 1;
                continue;
            }
        };
        match action {
            Action::Explode | Action::Print => {
                let line = if common.output == Output::Json {
                    as_json(&first)
                } else if action == Action::Print {
                    first.render()
                } else {
                    match expand(format, &first) {
                        Ok(l) => l,
                        Err(e) => return fail(err, &e),
                    }
                };
                let _ = writeln!(out, "{line}");
                i += 1;
            }
            Action::Compare | Action::SCompare => {
                let second = match Split::parse(&p.pos[i + 1]) {
                    Ok(s) => s,
                    Err(e) => {
                        let _ = writeln!(err, "qatom: {e}");
                        status = 2;
                        i += 2;
                        continue;
                    }
                };
                let rel = if action == Action::SCompare || compare_in_order(&first, &second) {
                    compare(&first, &second)
                } else {
                    compare(&second, &first).flipped()
                };
                let _ = writeln!(out, "{} {} {}", first.render(), rel.word(), second.render());
                i += 2;
            }
            Action::Lookup => {
                if let Some(tree) = &lookup {
                    let lines =
                        match tree.lines(&first, format, quiet, common.output == Output::Json) {
                            Ok(l) => l,
                            Err(e) => return fail(err, &e),
                        };
                    for line in lines {
                        let _ = writeln!(out, "{line}");
                    }
                }
                i += 1;
            }
        }
    }
    status
}

fn fail(err: &mut dyn Write, msg: &str) -> u8 {
    let _ = writeln!(err, "qatom: {msg}\n{USAGE}");
    crate::EXIT_ERROR
}

fn as_json(s: &Split) -> String {
    let nonempty = |x: &str| (!x.is_empty()).then(|| x.to_string());
    json::object(&[
        ("category", json::opt(s.category.as_deref())),
        ("pn", json::string(&s.pn)),
        ("pv", json::opt(s.pv.as_deref())),
        ("pr", json::opt(s.pr.as_deref())),
        ("slot", json::opt(s.slot.as_deref())),
        ("subslot", json::opt(s.subslot.as_deref())),
        ("repo", json::opt(s.repo.as_deref())),
        ("pfx", json::opt(nonempty(&s.pfx).as_deref())),
        ("sfx", json::opt(nonempty(&s.sfx).as_deref())),
    ])
}

/// How one atom relates to another, in the words `-c` prints.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Rel {
    Equal,
    NotEqual,
    Newer,
    Older,
}

impl Rel {
    /// The word printed between the two atoms.
    fn word(self) -> &'static str {
        match self {
            Rel::Equal => "==",
            Rel::NotEqual => "!=",
            Rel::Newer => ">",
            Rel::Older => "<",
        }
    }

    /// The relation seen from the other side.
    fn flipped(self) -> Rel {
        match self {
            Rel::Newer => Rel::Older,
            Rel::Older => Rel::Newer,
            r => r,
        }
    }

    /// `self` judged by the query's operator: `==` when the query is met.
    fn against(self, op: Op) -> Rel {
        let met = match op {
            Op::None => return self,
            Op::Eq | Op::Tilde => self == Rel::Equal,
            Op::Gt => self == Rel::Newer,
            Op::Ge => self != Rel::Older,
            Op::Lt => self == Rel::Older,
            Op::Le => self != Rel::Newer,
            Op::Never => false,
        };
        if met { Rel::Equal } else { Rel::NotEqual }
    }
}

/// The version operator written in front of an atom.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Op {
    None,
    Eq,
    Gt,
    Ge,
    Lt,
    Le,
    /// `~`: the version without its revision.
    Tilde,
    /// What a blocker turns every operator into: nothing satisfies it.
    Never,
}

/// `(blocker, operator)` of a leading `pfx`, e.g. `!>=`.
fn prefix(pfx: &str) -> (bool, Op) {
    let ops = pfx.trim_start_matches('!');
    let op = match ops {
        "=" => Op::Eq,
        ">" => Op::Gt,
        ">=" => Op::Ge,
        "<" => Op::Lt,
        "<=" => Op::Le,
        "~" => Op::Tilde,
        _ => Op::None,
    };
    (ops.len() != pfx.len(), op)
}

/// The operator a blocker leaves: the opposite one, or none at all.
fn blocked(op: Op) -> Op {
    match op {
        Op::Gt => Op::Le,
        Op::Ge => Op::Lt,
        Op::Lt => Op::Ge,
        Op::Le => Op::Gt,
        Op::None | Op::Eq | Op::Tilde | Op::Never => Op::Never,
    }
}

/// The revision number of a version part, 0 when it has none.
fn revision(s: &Split) -> u64 {
    s.pr.as_deref()
        .and_then(|r| r.strip_prefix('r'))
        .and_then(|n| n.parse().ok())
        .unwrap_or(0)
}

/// Whether `-c` compares the pair as given instead of swapping it: the
/// second atom carries the operator, or the first one is the plain atom and
/// the second one has no category.
fn compare_in_order(first: &Split, second: &Split) -> bool {
    let (blocker, op) = prefix(&second.pfx);
    let plain = |s: &Split| {
        let (b, o) = prefix(&s.pfx);
        !b && o == Op::None && s.sfx.is_empty()
    };
    blocker
        || op != Op::None
        || !second.sfx.is_empty()
        || (second.category.is_none() && plain(first))
}

/// The relation of `data` to `query`, as `atom_compare` judges it: a
/// candidate against an atom from a dependency string.
fn compare(data: &Split, query: &Split) -> Rel {
    let (blocker, op) = prefix(&query.pfx);
    if let Some(slot) = &query.slot {
        if data.slot.as_deref() != Some(slot.as_str()) {
            return Rel::NotEqual;
        }
        if let Some(sub) = &query.subslot
            && data.subslot.as_deref() != Some(sub.as_str())
        {
            return Rel::NotEqual;
        }
    }
    if let Some(repo) = &query.repo
        && data.repo.as_deref() != Some(repo.as_str())
    {
        return Rel::NotEqual;
    }
    if let Some(cat) = &query.category {
        match data.category.as_deref() {
            None => return Rel::NotEqual,
            Some(c) if c != cat && !blocker => return Rel::NotEqual,
            _ => {}
        }
    }
    if data.pn != query.pn && !blocker {
        return Rel::NotEqual;
    }
    if data.pn == query.pn && blocker && query.pv.is_none() {
        return Rel::Equal;
    }
    let op = if blocker { blocked(op) } else { op };
    match (&data.pv, &query.pv) {
        // An atom without a version says nothing about one that has it.
        (Some(_), None) | (None, Some(_)) => Rel::Equal,
        (None, None) => Rel::Equal.against(op),
        (Some(dv), Some(qv)) => {
            let glob = query.sfx == "*";
            let rel = if glob {
                glob_rel(dv, qv, query.pr.is_none())
            } else {
                order_rel(portage_versions::vercmp(dv, qv))
            };
            // A version that differs settles it; the revision matters only
            // when the versions themselves are equal.
            if rel != Rel::Equal {
                return rel.against(op);
            }
            // `~` and `=…*` leave the revision out unless the query writes one.
            if op == Op::Tilde || (glob && revision(query) == 0) {
                return Rel::Equal.against(op);
            }
            cmp_rel(revision(data).cmp(&revision(query))).against(op)
        }
    }
}

/// A version comparison result as a relation.
fn order_rel(o: Option<i32>) -> Rel {
    match o {
        Some(n) => cmp_rel(n.cmp(&0)),
        None => Rel::Equal,
    }
}

/// An ordering as a relation.
fn cmp_rel(o: std::cmp::Ordering) -> Rel {
    match o {
        std::cmp::Ordering::Less => Rel::Older,
        std::cmp::Ordering::Equal => Rel::Equal,
        std::cmp::Ordering::Greater => Rel::Newer,
    }
}

/// The leading numeric components of a version, and the rest.
fn numeric_prefix(v: &str) -> (&str, &str) {
    let b = v.as_bytes();
    let mut i = 0;
    while i < b.len() && b[i].is_ascii_digit() {
        i += 1;
    }
    while i + 1 < b.len() && b[i] == b'.' && b[i + 1].is_ascii_digit() {
        i += 1;
        while i < b.len() && b[i].is_ascii_digit() {
            i += 1;
        }
    }
    (&v[..i], &v[i..])
}

/// The letter and the suffixes of a version, which follow its numbers.
struct Tail<'a> {
    letter: Option<char>,
    /// `(name, number)`, in the order written, e.g. `("alpha", 1)`.
    suffixes: Vec<(&'a str, u64)>,
}

fn parse_tail(s: &str) -> Tail<'_> {
    let mut rest = s;
    let letter = match rest.chars().next() {
        Some(c) if c.is_ascii_lowercase() => {
            rest = &rest[c.len_utf8()..];
            Some(c)
        }
        _ => None,
    };
    let mut suffixes = Vec::new();
    while let Some(after) = rest.strip_prefix('_') {
        let end = after
            .find(|c: char| !c.is_ascii_alphabetic())
            .unwrap_or(after.len());
        let (name, tail) = after.split_at(end);
        let num_end = tail
            .find(|c: char| !c.is_ascii_digit())
            .unwrap_or(tail.len());
        let (num, new_rest) = tail.split_at(num_end);
        suffixes.push((name, num.parse().unwrap_or(0)));
        rest = new_rest;
    }
    Tail { letter, suffixes }
}

/// Where a suffix sorts (PMS 3.3: `_alpha < _beta < _pre < _rc < _p`);
/// no suffix at all sits between `_rc` and `_p`.
fn suffix_rank(name: &str) -> u8 {
    match name {
        "alpha" => 0,
        "beta" => 1,
        "pre" => 2,
        "rc" => 3,
        "" => 4,
        "p" => 5,
        _ => 4,
    }
}

/// The relation of two versions whose numbers are equal, ignoring the
/// revision. With `relax`, a suffix the query writes without a number
/// matches any number (the `*` of `_alpha*`).
fn tail_rel(data: &Tail, query: &Tail, relax: bool) -> Rel {
    let dl = data.letter.map_or(0, u32::from);
    let ql = query.letter.map_or(0, u32::from);
    if dl < ql {
        return Rel::Older;
    }
    if dl > ql {
        return Rel::Newer;
    }
    for i in 0..data.suffixes.len().max(query.suffixes.len()) {
        let (dk, dn) = data.suffixes.get(i).copied().unwrap_or(("", 0));
        let (qk, qn) = query.suffixes.get(i).copied().unwrap_or(("", 0));
        let (a, b) = (suffix_rank(dk), suffix_rank(qk));
        if a < b {
            return Rel::Older;
        }
        if a > b {
            return Rel::Newer;
        }
        if dn < qn {
            return Rel::Older;
        }
        if dn > qn {
            return if relax && qn == 0 {
                Rel::Equal
            } else {
                Rel::Newer
            };
        }
    }
    Rel::Equal
}

/// The relation of `data` to an `=…*` query: the query's numbers are a
/// prefix of the data's, and its letter and suffixes as far as it writes
/// them.
fn glob_rel(data: &str, query: &str, relax: bool) -> Rel {
    let (dn, dtail) = numeric_prefix(data);
    let (qn, qtail) = numeric_prefix(query);
    match portage_versions::vercmp(dn, qn) {
        Some(o) if o < 0 => return Rel::Older,
        Some(o) if o > 0 => {
            // Only the data having more numbers is the glob ignoring them.
            let more = qtail.is_empty()
                && dn.starts_with(qn)
                && dn.as_bytes().get(qn.len()) == Some(&b'.');
            return if more { Rel::Equal } else { Rel::Newer };
        }
        _ => {}
    }
    if qtail.is_empty() {
        return Rel::Equal;
    }
    tail_rel(&parse_tail(dtail), &parse_tail(qtail), relax)
}

/// The ebuilds of every configured repository, read once.
struct Lookup {
    ebuilds: Vec<Ebuild>,
    /// The repositories in the order the tree lists them.
    repos: Vec<String>,
}

impl Lookup {
    fn new(tree: Tree) -> Lookup {
        let ebuilds = tree.ebuilds();
        let mut repos: Vec<String> = Vec::new();
        for e in &ebuilds {
            if !repos.iter().any(|r| r == &e.repo) {
                repos.push(e.repo.clone());
            }
        }
        Lookup { ebuilds, repos }
    }

    /// The lines `-l` prints for `query`: every matching ebuild, oldest
    /// first within a category and the categories in reverse.
    fn lines(
        &self,
        query: &Split,
        format: &str,
        quiet: bool,
        json: bool,
    ) -> Result<Vec<String>, String> {
        let mut hits: Vec<(&Ebuild, Split)> = Vec::new();
        for e in &self.ebuilds {
            let Some(c) = candidate(e, query.slot.is_some()) else {
                continue;
            };
            if compare(&c, query) == Rel::Equal {
                hits.push((e, c));
            }
        }
        hits.sort_by(|(a, _), (b, _)| {
            let rank = |e: &Ebuild| self.repos.iter().position(|r| r == &e.repo).unwrap_or(0);
            rank(a)
                .cmp(&rank(b))
                .then_with(|| a.category.cmp(&b.category))
                .then_with(|| portage_versions::vercmp(&b.pv, &a.pv).unwrap_or(0).cmp(&0))
        });
        hits.reverse();
        let mut lines = Vec::new();
        for (_, c) in hits {
            let text = if json {
                as_json(&c)
            } else {
                expand(format, &c)?
            };
            lines.push(if quiet || json {
                text
            } else {
                format!("{}: {text}", query.render())
            });
        }
        Ok(lines)
    }
}

/// The atom of one ebuild; its slot is read only when the query has one,
/// and only a written sub-slot is kept.
fn candidate(e: &Ebuild, with_slot: bool) -> Option<Split> {
    let mut s = Split::parse(&e.cpv()).ok()?;
    if with_slot {
        let meta = e.metadata();
        let slot = meta.get("SLOT")?;
        let (name, sub) = match slot.split_once('/') {
            Some((a, b)) => (a, Some(b.to_string())),
            None => (slot.as_str(), None),
        };
        s.slot = Some(name.to_string());
        s.subslot = sub;
    }
    Some(s)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cmp(a: &str, b: &str) -> &'static str {
        compare(&Split::parse(a).unwrap(), &Split::parse(b).unwrap()).word()
    }

    #[test]
    fn json_marks_unset_parts_with_null() {
        let s = Split::parse(">=a/b-1:2").unwrap();
        assert!(as_json(&s).contains("\"pr\":null"));
    }

    #[test]
    fn versions_compare_by_the_pms_and_the_querys_operator_is_judged() {
        assert_eq!(cmp("a/b-1", "a/b-2"), "<");
        assert_eq!(cmp("a/b-2", "a/b-1"), ">");
        // PMS 3.2: more numeric components is the newer version.
        assert_eq!(cmp("a/b-1.0", "a/b-1"), ">");
        assert_eq!(cmp("a/b-1", "a/b-1.0"), "<");
        assert_eq!(cmp("a/b-1", "<a/b-2"), "==");
        assert_eq!(cmp("a/b-1", "<a/b-1"), "!=");
        assert_eq!(cmp("a/b-1", "<=a/b-1"), "==");
        assert_eq!(cmp("a/b-1", ">a/b-2"), "!=");
        assert_eq!(cmp("a/b-1", "<a/b-1-r1"), "==");
        assert_eq!(cmp("a/b-1-r1", "a/b-1"), ">");
        assert_eq!(cmp("a/b-1", "=a/b-1"), "==");
    }

    #[test]
    fn slots_and_repos_have_to_match_when_the_query_has_them() {
        assert_eq!(cmp("a/b:0", "a/b"), "==");
        assert_eq!(cmp("a/b:1", "a/b:0"), "!=");
        assert_eq!(cmp("a/b:0", "a/b:0/5"), "!=");
        assert_eq!(cmp("a/b:0/5", "a/b:0/5"), "==");
        assert_eq!(cmp("a/b::gentoo", "a/b::other"), "!=");
        assert_eq!(cmp("a/b", "a/b::gentoo"), "!=");
    }

    #[test]
    fn a_tilde_ignores_the_revision_and_a_star_ignores_the_tail() {
        assert_eq!(cmp("a/b-1.2-r5", "~a/b-1.2"), "==");
        assert_eq!(cmp("a/b-1.2.3", "~a/b-1.2"), "!=");
        assert_eq!(cmp("a/b-1.2.3", "=a/b-1.2*"), "==");
        assert_eq!(cmp("a/b-1.1", "=a/b-1.2*"), "!=");
        assert_eq!(cmp("a/b-1.2_alpha1", "=a/b-1.2_alpha*"), "==");
        assert_eq!(cmp("a/b-1.2-r2", "=a/b-1.2-r1*"), "!=");
    }

    #[test]
    fn a_blocker_inverts_the_operator_and_matches_a_bare_name() {
        assert_eq!(cmp("a/b", "!a/b"), "==");
        assert_eq!(cmp("a/b-1", "!a/b-2"), "!=");
        assert_eq!(cmp("c/b", "!a/b"), "==");
    }
}
