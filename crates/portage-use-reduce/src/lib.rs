// Rust port of `portage.dep.use_reduce` (lib/portage/dep/__init__.py),
// restricted to `flat=True` mode: the tokenizer and bracket/use-conditional
// handling, ported as-is, error behavior included.
// Portage: lib/portage/dep/__init__.py, use_reduce
//
// Out of scope are only optional parameters the harness never exercises:
// `masklist`, `excludeall`, `is_src_uri`/the `->` arrow token,
// `opconvert`, and `subset` (which has its own entry point below).
// `token_class`/`is_valid_flag` arrive as [`use_reduce_flat_validated`]'s
// per-atom-token hook and flag closure (tokens stay opaque strings in
// [`use_reduce_flat` itself).
//
// `subset` IS ported (`use_reduce_flat_subset`, against Portage's
// `select_subset`) via its own tree type (`DepNode`) feeding into the
// unmodified `use_reduce_flat`. `use_reduce_structured` ports the
// `flat=False`/`opconvert=False` mode (verified byte-for-byte against
// Portage over thousands of randomized dep strings).
// `use_reduce_flat_disjunctive` resolves `"||"` groups to the
// highest-`AltPreference` alternative a caller closure reports. This crate
// stays atom-agnostic throughout.

use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::sync::OnceLock;

use regex::Regex;

mod masked_use;
pub use masked_use::{MaskedUseError, MaskedUseReasons, get_masked_use, get_masked_use_reasons};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MatchMode {
    /// Conditionals are active iff the flag is in `uselist` (negated for `!flag?`).
    Normal,
    /// Every conditional is active, regardless of `uselist` (Portage's `matchall=True`).
    All,
    /// Every conditional is inactive, regardless of `uselist` (Portage's `matchnone=True`).
    None,
}

/// Category of a per-atom-token hook or `is_valid_flag` failure, mirroring
/// Portage's `InvalidAtom`/`InvalidData` `category=` (`dependency.syntax` is
/// the uncategorized walk error; these two file under their own bucket).
/// Portage: lib/portage/dep/__init__.py (the `category=` sites),
/// lib/_emerge/Package.py:534-557 (`_metadata_exception`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TokenErrorCategory {
    IuseMissing,
    EapiIncompatible,
}

/// What the per-atom-token hook of [`use_reduce_flat_validated`] reports for
/// one atom token.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TokenError {
    /// For `category: None` (syntax): the inner atom message; the walk wraps
    /// it as `Invalid atom ({message}), token {N}` (after the
    /// missing-whitespace check below). For `Some(_)`: the full bare message
    /// (no wrapper, no token suffix).
    pub message: String,
    pub category: Option<TokenErrorCategory>,
}

/// Parse/reduce error from a USE dependency string. `Display` reproduces
/// Portage's messages byte-for-byte (the contract suite pins these).
#[derive(Debug)]
pub enum Error {
    /// `invalid use flag '{flag}' in conditional '{conditional}'`
    InvalidUseFlag { flag: String, conditional: String },
    /// `expected: {expected}, got: ')', token {token}` where `expected`
    /// is either `dependency string` or `'('` at the call site.
    ExpectedCloseParen {
        expected: &'static str,
        token: usize,
    },
    /// `no matching '(' for ')', token {token}`
    NoMatchingOpen { token: usize },
    /// `expected: '(', got: '||', token {token}`
    ExpectedOpenGotOr { token: usize },
    /// `expected: '(', got: '{token}', token {at}`
    ExpectedOpenGotToken { token: String, at: usize },
    /// `SRC_URI arrow are only allowed in SRC_URI: token {token}`
    SrcUriArrow { token: usize },
    /// `conditional '{s}' not followed by a group`
    ConditionalNotFollowedByGroup { s: String },
    /// `'||' not followed by a group`
    OrNotFollowedByGroup,
    /// `Missing ')' at end of string`
    MissingCloseParen,
    /// `Missing '(' at end of string`
    MissingOpenParen,
    /// `Invalid atom ({message}), token {token}`: an atom token the hook
    /// rejected with an uncategorized ([`TokenErrorCategory`]-less) error.
    /// Portage: lib/portage/dep/__init__.py, the `token_class` except path.
    InvalidAtom { message: String, token: usize },
    /// `missing whitespace around '{what}' at '{text}', token {at}`: the
    /// hook rejected a token glued to `(`, `)` or `||`.
    /// Portage: lib/portage/dep/__init__.py:788-796 (`missing_white_space_check`).
    MissingWhitespace {
        what: &'static str,
        text: String,
        at: usize,
    },
    /// A categorized (`IUSE.missing`/`EAPI.incompatible`) failure from the
    /// hook or `is_valid_flag`: Portage's `InvalidDependString` with
    /// `errors=(e,)` renders as the bare message (Package.py:534-557 files
    /// it under its category, dropping the `Invalid atom (…), token N`
    /// wrapper).
    Categorized {
        message: String,
        category: TokenErrorCategory,
    },
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Error::InvalidUseFlag { flag, conditional } => {
                write!(
                    f,
                    "invalid use flag '{flag}' in conditional '{conditional}'"
                )
            }
            Error::ExpectedCloseParen { expected, token } => {
                write!(f, "expected: {expected}, got: ')', token {token}")
            }
            Error::NoMatchingOpen { token } => {
                write!(f, "no matching '(' for ')', token {token}")
            }
            Error::ExpectedOpenGotOr { token } => {
                write!(f, "expected: '(', got: '||', token {token}")
            }
            Error::ExpectedOpenGotToken { token, at } => {
                write!(f, "expected: '(', got: '{token}', token {at}")
            }
            Error::SrcUriArrow { token } => {
                write!(
                    f,
                    "SRC_URI arrow are only allowed in SRC_URI: token {token}"
                )
            }
            Error::ConditionalNotFollowedByGroup { s } => {
                write!(f, "conditional '{s}' not followed by a group")
            }
            Error::OrNotFollowedByGroup => write!(f, "'||' not followed by a group"),
            Error::MissingCloseParen => write!(f, "Missing ')' at end of string"),
            Error::MissingOpenParen => write!(f, "Missing '(' at end of string"),
            Error::InvalidAtom { message, token } => {
                write!(f, "Invalid atom ({message}), token {token}")
            }
            Error::MissingWhitespace { what, text, at } => {
                write!(
                    f,
                    "missing whitespace around '{what}' at '{text}', token {at}"
                )
            }
            Error::Categorized { message, .. } => write!(f, "{message}"),
        }
    }
}

impl std::error::Error for Error {}

impl From<Error> for String {
    fn from(e: Error) -> String {
        e.to_string()
    }
}

fn useflag_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"^[A-Za-z0-9][A-Za-z0-9+_@-]*$").unwrap())
}

/// Whether `flag` is a syntactically valid USE flag name (Portage's
/// `_get_useflag_re`; the same expression for every EAPI in 3.0.84).
pub fn is_valid_useflag(flag: &str) -> bool {
    useflag_re().is_match(flag)
}

/// Whether a `flag?`/`!flag?` token is active under `uselist`/`mode`.
/// Shared with portage-repo's LICENSE-grammar parser.
pub fn is_active(
    conditional: &str,
    uselist: &HashSet<String>,
    mode: MatchMode,
) -> Result<bool, Error> {
    let (flag, negated) = match conditional.strip_prefix('!') {
        Some(rest) => (&rest[..rest.len() - 1], true),
        None => (&conditional[..conditional.len() - 1], false),
    };
    if !useflag_re().is_match(flag) {
        return Err(Error::InvalidUseFlag {
            flag: flag.to_string(),
            conditional: conditional.to_string(),
        });
    }
    Ok(match mode {
        MatchMode::All => true,
        MatchMode::None => false,
        MatchMode::Normal => {
            (uselist.contains(flag) && !negated) || (!uselist.contains(flag) && negated)
        }
    })
}

/// Portage `use_reduce`'s `is_active` with `is_valid_flag` (dep:700-715):
/// validity is checked first, raising the `IUSE.missing` error at the
/// matching `)`, and `matchall` semantics apply (every valid conditional is
/// active). Unlike [`is_active`], no `useflag_re` check runs when the caller
/// supplies `is_valid_flag` (Portage checks one or the other).
pub fn is_active_validated(
    conditional: &str,
    is_valid_flag: &dyn Fn(&str) -> bool,
) -> Result<bool, Error> {
    let flag = match conditional.strip_prefix('!') {
        Some(rest) => &rest[..rest.len() - 1],
        None => &conditional[..conditional.len() - 1],
    };
    if !is_valid_flag(flag) {
        return Err(Error::Categorized {
            message: format!(
                "USE flag '{flag}' referenced in conditional '{conditional}' is not in IUSE"
            ),
            category: TokenErrorCategory::IuseMissing,
        });
    }
    Ok(true)
}

/// Portage `use_reduce`'s `missing_white_space_check` (dep:788-796): after an
/// atom token fails, a token glued to `(`, `)` or `||` reports the glue.
/// `pos` is the token's 0-based index; the message carries `pos + 1`.
fn missing_whitespace_check(token: &str, pos: usize) -> Result<(), Error> {
    for x in [")", "(", "||"] {
        if token.starts_with(x) || token.ends_with(x) {
            return Err(Error::MissingWhitespace {
                what: x,
                text: token.to_string(),
                at: pos + 1,
            });
        }
    }
    Ok(())
}

/// Maps one hook rejection to the walk error Portage raises at that token:
/// categorized errors stay bare; a syntax rejection first runs
/// [`missing_whitespace_check`], else wraps as `Invalid atom (…), token N`.
fn map_hook_error(token: &str, pos: usize, err: TokenError) -> Error {
    match err.category {
        Some(category) => Error::Categorized {
            message: err.message,
            category,
        },
        None => match missing_whitespace_check(token, pos) {
            Err(glue) => glue,
            Ok(()) => Error::InvalidAtom {
                message: err.message,
                token: pos + 1,
            },
        },
    }
}

/// `tokens` is the dep string pre-split on whitespace; returns the
/// flattened token list, or an `InvalidDependString`-mirroring error.
pub fn use_reduce_flat(
    tokens: &[String],
    uselist: &HashSet<String>,
    mode: MatchMode,
) -> Result<Vec<String>, Error> {
    walk_flat(tokens, &mut |cond| is_active(cond, uselist, mode), None)
}

/// One dep string like `use_reduce(matchall=True, flat=True,
/// token_class=Atom, is_valid_flag=…)`: the flat walk with a per-atom-token
/// hook. Each plain (non-conditional, non-operator) token goes through
/// `atom_hook(token, pos)` with the 0-based token position; the caller keeps
/// whatever the hook parsed. `^^`/`??` need no special case: `^^` is a plain
/// token (the hook rejects it), `??` is a conditional on flag `?` (checked
/// at its `)` like any other).
/// Portage: lib/portage/dep/__init__.py, `use_reduce` (the `token_class`
/// branch and `is_active` with `is_valid_flag`).
pub fn use_reduce_flat_validated(
    tokens: &[String],
    is_valid_flag: &dyn Fn(&str) -> bool,
    atom_hook: &mut AtomHook<'_>,
) -> Result<(), Error> {
    walk_flat(
        tokens,
        &mut |cond| is_active_validated(cond, is_valid_flag),
        Some(atom_hook),
    )
    .map(|_| ())
}

/// The per-atom-token hook of [`use_reduce_flat_validated`]: called with each
/// plain token and its 0-based position; the caller keeps whatever it parsed.
pub type AtomHook<'a> = dyn FnMut(&str, usize) -> Result<(), TokenError> + 'a;

/// Shared body of [`use_reduce_flat`] and [`use_reduce_flat_validated`]:
/// the stack/`need_bracket` machine is identical; only the conditional test
/// and the plain-token sink differ (push vs. hook).
pub(crate) fn walk_flat(
    tokens: &[String],
    on_conditional: &mut dyn FnMut(&str) -> Result<bool, Error>,
    mut on_atom: Option<&mut AtomHook<'_>>,
) -> Result<Vec<String>, Error> {
    let mut stack: Vec<Vec<String>> = vec![Vec::new()];
    let mut need_bracket = false;

    for (pos, token) in tokens.iter().enumerate() {
        match token.as_str() {
            "(" => {
                if tokens.get(pos + 1).map(String::as_str) == Some(")") {
                    // Portage reports the `(` token (1-based), not the `)`.
                    return Err(Error::ExpectedCloseParen {
                        expected: "dependency string",
                        token: pos + 1,
                    });
                }
                // "(" satisfies any pending "||"/"flag?" requirement.
                need_bracket = false;
                stack.push(Vec::new());
            }
            ")" => {
                if need_bracket {
                    return Err(Error::ExpectedCloseParen {
                        expected: "'('",
                        token: pos + 1,
                    });
                }
                if stack.len() <= 1 {
                    return Err(Error::NoMatchingOpen { token: pos + 1 });
                }
                let l = stack.pop().unwrap();
                let top = stack.last_mut().unwrap();
                let conditional = match top.last() {
                    Some(last) if last.ends_with('?') => Some(top.pop().unwrap()),
                    _ => None,
                };
                match conditional {
                    Some(cond) => {
                        if on_conditional(&cond)? {
                            stack.last_mut().unwrap().extend(l);
                        }
                    }
                    None => stack.last_mut().unwrap().extend(l),
                }
            }
            "||" => {
                if need_bracket {
                    return Err(Error::ExpectedOpenGotOr { token: pos + 1 });
                }
                need_bracket = true;
                stack.last_mut().unwrap().push("||".to_string());
            }
            "->" => {
                // `is_src_uri` is always false here, so arrows always fail.
                return Err(Error::SrcUriArrow { token: pos + 1 });
            }
            _ => {
                if need_bracket {
                    return Err(Error::ExpectedOpenGotToken {
                        token: token.to_string(),
                        at: pos + 1,
                    });
                }
                if token.ends_with('?') {
                    need_bracket = true;
                    stack.last_mut().unwrap().push(token.clone());
                } else if let Some(hook) = on_atom.as_mut() {
                    hook(token, pos).map_err(|err| map_hook_error(token, pos, err))?;
                } else {
                    stack.last_mut().unwrap().push(token.clone());
                }
            }
        }
    }

    if stack.len() != 1 {
        return Err(Error::MissingCloseParen);
    }
    if need_bracket {
        return Err(Error::MissingOpenParen);
    }

    Ok(stack.pop().unwrap())
}

/// A node of the nested-list shape Portage's `paren_reduce` builds: a
/// flag/`"||"` marker stays a sibling string before its own group. This
/// builder skips the redundant-bracket-collapsing optimizations.
#[derive(Debug, Clone, PartialEq, Eq)]
enum DepNode {
    Str(String),
    Group(Vec<DepNode>),
}

/// Builds the nested `DepNode` tree from `tokens`: same validation as
/// `use_reduce_flat` (same error messages), but building a tree instead
/// of eagerly flattening, so `select_subset` has actual group boundaries.
fn build_dep_tree(tokens: &[String]) -> Result<Vec<DepNode>, Error> {
    let mut stack: Vec<Vec<DepNode>> = vec![Vec::new()];
    let mut need_bracket = false;

    for (pos, token) in tokens.iter().enumerate() {
        match token.as_str() {
            "(" => {
                if tokens.get(pos + 1).map(String::as_str) == Some(")") {
                    return Err(Error::ExpectedCloseParen {
                        expected: "dependency string",
                        token: pos + 2,
                    });
                }
                need_bracket = false;
                stack.push(Vec::new());
            }
            ")" => {
                if need_bracket {
                    return Err(Error::ExpectedCloseParen {
                        expected: "'('",
                        token: pos + 1,
                    });
                }
                if stack.len() <= 1 {
                    return Err(Error::NoMatchingOpen { token: pos + 1 });
                }
                let l = stack.pop().unwrap();
                stack.last_mut().unwrap().push(DepNode::Group(l));
            }
            "||" => {
                if need_bracket {
                    return Err(Error::ExpectedOpenGotOr { token: pos + 1 });
                }
                need_bracket = true;
                stack
                    .last_mut()
                    .unwrap()
                    .push(DepNode::Str("||".to_string()));
            }
            "->" => {
                return Err(Error::SrcUriArrow { token: pos + 1 });
            }
            _ => {
                if need_bracket {
                    return Err(Error::ExpectedOpenGotToken {
                        token: token.to_string(),
                        at: pos + 1,
                    });
                }
                if token.ends_with('?') {
                    need_bracket = true;
                }
                stack.last_mut().unwrap().push(DepNode::Str(token.clone()));
            }
        }
    }

    if stack.len() != 1 {
        return Err(Error::MissingCloseParen);
    }
    if need_bracket {
        return Err(Error::MissingOpenParen);
    }

    Ok(stack.pop().unwrap())
}

struct SelectSubsetArgs<'a> {
    nodes: &'a [DepNode],
    disjunction: bool,
    selected: bool,
    subset: &'a HashSet<String>,
    uselist: &'a HashSet<String>,
    mode: MatchMode,
}

/// Portage's `select_subset`: walks the parsed tree keeping only atoms
/// reachable through a conditional whose flag is in `subset`.
/// `disjunction` holds directly inside a `"||"` member list; `selected`
/// holds once inside a subset-matching conditional. Other conditionals
/// are still evaluated via `is_active`.
fn select_subset(args: SelectSubsetArgs<'_>) -> Result<Vec<DepNode>, Error> {
    let SelectSubsetArgs {
        nodes,
        disjunction,
        selected,
        subset,
        uselist,
        mode,
    } = args;
    let mut result: Vec<DepNode> = Vec::new();
    let mut iter = nodes.iter();
    while let Some(node) = iter.next() {
        match node {
            DepNode::Group(children) => {
                // A bare grouping: selection state passes through unchanged.
                let sub = select_subset(SelectSubsetArgs {
                    nodes: children,
                    disjunction: false,
                    selected,
                    subset,
                    uselist,
                    mode,
                })?;
                if disjunction {
                    if !sub.is_empty() {
                        result.push(DepNode::Group(sub));
                    }
                } else {
                    result.extend(sub);
                }
            }
            DepNode::Str(s) if s.ends_with('?') => {
                let Some(DepNode::Group(children)) = iter.next() else {
                    return Err(Error::ConditionalNotFollowedByGroup { s: s.to_string() });
                };
                if is_active(s, uselist, mode)? {
                    let flag = &s[..s.len() - 1];
                    let now_selected = selected || subset.contains(flag);
                    let sub = select_subset(SelectSubsetArgs {
                        nodes: children,
                        disjunction: false,
                        selected: now_selected,
                        subset,
                        uselist,
                        mode,
                    })?;
                    if disjunction {
                        if !sub.is_empty() {
                            result.push(DepNode::Group(sub));
                        }
                    } else {
                        result.extend(sub);
                    }
                }
            }
            DepNode::Str(s) if s == "||" => {
                let Some(DepNode::Group(children)) = iter.next() else {
                    return Err(Error::OrNotFollowedByGroup);
                };
                let sub = select_subset(SelectSubsetArgs {
                    nodes: children,
                    disjunction: true,
                    selected,
                    subset,
                    uselist,
                    mode,
                })?;
                if !sub.is_empty() {
                    if disjunction {
                        result.extend(sub);
                    } else {
                        result.push(DepNode::Str("||".to_string()));
                        result.push(DepNode::Group(sub));
                    }
                }
            }
            DepNode::Str(s) => {
                if selected {
                    result.push(DepNode::Str(s.clone()));
                }
            }
        }
    }
    Ok(result)
}

/// Re-serializes a `DepNode` tree into a flat token stream for the final
/// `use_reduce_flat` flattening.
fn serialize_dep_tree(nodes: &[DepNode], out: &mut Vec<String>) {
    for node in nodes {
        match node {
            DepNode::Str(s) => out.push(s.clone()),
            DepNode::Group(children) => {
                out.push("(".to_string());
                serialize_dep_tree(children, out);
                out.push(")".to_string());
            }
        }
    }
}

/// The placeholder atom Portage substitutes for a `|| ( )` group that
/// reduced to nothing (EAPI 7+, `empty_groups_always_true` false).
const EMPTY_ANY_OF: &str = "__const__/empty-any-of";

fn ends_in_any_of_dep(stack: &[Vec<DepNode>], k: isize) -> bool {
    if k < 0 {
        return false;
    }
    matches!(
        stack.get(k as usize).and_then(|l| l.last()),
        Some(DepNode::Str(s)) if s == "||"
    )
}

/// Portage's `last_any_of_operator_level`: the level of the last `||`
/// operator still in effect for the current level, or `-1`.
fn last_any_of_operator_level(stack: &[Vec<DepNode>], mut k: isize) -> isize {
    while k >= 0 {
        if let Some(DepNode::Str(s)) = stack[k as usize].last() {
            if s == "||" {
                return k;
            }
            if !s.ends_with('?') {
                return -1;
            }
        }
        k -= 1;
    }
    -1
}

/// Portage's `special_append` (non-`opconvert` path): "use extend instead
/// of append if possible -- this kills all redundant brackets."
fn special_append(stack: &mut [Vec<DepNode>], level: usize, l: Vec<DepNode>, is_single: bool) {
    if !is_single {
        stack[level].push(DepNode::Group(l));
        return;
    }
    let l0_is_or = matches!(l.first(), Some(DepNode::Str(s)) if s == "||");
    if l0_is_or && ends_in_any_of_dep(stack, level as isize - 1) {
        // `l == ["||", Group]` -> splice the group's own contents.
        if let Some(DepNode::Group(inner)) = l.into_iter().nth(1) {
            stack[level].extend(inner);
        }
    } else if l.len() == 1 && matches!(l[0], DepNode::Group(_)) {
        let last = last_any_of_operator_level(stack, level as isize - 1);
        let DepNode::Group(inner) = l.into_iter().next().unwrap() else {
            unreachable!()
        };
        if last == -1 {
            stack[level].extend(inner);
        } else {
            stack[level].push(DepNode::Group(inner));
        }
    } else {
        stack[level].extend(l);
    }
}

/// Portage's `use_reduce` in `flat=False`, `opconvert=False` mode: the
/// nested stack reducer with every redundant-bracket optimization ported
/// as-is. An inactive `flag? ( )` group is dropped, an emptied `|| ( )`
/// becomes [`EMPTY_ANY_OF`]. Stays token/atom-agnostic; returns the reduced
/// tree re-serialized to a flat token stream.
// Portage: lib/portage/dep/__init__.py, use_reduce
pub fn use_reduce_structured(
    tokens: &[String],
    uselist: &HashSet<String>,
    mode: MatchMode,
) -> Result<Vec<String>, Error> {
    let mut stack: Vec<Vec<DepNode>> = vec![Vec::new()];
    let mut need_bracket = false;

    for (pos, token) in tokens.iter().enumerate() {
        match token.as_str() {
            "(" => {
                if tokens.get(pos + 1).map(String::as_str) == Some(")") {
                    return Err(Error::ExpectedCloseParen {
                        expected: "dependency string",
                        token: pos + 1,
                    });
                }
                need_bracket = false;
                stack.push(Vec::new());
            }
            ")" => {
                if need_bracket {
                    return Err(Error::ExpectedCloseParen {
                        expected: "'('",
                        token: pos + 1,
                    });
                }
                if stack.len() <= 1 {
                    return Err(Error::NoMatchingOpen { token: pos + 1 });
                }
                let mut l = stack.pop().unwrap();
                let level = stack.len() - 1;

                let is_single =
                    l.len() == 1 || (l.len() == 2 && matches!(&l[0], DepNode::Str(s) if s == "||"));
                let mut ignore = false;

                if let Some(DepNode::Str(last)) = stack[level].last() {
                    let last = last.clone();
                    if last == "||" && l.is_empty() {
                        l.push(DepNode::Str(EMPTY_ANY_OF.to_string()));
                        stack[level].pop();
                    } else if last.ends_with('?') {
                        if !is_active(&last, uselist, mode)? {
                            ignore = true;
                        }
                        stack[level].pop();
                    }
                }

                if !l.is_empty() && !ignore {
                    let ends_level = ends_in_any_of_dep(&stack, level as isize);
                    let ends_above = ends_in_any_of_dep(&stack, level as isize - 1);
                    if !ends_above && !ends_level {
                        stack[level].extend(l);
                    } else if stack[level].is_empty() {
                        special_append(&mut stack, level, l, is_single);
                    } else if is_single && ends_level {
                        stack[level].pop();
                        special_append(&mut stack, level, l, is_single);
                    } else if ends_level && ends_above {
                        stack[level].pop();
                        stack[level].extend(l);
                    } else {
                        special_append(&mut stack, level, l, is_single);
                    }
                }
            }
            "||" => {
                if need_bracket {
                    return Err(Error::ExpectedOpenGotOr { token: pos + 1 });
                }
                need_bracket = true;
                stack
                    .last_mut()
                    .unwrap()
                    .push(DepNode::Str("||".to_string()));
            }
            "->" => {
                return Err(Error::SrcUriArrow { token: pos + 1 });
            }
            _ => {
                if need_bracket {
                    return Err(Error::ExpectedOpenGotToken {
                        token: token.to_string(),
                        at: pos + 1,
                    });
                }
                if token.ends_with('?') {
                    need_bracket = true;
                }
                stack.last_mut().unwrap().push(DepNode::Str(token.clone()));
            }
        }
    }

    if stack.len() != 1 {
        return Err(Error::MissingCloseParen);
    }
    if need_bracket {
        return Err(Error::MissingOpenParen);
    }

    let mut out = Vec::new();
    serialize_dep_tree(&stack.pop().unwrap(), &mut out);
    Ok(out)
}

/// Portage's `subset` parameter as a two-pass operation: `select_subset`
/// over the nested structure first, then the ordinary `use_reduce_flat`.
/// Portage's `--with-test-deps` call extracts exactly the *additional*
/// deps a `test?` conditional contributes once `"test"` is forced on.
// Portage: lib/portage/dep/__init__.py, use_reduce; depgraph.py
pub fn use_reduce_flat_subset(
    tokens: &[String],
    uselist: &HashSet<String>,
    mode: MatchMode,
    subset: &HashSet<String>,
) -> Result<Vec<String>, Error> {
    let tree = build_dep_tree(tokens)?;
    let filtered = select_subset(SelectSubsetArgs {
        nodes: &tree,
        disjunction: false,
        selected: false,
        subset,
        uselist,
        mode,
    })?;
    let mut reserialized = Vec::new();
    serialize_dep_tree(&filtered, &mut reserialized);
    use_reduce_flat(&reserialized, uselist, mode)
}

/// One "alternative" inside a `"||"` group, consumed as one logical unit
/// even though a conditional spans two sibling `DepNode`s.
fn next_alternative<'a>(
    iter: &mut std::slice::Iter<'a, DepNode>,
) -> Option<Result<Vec<DepNode>, Error>> {
    let node = iter.next()?;
    Some(match node {
        DepNode::Str(s) if s.ends_with('?') => match iter.next() {
            Some(group @ DepNode::Group(_)) => Ok(vec![node.clone(), group.clone()]),
            _ => Err(Error::ConditionalNotFollowedByGroup { s: s.to_string() }),
        },
        other => Ok(vec![other.clone()]),
    })
}

/// How much a caller prefers one `"||"` alternative -- port of Portage
/// `dep_zapdeps`'s `choice_bins`: nine bins, first atom of the first
/// *selectable* choice in bin order.
// Portage: lib/portage/dep/dep_check.py, dep_zapdeps
///
/// ```text
/// for allow_masked in (False, True):
///     for choices in choice_bins:
///         for choice in choices:
///             if choice.all_available or allow_masked:
///                 return choice.atoms
/// ```
///
/// ```text
/// 0  preferred_in_graph          ( = preferred_installed = preferred_any_slot )
/// 1  preferred_non_installed
/// 2  unsat_use_in_graph
/// 3  unsat_use_installed
/// 4  unsat_use_non_installed
/// 5  other_installed
/// 6  other_installed_some
/// 7  other_installed_any_slot
/// 8  other
/// ```
///
/// Selection is two passes: only `is_selectable` ranks first, then the
/// `other_*` bins. The guard is portuale's own and stays `Unsatisfiable`.
///
/// The enum is ordered by bin ordinal (higher discriminant = more
/// preferred), with one extra lowest sentinel [`AltPreference::Unsatisfiable`].
/// Deriving `Ord` gives selection exactly the bin-order in either pass.
/// `BestVisibleAvailable` and `BestVisibleInstalled` are portuale's own: in plan
/// mode a branch the best visible candidates match outranks a merely installed
/// one (charter property 3); the installed bit stays the tie-break.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Default)]
pub enum AltPreference {
    /// No atom in this alternative resolves at all (portuale's guard only).
    /// Never selected, in either pass.
    #[default]
    Unsatisfiable,
    /// Bin 8: every atom resolves to *something*, but at least one only
    /// via a masked/forced USE change. Second-pass-only.
    Other,
    /// Bin 7: no full match exists, but some bare `cat/pkg` is installed.
    /// Second-pass-only.
    OtherInstalledAnySlot,
    /// Bin 6: like above, but at least one full vdb match succeeds.
    /// Second-pass-only.
    OtherInstalledSome,
    /// Bin 5: every full vdb match succeeds, yet not `all_available`.
    /// Second-pass-only.
    OtherInstalled,
    /// Bin 8's all-available half: resolves, but is demoted out of the
    /// preferred bins (downgrade guard, circular demotion or a masked USE
    /// change). Selectable ahead of every unavailable `other_*` bin.
    OtherAvailable,
    /// Bin 4: resolvable with unmasked USE-deps, but no single candidate
    /// satisfies them all. Selectable.
    UnsatUseNonInstalled,
    /// Bin 3: like `UnsatUseNonInstalled` but every atom's `cat/pkg` is
    /// already installed. Selectable.
    UnsatUseInstalled,
    /// Bin 2: like `UnsatUseNonInstalled` but every atom is already in
    /// the merge graph. Selectable.
    UnsatUseInGraph,
    /// Bin 1: resolvable, but at least one `cat/pkg` is not installed.
    /// Selectable.
    Available,
    /// Bin 0: every `cat/pkg` installed or in the graph. The top Portage bin.
    /// Selectable.
    Installed,
    /// Plan mode only (never reported for the resolver): every non-blocker
    /// atom is matched by the best visible candidate of its slot, but some
    /// `cat/pkg` is not installed. Outranks `Installed`. Selectable.
    BestVisibleAvailable,
    /// Plan mode only: like `BestVisibleAvailable`, with every `cat/pkg`
    /// having some installed instance (or being in the graph). The top
    /// rank. Selectable.
    BestVisibleInstalled,
}

impl AltPreference {
    /// Whether Portage's loop would pick this rank on its first pass.
    /// The `other_*` bins are only considered when nothing is selectable.
    pub fn is_selectable(self) -> bool {
        matches!(
            self,
            AltPreference::BestVisibleInstalled
                | AltPreference::BestVisibleAvailable
                | AltPreference::Installed
                | AltPreference::Available
                | AltPreference::UnsatUseInGraph
                | AltPreference::UnsatUseInstalled
                | AltPreference::UnsatUseNonInstalled
                | AltPreference::OtherAvailable
        )
    }
}

/// Portage's `_add_pkg_dep_string` `"||"` resolution, simplified: of every
/// alternative, picks the **first one with the highest [`AltPreference`]**
/// the probe reports. An alternative an inactive conditional emptied is
/// dropped before ranking. When every alternative empties, the group is
/// dropped if `empty_groups_always_true`, else it becomes the
/// [`EMPTY_ANY_OF`] placeholder. With *no* satisfiable alternative, the
/// whole group is kept as `use_reduce_flat` flattened it, so a dependency
/// portuale can't resolve is never silently dropped.
///
/// `tie_break` runs only on a tie at the best selectable rank: it gets the
/// tied alternatives' flattened atom lists, in order, and returns which
/// index wins (`&mut |_| 0` keeps first-listed-in-bin-wins).
// Portage: lib/portage/dep/dep_check.py, dep_zapdeps
pub type TieBreak<'a> = dyn FnMut(&[Vec<String>]) -> usize + 'a;

pub struct UseReduceFlatDisjunctiveArgs<'a> {
    pub tokens: &'a [String],
    pub uselist: &'a HashSet<String>,
    pub mode: MatchMode,
    pub empty_groups_always_true: bool,
    pub tie_break: &'a mut TieBreak<'a>,
}

pub fn use_reduce_flat_disjunctive(
    args: UseReduceFlatDisjunctiveArgs<'_>,
    alternative_satisfiable: &mut impl FnMut(&[String]) -> AltPreference,
) -> Result<Vec<String>, Error> {
    let UseReduceFlatDisjunctiveArgs {
        tokens,
        uselist,
        mode,
        empty_groups_always_true,
        tie_break,
    } = args;
    let tree = build_dep_tree(tokens)?;
    let resolved = resolve_disjunctions(
        ResolveDisjunctionsArgs {
            nodes: &tree,
            uselist,
            mode,
            empty_groups_always_true,
            tie_break,
        },
        alternative_satisfiable,
    )?;
    let mut reserialized = Vec::new();
    serialize_dep_tree(&resolved, &mut reserialized);
    use_reduce_flat(&reserialized, uselist, mode)
}

struct ResolveDisjunctionsArgs<'a> {
    nodes: &'a [DepNode],
    uselist: &'a HashSet<String>,
    mode: MatchMode,
    empty_groups_always_true: bool,
    tie_break: &'a mut TieBreak<'a>,
}

fn resolve_disjunctions(
    args: ResolveDisjunctionsArgs<'_>,
    alternative_satisfiable: &mut impl FnMut(&[String]) -> AltPreference,
) -> Result<Vec<DepNode>, Error> {
    let ResolveDisjunctionsArgs {
        nodes,
        uselist,
        mode,
        empty_groups_always_true,
        tie_break,
    } = args;
    let mut result: Vec<DepNode> = Vec::new();
    // Portage drains the plain `dep_stack` before the disjunctive stack,
    // so plain results are emitted first, then the `||`-chosen ones, each
    // in original order. An unresolved `||` group stays in place.
    // Portage: lib/portage/_emerge/depgraph.py, _create_graph
    let mut deferred: Vec<DepNode> = Vec::new();
    let mut iter = nodes.iter();
    while let Some(node) = iter.next() {
        match node {
            DepNode::Group(children) => {
                let resolved = resolve_disjunctions(
                    ResolveDisjunctionsArgs {
                        nodes: children,
                        uselist,
                        mode,
                        empty_groups_always_true,
                        tie_break,
                    },
                    alternative_satisfiable,
                )?;
                result.push(DepNode::Group(resolved));
            }
            DepNode::Str(s) if s.ends_with('?') => {
                let Some(DepNode::Group(children)) = iter.next() else {
                    return Err(Error::ConditionalNotFollowedByGroup { s: s.to_string() });
                };
                let resolved = resolve_disjunctions(
                    ResolveDisjunctionsArgs {
                        nodes: children,
                        uselist,
                        mode,
                        empty_groups_always_true,
                        tie_break,
                    },
                    alternative_satisfiable,
                )?;
                result.push(DepNode::Str(s.clone()));
                result.push(DepNode::Group(resolved));
            }
            DepNode::Str(s) if s == "||" => {
                let Some(DepNode::Group(alternatives)) = iter.next() else {
                    return Err(Error::OrNotFollowedByGroup);
                };
                // Two passes like Portage: rank every alternative, hand a tie
                // at the best bin to `tie_break`, and only consider the
                // non-selectable `other_*` bins when the first pass finds
                // nothing at all.
                let mut ranked: Vec<(AltPreference, Vec<DepNode>, Vec<String>)> = Vec::new();
                let mut alt_iter = alternatives.iter();
                while let Some(alt) = next_alternative(&mut alt_iter) {
                    // A nested `||` inside an arm resolves first, as Portage's
                    // recursive `dep_zapdeps` does.
                    let resolved = resolve_disjunctions(
                        ResolveDisjunctionsArgs {
                            nodes: &alt?,
                            uselist,
                            mode,
                            empty_groups_always_true,
                            tie_break,
                        },
                        alternative_satisfiable,
                    )?;
                    let mut flat = Vec::new();
                    serialize_dep_tree(&resolved, &mut flat);
                    let Ok(flat_atoms) = use_reduce_flat(&flat, uselist, mode) else {
                        continue;
                    };
                    // An alternative an inactive conditional emptied is not
                    // a rankable choice: skip it before probing.
                    if flat_atoms.is_empty() {
                        continue;
                    }
                    let rank = alternative_satisfiable(&flat_atoms);
                    ranked.push((rank, resolved, flat_atoms));
                }
                if ranked.is_empty() {
                    // Every alternative was emptied by inactive
                    // conditionals: drop the group, or emit the
                    // unsatisfiable placeholder as a `||`-chosen atom.
                    if !empty_groups_always_true {
                        deferred.push(DepNode::Str(EMPTY_ANY_OF.to_string()));
                    }
                    continue;
                }
                let mut selectable: Vec<&(AltPreference, Vec<DepNode>, Vec<String>)> = ranked
                    .iter()
                    .filter(|(r, _, _)| r.is_selectable())
                    .collect();
                if selectable.is_empty() {
                    // Second pass: never the circular-self-dep guard (no
                    // Portage equivalent), only a genuine `other_*` bin.
                    selectable = ranked
                        .iter()
                        .filter(|(r, _, _)| *r != AltPreference::Unsatisfiable)
                        .collect();
                }
                let best_rank = selectable.iter().map(|(r, _, _)| *r).max();
                let chosen_nodes = match best_rank {
                    None => None,
                    Some(best_rank) => {
                        let mut tied: Vec<(Vec<DepNode>, Vec<String>)> = selectable
                            .into_iter()
                            .filter(|(r, _, _)| *r == best_rank)
                            .map(|(_, nodes, flat)| (nodes.clone(), flat.clone()))
                            .collect();
                        let winner = if tied.len() == 1 {
                            0
                        } else {
                            let flats: Vec<Vec<String>> =
                                tied.iter().map(|(_, flat)| flat.clone()).collect();
                            tie_break(&flats).min(tied.len() - 1)
                        };
                        Some(tied.swap_remove(winner).0)
                    }
                };
                match chosen_nodes {
                    Some(alt_nodes) => deferred.extend(alt_nodes),
                    None => {
                        result.push(DepNode::Str("||".to_string()));
                        result.push(DepNode::Group(alternatives.clone()));
                    }
                }
            }
            DepNode::Str(s) => {
                result.push(DepNode::Str(s.clone()));
            }
        }
    }
    result.extend(deferred);
    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn toks(s: &str) -> Vec<String> {
        s.split_whitespace().map(String::from).collect()
    }

    fn set(items: &[&str]) -> HashSet<String> {
        items.iter().map(|s| s.to_string()).collect()
    }

    /// Tests map the old `bool` probe onto `Available` / `Unsatisfiable`;
    /// `Installed` is covered by portage-repo and the contract suite.
    fn pref(satisfiable: bool) -> AltPreference {
        if satisfiable {
            AltPreference::Available
        } else {
            AltPreference::Unsatisfiable
        }
    }

    /// Portage `use_reduce('x? ( a/b ) c/d::x', eapi='8', matchall=True,
    /// `is_valid_flag=…`, `token_class=Atom`, `flat=True)` visits atom tokens
    /// in order (live probe, 2026-10-11; S0 cell `t341-token` shows token 5).
    #[test]
    fn validated_walk_visits_atom_tokens_in_order() {
        let mut seen: Vec<(String, usize)> = Vec::new();
        let mut hook = |tok: &str, pos: usize| {
            seen.push((tok.to_string(), pos));
            Ok(())
        };
        use_reduce_flat_validated(
            &toks("x? ( dev-libs/a dev-libs/b ) dev-libs/c"),
            &|_| true,
            &mut hook,
        )
        .expect("clean dep string validates");
        assert_eq!(
            seen,
            vec![
                ("dev-libs/a".to_string(), 2),
                ("dev-libs/b".to_string(), 3),
                ("dev-libs/c".to_string(), 5),
            ]
        );
    }

    /// Portage: the same probe with a bad trailing atom reports
    /// `Invalid atom (c/d::x), token 5` (token counts `(`, `)`, `||`, `flag?`).
    #[test]
    fn validated_walk_reports_the_first_bad_atom_with_portage_token_count() {
        let mut hook = |tok: &str, _pos: usize| {
            if tok == "c/d::x" {
                Err(TokenError {
                    message: tok.to_string(),
                    category: None,
                })
            } else {
                Ok(())
            }
        };
        let err = use_reduce_flat_validated(&toks("x? ( a/b ) c/d::x"), &|_| true, &mut hook)
            .expect_err("bad trailing atom fails");
        assert_eq!(err.to_string(), "Invalid atom (c/d::x), token 5");
    }

    /// Portage runs `missing_white_space_check` after the atom fails
    /// (dep:788-796, called at dep:1031-1041): `'a/b('` reports the glue,
    /// not the atom (S0 cell `t341-glued`).
    #[test]
    fn validated_walk_reports_a_glued_paren_after_the_atom_fails() {
        let mut hook = |tok: &str, _pos: usize| {
            Err(TokenError {
                message: format!("no such atom {tok}"),
                category: None,
            })
        };
        let err = use_reduce_flat_validated(&toks("dev-libs/t341-dep("), &|_| true, &mut hook)
            .expect_err("glued paren fails");
        assert_eq!(
            err.to_string(),
            "missing whitespace around '(' at 'dev-libs/t341-dep(', token 1"
        );
    }

    /// Categorized hook failures (IUSE.missing, EAPI.incompatible) render
    /// the bare message, without the `Invalid atom (…), token N` wrapper
    /// (Package.py:534-557; S0 cells `t341-badcond`, `t341-qq`).
    #[test]
    fn validated_walk_reports_categorized_hook_errors_bare() {
        let msg = "USE flag 'x' referenced in conditional 'x?' in atom \
                   'dev-libs/t341-dep[x?]' is not in IUSE";
        let mut hook = |_tok: &str, _pos: usize| {
            Err(TokenError {
                message: msg.to_string(),
                category: Some(TokenErrorCategory::IuseMissing),
            })
        };
        let err = use_reduce_flat_validated(&toks("dev-libs/t341-dep[x?]"), &|_| true, &mut hook)
            .expect_err("categorized failure fails");
        assert_eq!(err.to_string(), msg);
    }

    /// Portage raises the IUSE.missing error in `is_active`, at the matching
    /// `)` (dep:700-715): no token suffix (S0 cell `t341-mixcat`).
    #[test]
    fn validated_walk_checks_conditionals_at_the_closing_paren() {
        let mut hook = |_tok: &str, _pos: usize| Ok(());
        let err = use_reduce_flat_validated(&toks("y? ( dev-libs/a )"), &|_| false, &mut hook)
            .expect_err("invalid conditional flag fails");
        assert_eq!(
            err.to_string(),
            "USE flag 'y' referenced in conditional 'y?' is not in IUSE"
        );
    }

    /// An invalid atom inside an invalid conditional group is reported first:
    /// the atom token is scanned before its group's `)` closes (S0 cell
    /// `t341-condfirst`: `Invalid atom (dev-libs/t341-dep::a), token 3`).
    #[test]
    fn validated_walk_reports_an_invalid_atom_inside_an_invalid_conditional_first() {
        let mut hook = |tok: &str, _pos: usize| {
            if tok == "dev-libs/t341-dep::a" {
                Err(TokenError {
                    message: tok.to_string(),
                    category: None,
                })
            } else {
                Ok(())
            }
        };
        let err =
            use_reduce_flat_validated(&toks("y? ( dev-libs/t341-dep::a )"), &|_| false, &mut hook)
                .expect_err("atom inside invalid conditional fails");
        assert_eq!(
            err.to_string(),
            "Invalid atom (dev-libs/t341-dep::a), token 3"
        );
    }

    /// Portage reports the empty group at the `(` token (1-based): `x? ( )`
    /// → token 2, `( )` → token 1 (live probe, 2026-10-11; S0 `t341-emptygrp`).
    #[test]
    fn flat_empty_group_reports_the_open_paren_token() {
        let err = use_reduce_flat(&toks("x? ( )"), &set(&[]), MatchMode::All)
            .expect_err("empty group fails");
        assert_eq!(
            err.to_string(),
            "expected: dependency string, got: ')', token 2"
        );
        let bare = use_reduce_flat(&toks("( )"), &set(&[]), MatchMode::All)
            .expect_err("bare empty group fails");
        assert_eq!(
            bare.to_string(),
            "expected: dependency string, got: ')', token 1"
        );
    }

    #[test]
    fn subset_extracts_only_the_gated_atoms() {
        let result = use_reduce_flat_subset(
            &toks("foobar test? ( dev-libs/a dev-libs/b )"),
            &set(&["test"]),
            MatchMode::Normal,
            &set(&["test"]),
        )
        .unwrap();
        assert_eq!(result, vec!["dev-libs/a", "dev-libs/b"]);
    }

    #[test]
    fn subset_excludes_deps_gated_by_a_different_conditional() {
        let result = use_reduce_flat_subset(
            &toks("foo? ( dev-libs/a ) test? ( dev-libs/b )"),
            &set(&["foo", "test"]),
            MatchMode::Normal,
            &set(&["test"]),
        )
        .unwrap();
        assert_eq!(result, vec!["dev-libs/b"]);
    }

    #[test]
    fn subset_still_honors_a_nested_non_subset_conditional_normally() {
        // "bar" isn't in the subset, so it is evaluated normally.
        let result_bar_on = use_reduce_flat_subset(
            &toks("test? ( bar? ( dev-libs/a ) )"),
            &set(&["test", "bar"]),
            MatchMode::Normal,
            &set(&["test"]),
        )
        .unwrap();
        assert_eq!(result_bar_on, vec!["dev-libs/a"]);

        let result_bar_off = use_reduce_flat_subset(
            &toks("test? ( bar? ( dev-libs/a ) )"),
            &set(&["test"]),
            MatchMode::Normal,
            &set(&["test"]),
        )
        .unwrap();
        assert!(result_bar_off.is_empty());
    }

    #[test]
    fn subset_negated_conditional_never_contributes() {
        // "!test?" never matches "test" in the subset.
        let result = use_reduce_flat_subset(
            &toks("!test? ( dev-libs/a )"),
            &set(&[]),
            MatchMode::Normal,
            &set(&["test"]),
        )
        .unwrap();
        assert!(result.is_empty());
    }

    #[test]
    fn subset_preserves_an_any_of_group_that_survives_filtering() {
        // Only the test-gated alternative survives; the "||" marker stays.
        let result = use_reduce_flat_subset(
            &toks("|| ( foo? ( dev-libs/a ) test? ( dev-libs/b ) )"),
            &set(&["test"]),
            MatchMode::Normal,
            &set(&["test"]),
        )
        .unwrap();
        assert_eq!(result, vec!["||", "dev-libs/b"]);
    }

    #[test]
    fn subset_of_an_unconditional_dep_string_yields_nothing() {
        let result = use_reduce_flat_subset(
            &toks("dev-libs/a dev-libs/b"),
            &set(&[]),
            MatchMode::Normal,
            &set(&["test"]),
        )
        .unwrap();
        assert!(result.is_empty());
    }

    #[test]
    fn disjunctive_picks_the_first_satisfiable_alternative() {
        // Only "b" is satisfiable; the rest is dropped entirely.
        let result = use_reduce_flat_disjunctive(
            UseReduceFlatDisjunctiveArgs {
                tokens: &toks("|| ( dev-libs/a dev-libs/b dev-libs/c )"),
                uselist: &HashSet::new(),
                mode: MatchMode::Normal,
                empty_groups_always_true: true,
                tie_break: &mut |_| 0,
            },
            &mut |atoms| pref(atoms == ["dev-libs/b"]),
        )
        .unwrap();
        assert_eq!(result, vec!["dev-libs/b"]);
    }

    #[test]
    fn disjunctive_falls_back_to_every_alternative_when_none_satisfiable() {
        // Nothing satisfiable: falls back to flattening everything.
        let result = use_reduce_flat_disjunctive(
            UseReduceFlatDisjunctiveArgs {
                tokens: &toks("|| ( dev-libs/a dev-libs/b )"),
                uselist: &HashSet::new(),
                mode: MatchMode::Normal,
                empty_groups_always_true: true,
                tie_break: &mut |_| 0,
            },
            &mut |_| AltPreference::Unsatisfiable,
        )
        .unwrap();
        assert_eq!(result, vec!["||", "dev-libs/a", "dev-libs/b"]);
    }

    #[test]
    fn disjunctive_treats_a_bracketed_multi_atom_alternative_as_one_unit() {
        // The first alternative is the pair (a AND b); it needs both.
        let result = use_reduce_flat_disjunctive(
            UseReduceFlatDisjunctiveArgs {
                tokens: &toks("|| ( ( dev-libs/a dev-libs/b ) dev-libs/c )"),
                uselist: &HashSet::new(),
                mode: MatchMode::Normal,
                empty_groups_always_true: true,
                tie_break: &mut |_| 0,
            },
            &mut |atoms| pref(atoms == ["dev-libs/a", "dev-libs/b"]),
        )
        .unwrap();
        assert_eq!(result, vec!["dev-libs/a", "dev-libs/b"]);
    }

    #[test]
    fn disjunctive_skips_the_bracketed_pair_when_only_one_half_is_satisfiable() {
        // Only "a" alone is satisfiable, so "c" wins instead.
        let result = use_reduce_flat_disjunctive(
            UseReduceFlatDisjunctiveArgs {
                tokens: &toks("|| ( ( dev-libs/a dev-libs/b ) dev-libs/c )"),
                uselist: &HashSet::new(),
                mode: MatchMode::Normal,
                empty_groups_always_true: true,
                tie_break: &mut |_| 0,
            },
            &mut |atoms| pref(atoms == ["dev-libs/c"]),
        )
        .unwrap();
        assert_eq!(result, vec!["dev-libs/c"]);
    }

    #[test]
    fn disjunctive_skips_an_emptied_alternative_and_selects_the_survivor() {
        // With "foo" off the emptied alternative is skipped; the probe
        // panics on an empty slice, so it must never see one.
        let result = use_reduce_flat_disjunctive(
            UseReduceFlatDisjunctiveArgs {
                tokens: &toks("|| ( foo? ( dev-libs/a ) dev-libs/b )"),
                uselist: &HashSet::new(),
                mode: MatchMode::Normal,
                empty_groups_always_true: true,
                tie_break: &mut |_| 0,
            },
            &mut |atoms: &[String]| {
                assert!(
                    !atoms.is_empty(),
                    "an emptied alternative must never reach the probe"
                );
                pref(atoms == ["dev-libs/b"])
            },
        )
        .unwrap();
        assert_eq!(result, vec!["dev-libs/b"]);
    }

    #[test]
    fn disjunctive_emptied_group_becomes_empty_any_of_placeholder() {
        // Fully-emptied group under EAPI 7+ rules: placeholder atom.
        let result = use_reduce_flat_disjunctive(
            UseReduceFlatDisjunctiveArgs {
                tokens: &toks("|| ( foo? ( dev-libs/a ) )"),
                uselist: &HashSet::new(),
                mode: MatchMode::Normal,
                empty_groups_always_true: false,
                tie_break: &mut |_| 0,
            },
            &mut |_: &[String]| -> AltPreference {
                panic!("no surviving alternative may reach the probe")
            },
        )
        .unwrap();
        assert_eq!(result, vec!["__const__/empty-any-of"]);
    }

    #[test]
    fn disjunctive_emptied_group_is_dropped_when_empty_groups_always_true() {
        // Fully-emptied group under EAPI <= 6 rules: dropped.
        let result = use_reduce_flat_disjunctive(
            UseReduceFlatDisjunctiveArgs {
                tokens: &toks("|| ( foo? ( dev-libs/a ) )"),
                uselist: &HashSet::new(),
                mode: MatchMode::Normal,
                empty_groups_always_true: true,
                tie_break: &mut |_| 0,
            },
            &mut |_: &[String]| -> AltPreference {
                panic!("no surviving alternative may reach the probe")
            },
        )
        .unwrap();
        assert!(result.is_empty());
    }

    /// Charter property 3: a best-visible first branch beats an installed-only second one.
    #[test]
    fn a_selectable_best_visible_alternative_beats_an_installed_one() {
        // Branch 1 is best-visible but uninstalled; branch 2 merely
        // installed. The best-visible rank is selectable, so the first
        // pass already picks branch 1.
        let result = use_reduce_flat_disjunctive(
            UseReduceFlatDisjunctiveArgs {
                tokens: &toks("|| ( dev-libs/a dev-libs/b )"),
                uselist: &HashSet::new(),
                mode: MatchMode::Normal,
                empty_groups_always_true: true,
                tie_break: &mut |_| 0,
            },
            &mut |atoms: &[String]| {
                if atoms == ["dev-libs/a"] {
                    AltPreference::BestVisibleAvailable
                } else {
                    AltPreference::Installed
                }
            },
        )
        .unwrap();
        assert_eq!(result, vec!["dev-libs/a"]);
    }

    #[test]
    fn disjunctive_prefers_an_installed_alternative_over_an_earlier_available_one() {
        // Bin 0 beats bin 1: `b` wins even though `a` is listed first.
        let result = use_reduce_flat_disjunctive(
            UseReduceFlatDisjunctiveArgs {
                tokens: &toks("|| ( dev-libs/a dev-libs/b )"),
                uselist: &HashSet::new(),
                mode: MatchMode::Normal,
                empty_groups_always_true: true,
                tie_break: &mut |_| 0,
            },
            &mut |atoms: &[String]| {
                if atoms == ["dev-libs/b"] {
                    AltPreference::Installed
                } else {
                    AltPreference::Available
                }
            },
        )
        .unwrap();
        assert_eq!(result, vec!["dev-libs/b"]);
    }

    /// Portage's first selection pass returns an all-available choice even
    /// from the `other` bin before any unavailable `other`/`other_installed`.
    #[test]
    fn disjunctive_prefers_an_available_demoted_alternative_over_a_missing_one() {
        let result = use_reduce_flat_disjunctive(
            UseReduceFlatDisjunctiveArgs {
                tokens: &toks("|| ( dev-libs/a dev-libs/b )"),
                uselist: &HashSet::new(),
                mode: MatchMode::Normal,
                empty_groups_always_true: true,
                tie_break: &mut |_| 0,
            },
            &mut |atoms: &[String]| {
                if atoms == ["dev-libs/b"] {
                    AltPreference::OtherAvailable
                } else {
                    AltPreference::Other
                }
            },
        )
        .unwrap();
        assert_eq!(result, vec!["dev-libs/b"]);
    }

    #[test]
    fn disjunctive_defers_a_tie_to_tie_break_and_keeps_first_when_it_says_zero() {
        // A tie: `tie_break` decides; `&mut |_| 0` keeps the first.
        let result = use_reduce_flat_disjunctive(
            UseReduceFlatDisjunctiveArgs {
                tokens: &toks("|| ( dev-libs/a dev-libs/b )"),
                uselist: &HashSet::new(),
                mode: MatchMode::Normal,
                empty_groups_always_true: true,
                tie_break: &mut |_| 0,
            },
            &mut |_| AltPreference::Available,
        )
        .unwrap();
        assert_eq!(result, vec!["dev-libs/a"]);
    }

    #[test]
    fn disjunctive_ties_call_tie_break_with_every_tied_alternatives_own_flat_atoms() {
        // `tie_break` gets the tied alternatives' flat atoms, in order.
        let mut seen: Vec<Vec<String>> = Vec::new();
        let result = use_reduce_flat_disjunctive(
            UseReduceFlatDisjunctiveArgs {
                tokens: &toks("|| ( dev-libs/a dev-libs/b )"),
                uselist: &HashSet::new(),
                mode: MatchMode::Normal,
                empty_groups_always_true: true,
                tie_break: &mut |alts: &[Vec<String>]| {
                    seen = alts.to_vec();
                    1
                },
            },
            &mut |_| AltPreference::Available,
        )
        .unwrap();
        assert_eq!(result, vec!["dev-libs/b"]);
        assert_eq!(
            seen,
            vec![
                vec!["dev-libs/a".to_string()],
                vec!["dev-libs/b".to_string()]
            ]
        );
    }

    #[test]
    fn disjunctive_never_calls_tie_break_for_a_single_alternative_at_the_best_rank() {
        // No tie, so `tie_break` must not run at all.
        let mut called = false;
        let result = use_reduce_flat_disjunctive(
            UseReduceFlatDisjunctiveArgs {
                tokens: &toks("|| ( dev-libs/a dev-libs/b )"),
                uselist: &HashSet::new(),
                mode: MatchMode::Normal,
                empty_groups_always_true: true,
                tie_break: &mut |_| {
                    called = true;
                    0
                },
            },
            &mut |atoms: &[String]| {
                if atoms == ["dev-libs/b"] {
                    AltPreference::Installed
                } else {
                    AltPreference::Available
                }
            },
        )
        .unwrap();
        assert_eq!(result, vec!["dev-libs/b"]);
        assert!(
            !called,
            "a single best-rank alternative must skip tie_break"
        );
    }

    /// A nested `||` inside an arm resolves before the outer arm is ranked.
    #[test]
    fn disjunctive_resolves_a_nested_group_before_ranking_its_arm() {
        let result = use_reduce_flat_disjunctive(
            UseReduceFlatDisjunctiveArgs {
                tokens: &toks(
                    "|| ( ( || ( dev-libs/missing dev-libs/a ) dev-libs/b ) dev-libs/c )",
                ),
                uselist: &HashSet::new(),
                mode: MatchMode::Normal,
                empty_groups_always_true: true,
                tie_break: &mut |_| 0,
            },
            &mut |atoms: &[String]| match atoms {
                [only] if only == "dev-libs/missing" => AltPreference::Other,
                [only] if only == "dev-libs/a" => AltPreference::Installed,
                atoms
                    if atoms.len() == 2
                        && atoms.contains(&"dev-libs/a".to_string())
                        && atoms.contains(&"dev-libs/b".to_string()) =>
                {
                    AltPreference::Installed
                }
                [only] if only == "dev-libs/b" => AltPreference::Available,
                [only] if only == "dev-libs/c" => AltPreference::Available,
                _ => AltPreference::Other,
            },
        )
        .unwrap();
        let mut sorted = result.clone();
        sorted.sort();
        assert_eq!(
            sorted,
            vec!["dev-libs/a".to_string(), "dev-libs/b".to_string()]
        );
    }

    #[test]
    fn disjunctive_leaves_non_disjunctive_deps_untouched() {
        let result = use_reduce_flat_disjunctive(
            UseReduceFlatDisjunctiveArgs {
                tokens: &toks("dev-libs/a foo? ( dev-libs/b )"),
                uselist: &set(&["foo"]),
                mode: MatchMode::Normal,
                empty_groups_always_true: true,
                tie_break: &mut |_| 0,
            },
            &mut |_| AltPreference::Unsatisfiable,
        )
        .unwrap();
        assert_eq!(result, vec!["dev-libs/a", "dev-libs/b"]);
    }

    /// Expected values from Portage's `use_reduce` (`flat=False` default).
    #[test]
    fn structured_matches_portage_use_reduce_normalization() {
        let cases: &[(&str, &[&str], &[&str])] = &[
            ("c/a c/b", &[], &["c/a", "c/b"]),
            ("( c/a c/b )", &[], &["c/a", "c/b"]),
            ("c/a ( ( c/b ) )", &[], &["c/a", "c/b"]),
            ("|| ( c/a c/b )", &[], &["||", "(", "c/a", "c/b", ")"]),
            ("|| ( c/b c/a )", &[], &["||", "(", "c/b", "c/a", ")"]),
            ("|| ( c/a )", &[], &["c/a"]),
            (
                "|| ( ( c/a c/b ) c/c )",
                &[],
                &["||", "(", "(", "c/a", "c/b", ")", "c/c", ")"],
            ),
            (
                "|| ( c/a ( c/b c/c ) )",
                &[],
                &["||", "(", "c/a", "(", "c/b", "c/c", ")", ")"],
            ),
            (
                "|| ( || ( c/a c/b ) c/c )",
                &[],
                &["||", "(", "c/a", "c/b", "c/c", ")"],
            ),
            ("c/a foo? ( c/b )", &["foo"], &["c/a", "c/b"]),
            ("c/a foo? ( c/b )", &[], &["c/a"]),
            ("|| ( c/a foo? ( c/b ) )", &[], &["c/a"]),
            (
                "|| ( c/a foo? ( c/b ) )",
                &["foo"],
                &["||", "(", "c/a", "c/b", ")"],
            ),
            ("|| ( foo? ( c/a c/b ) )", &["foo"], &["c/a", "c/b"]),
            (
                "|| ( foo? ( c/a ) bar? ( c/b ) )",
                &[],
                &["__const__/empty-any-of"],
            ),
            ("foo? ( bar? ( c/a ) )", &["foo"], &[]),
            (
                "|| ( c/a c/b ) c/c",
                &[],
                &["||", "(", "c/a", "c/b", ")", "c/c"],
            ),
            (
                "c/c || ( c/a c/b )",
                &[],
                &["c/c", "||", "(", "c/a", "c/b", ")"],
            ),
            (
                "|| ( c/a c/b ) || ( c/c c/d )",
                &[],
                &["||", "(", "c/a", "c/b", ")", "||", "(", "c/c", "c/d", ")"],
            ),
            ("foo? ( c/a bar? ( c/b ) )", &["foo"], &["c/a"]),
            (
                "foo? ( c/a bar? ( c/b ) )",
                &["foo", "bar"],
                &["c/a", "c/b"],
            ),
            ("|| ( foo? ( c/a ) c/b )", &[], &["c/b"]),
            (
                "|| ( foo? ( c/a ) c/b )",
                &["foo"],
                &["||", "(", "c/a", "c/b", ")"],
            ),
            (
                "|| ( ( foo? ( c/a ) c/x ) c/b )",
                &[],
                &["||", "(", "c/x", "c/b", ")"],
            ),
            (
                "|| ( c/a || ( c/b c/c ) )",
                &[],
                &["||", "(", "c/a", "c/b", "c/c", ")"],
            ),
            (
                "|| ( || ( c/a c/b ) )",
                &[],
                &["||", "(", "c/a", "c/b", ")"],
            ),
            ("( || ( c/a c/b ) )", &[], &["||", "(", "c/a", "c/b", ")"]),
            ("|| ( c/a ( c/b ) )", &[], &["||", "(", "c/a", "c/b", ")"]),
            (
                "|| ( ( c/a ) ( c/b ) )",
                &[],
                &["||", "(", "c/a", "c/b", ")"],
            ),
            ("|| ( ( c/a ) c/b )", &[], &["||", "(", "c/a", "c/b", ")"]),
            (
                "foo? ( || ( c/a c/b ) )",
                &["foo"],
                &["||", "(", "c/a", "c/b", ")"],
            ),
            ("foo? ( || ( c/a c/b ) )", &[], &[]),
            (
                "|| ( foo? ( c/a c/b ) c/c )",
                &["foo"],
                &["||", "(", "(", "c/a", "c/b", ")", "c/c", ")"],
            ),
            ("|| ( foo? ( c/a c/b ) c/c )", &[], &["c/c"]),
        ];
        for (s, u, expected) in cases {
            let got =
                use_reduce_structured(&toks(s), &set(u), MatchMode::Normal).unwrap_or_else(|e| {
                    panic!("use_reduce_structured({s:?}) errored: {e}");
                });
            assert_eq!(
                got,
                expected.iter().map(|s| s.to_string()).collect::<Vec<_>>(),
                "input {s:?} uselist {u:?}"
            );
        }
    }

    /// The reducer hands each atom token to the `token_class` hook whole
    /// and in one piece, so an Atom hook rejects a bad atom exactly where
    /// the constructor does.
    #[test]
    fn validated_walk_passes_probe_atoms_to_the_hook_whole() {
        let mut seen: Vec<String> = Vec::new();
        let mut hook = |tok: &str, _pos: usize| {
            seen.push(tok.to_string());
            if tok == "cat/pkg[a(+),-a]" {
                Err(TokenError {
                    message: "Invalid use dep: '-a'".to_string(),
                    category: None,
                })
            } else {
                Ok(())
            }
        };
        let err = use_reduce_flat_validated(
            &toks("games-arcade/2048 dev-util/timidity-- cat/pkg[a(+),-a]"),
            &|_| true,
            &mut hook,
        )
        .expect_err("the third atom is refused by the hook");
        assert_eq!(
            seen,
            vec![
                "games-arcade/2048".to_string(),
                "dev-util/timidity--".to_string(),
                "cat/pkg[a(+),-a]".to_string(),
            ]
        );
        assert_eq!(
            err.to_string(),
            "Invalid atom (Invalid use dep: '-a'), token 3"
        );
    }

    /// The string path does not parse the atom at all, so it returns a
    /// bad atom unchanged -- Portage's `use_reduce` without `token_class`
    /// does the same, and this crate copies it deliberately: validation
    /// only happens through the hook.
    #[test]
    fn string_path_returns_probe_atoms_unvalidated() {
        let atoms = [
            "games-arcade/2048",
            "dev-util/timidity--",
            "cat/pkg[a(+),-a]",
        ];
        let got = use_reduce_flat(&toks(&atoms.join(" ")), &set(&[]), MatchMode::Normal)
            .expect("the string path never rejects a use dep");
        assert_eq!(got, atoms.iter().map(|s| s.to_string()).collect::<Vec<_>>());
    }
}

/// The mark a bootstrap (reduced-USE first) build carries: the single flag
/// removed and the declared USE. The marker, not the outcome, tells the rows apart.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BootstrapUse {
    /// The one flag forced off for the boot build (stored bare: `useboh`).
    pub reduced_flag: String,
    /// The full declared USE of the definitive build, sorted.
    pub declared_use: Vec<String>,
}

/// Bit positions follow `portage-world`'s `DEP_KEYS` order (`DEPEND`,
/// `RDEPEND`, `PDEPEND`, `BDEPEND`, `IDEPEND`): the build-time keys are
/// `DEPEND`, `BDEPEND` and `IDEPEND`. Both cycle reporters feed kinds maps
/// in this layout, so the reduction rule below reads them without knowing
/// which side built them.
pub const BUILD_KIND_MASK: u8 = 0b11001;

/// Each atom occurrence of `dep_str` with the positive USE flags guarding it
/// (nested conditionals accumulate), in string order. Occurrences, not distinct
/// atoms, are the unit: an unguarded second arm keeps the edge. A negated
/// `!flag?` arm guards nothing here (the single-flag boot shape cannot express
/// it). Best-effort: unbalanced input yields the guards seen before the break.
pub fn conditional_guards(dep_str: &str) -> Vec<(String, BTreeSet<String>)> {
    let mut out: Vec<(String, BTreeSet<String>)> = Vec::new();
    let mut active: Vec<String> = Vec::new();
    let mut levels: Vec<usize> = Vec::new();
    let mut pending: Vec<String> = Vec::new();
    for tok in dep_str.split_whitespace() {
        if let Some(flag) = tok.strip_suffix('?') {
            // A negated arm adds no guard (see above); a positive one waits
            // for its group — a stray conditional with no group is dropped,
            // the way the validating walk rejects it.
            if !flag.starts_with('!') {
                pending.push(flag.to_string());
            }
        } else if tok == "(" {
            levels.push(active.len());
            active.append(&mut pending);
        } else if tok == ")" {
            pending.clear();
            if let Some(len) = levels.pop() {
                active.truncate(len);
            }
        } else {
            pending.clear();
            if tok != "||" {
                out.push((tok.to_string(), active.iter().cloned().collect()));
            }
        }
    }
    out
}

/// The smallest deterministic single-flag reduction breaking a reported cycle
/// set: `(boot slot, flag to force off)`, or `None` when no single flag breaks
/// any reported cycle. `use_guards` maps each directed edge to the USE flags
/// whose removal drops it; `kinds` carries the `*DEPEND` bits per edge. Ties:
/// more cycles broken, then reported-cycle order, member (name) order, then the
/// first flag. `eligible(boot slot, flag)` filters candidates before the ties.
/// `eligible(boot slot, flag)` filters the candidates before the tie-breaks,
/// so a refused flag hands the choice to the next one.
pub fn bootstrap_reduction(
    cycles: &[Vec<String>],
    edges: &BTreeMap<String, BTreeSet<String>>,
    kinds: &BTreeMap<(String, String), u8>,
    use_guards: &BTreeMap<(String, String), BTreeSet<String>>,
    eligible: &dyn Fn(&str, &str) -> bool,
) -> Option<(String, String)> {
    let cycles: Vec<Vec<String>> = cycles
        .iter()
        .map(|c| {
            let mut m = c.clone();
            m.sort();
            m
        })
        .collect();
    let drops = |edge: &(String, String), flag: &str| {
        use_guards.get(edge).is_some_and(|g| g.contains(flag))
    };
    let is_build_kind =
        |edge: &(String, String)| kinds.get(edge).is_none_or(|m| m & BUILD_KIND_MASK != 0);
    let breaks_cycle = |cycle: &[String], flag: &str| {
        cycle.iter().any(|m| {
            edges.get(m).is_some_and(|to| {
                to.iter().any(|n| {
                    cycle.contains(n)
                        && is_build_kind(&(m.clone(), n.clone()))
                        && drops(&(m.clone(), n.clone()), flag)
                })
            })
        })
    };
    type Rank = (std::cmp::Reverse<usize>, usize, usize, String);
    let mut best: Option<(Rank, String)> = None;
    for (ci, cycle) in cycles.iter().enumerate() {
        for (mi, m) in cycle.iter().enumerate() {
            let mut flags: BTreeSet<&String> = BTreeSet::new();
            for n in edges.get(m).into_iter().flatten() {
                let edge = (m.clone(), n.clone());
                if cycle.contains(n)
                    && is_build_kind(&edge)
                    && let Some(g) = use_guards.get(&edge)
                {
                    flags.extend(g);
                }
            }
            for flag in flags.into_iter().filter(|f| eligible(m, f)) {
                let broken = cycles.iter().filter(|c| breaks_cycle(c, flag)).count();
                let key = (std::cmp::Reverse(broken), ci, mi, flag.clone());
                if best.as_ref().is_none_or(|(k, _)| key < *k) {
                    best = Some((key, m.clone()));
                }
            }
        }
    }
    best.map(|((_, _, _, flag), m)| (m, flag))
}

/// [`bootstrap_reduction`] run twice: first with only the flags for which
/// `eligible(slot, flag, true)` holds, then, if none, with
/// `eligible(slot, flag, false)` (the third argument is "keep
/// `REQUIRED_USE`"). The one place both emitters take the choice from.
pub fn bootstrap_reduction_strict_first(
    cycles: &[Vec<String>],
    edges: &BTreeMap<String, BTreeSet<String>>,
    kinds: &BTreeMap<(String, String), u8>,
    use_guards: &BTreeMap<(String, String), BTreeSet<String>>,
    eligible: &dyn Fn(&str, &str, bool) -> bool,
) -> Option<(String, String)> {
    [true, false].into_iter().find_map(|strict| {
        bootstrap_reduction(cycles, edges, kinds, use_guards, &|n, f| {
            eligible(n, f, strict)
        })
    })
}

/// Whether `goal` holds for a node reachable from `start` (not `start`
/// itself, unless a path returns to it) over the edges `keep` accepts.
pub fn reaches(
    edges: &BTreeMap<String, BTreeSet<String>>,
    start: &str,
    keep: &dyn Fn(&str, &str) -> bool,
    goal: &dyn Fn(&str) -> bool,
) -> bool {
    let mut visited: BTreeSet<&str> = BTreeSet::from([start]);
    let mut stack: Vec<&str> = vec![start];
    while let Some(node) = stack.pop() {
        for next in edges.get(node).into_iter().flatten() {
            if !keep(node, next) {
                continue;
            }
            if goal(next) {
                return true;
            }
            if visited.insert(next) {
                stack.push(next);
            }
        }
    }
    false
}

/// Whether the reduced boot build still needs a cycle member at build time:
/// a walk from `boot` over the build-kind edges minus the ones the reduced
/// flag drops; `true` means the reduction did not break the need, so both
/// emitters refuse the bootstrap (no second full resolve). `members` holds
/// every reported cycle member (the boot slot itself included); reaching
/// any of them, including back to the boot slot, counts.
#[allow(clippy::too_many_arguments)]
pub fn boot_closure_reaches_member(
    edges: &BTreeMap<String, BTreeSet<String>>,
    kinds: &BTreeMap<(String, String), u8>,
    use_guards: &BTreeMap<(String, String), BTreeSet<String>>,
    boot: &str,
    reduced_flag: &str,
    members: &BTreeSet<String>,
) -> bool {
    let kept = |from: &str, to: &str| {
        let edge = (from.to_string(), to.to_string());
        kinds.get(&edge).is_none_or(|m| m & BUILD_KIND_MASK != 0)
            && !use_guards
                .get(&edge)
                .is_some_and(|g| g.contains(reduced_flag))
    };
    reaches(edges, boot, &kept, &|n| members.contains(n))
}

#[cfg(test)]
mod bootstrap_tests {
    use super::*;

    fn edges(pairs: &[(&str, &[&str])]) -> BTreeMap<String, BTreeSet<String>> {
        pairs
            .iter()
            .map(|(n, to)| {
                (
                    (*n).to_string(),
                    to.iter().map(|t| (*t).to_string()).collect(),
                )
            })
            .collect()
    }

    fn kinds(pairs: &[((&str, &str), u8)]) -> BTreeMap<(String, String), u8> {
        pairs
            .iter()
            .map(|((from, to), mask)| ((from.to_string(), to.to_string()), *mask))
            .collect()
    }

    fn guards(pairs: &[((&str, &str), &[&str])]) -> BTreeMap<(String, String), BTreeSet<String>> {
        pairs
            .iter()
            .map(|((from, to), flags)| {
                (
                    (from.to_string(), to.to_string()),
                    flags.iter().map(|f| (*f).to_string()).collect(),
                )
            })
            .collect()
    }

    /// Charter 2a: the owner's pair reduces to `otherpkg` with `-useboh`.
    #[test]
    fn a_bootstrap_reduction_picks_useboh_on_otherpkg() {
        let other = "dev-libs/w749otherpkg:0";
        let new = "dev-libs/w749pkgnew:0";
        let cycles = vec![vec![other.to_string(), new.to_string()]];
        let edges = edges(&[(other, &[new]), (new, &[other])]);
        let kinds = kinds(&[((other, new), 0b01000), ((new, other), 0b01000)]);
        let guards = guards(&[((other, new), &["useboh"]), ((new, other), &["usefoo"])]);
        assert_eq!(
            bootstrap_reduction(&cycles, &edges, &kinds, &guards, &|_, _| true),
            Some((other.to_string(), "useboh".to_string()))
        );
    }

    /// The shared-guard tie-break: one flag breaking two reported cycles
    /// wins even when reported order meets another cycle first.
    #[test]
    fn a_flag_breaking_two_cycles_wins_over_cycle_order() {
        let a0 = "dev-libs/xa0:0";
        let a1 = "dev-libs/xa1:0";
        let b0 = "dev-libs/xb0:0";
        let b1 = "dev-libs/xb1:0";
        let cycles = vec![
            vec![a0.to_string(), a1.to_string()],
            vec![b0.to_string(), b1.to_string()],
        ];
        let edges = edges(&[(a0, &[a1]), (a1, &[a0]), (b0, &[b1]), (b1, &[b0])]);
        let kinds = kinds(&[
            ((a0, a1), 0b01000),
            ((a1, a0), 0b01000),
            ((b0, b1), 0b01000),
            ((b1, b0), 0b01000),
        ]);
        let guards = guards(&[((a0, a1), &["shared", "zona"]), ((b0, b1), &["shared"])]);
        assert_eq!(
            bootstrap_reduction(&cycles, &edges, &kinds, &guards, &|_, _| true),
            Some((a0.to_string(), "shared".to_string()))
        );
    }

    /// No single flag on the first cycle's edges breaks it (unconditional),
    /// so the reduction falls through to the next cycle.
    #[test]
    fn an_unbreakable_first_cycle_falls_through_to_the_next() {
        let a0 = "dev-libs/xa0:0";
        let a1 = "dev-libs/xa1:0";
        let b0 = "dev-libs/xb0:0";
        let b1 = "dev-libs/xb1:0";
        let cycles = vec![
            vec![a0.to_string(), a1.to_string()],
            vec![b0.to_string(), b1.to_string()],
        ];
        let edges = edges(&[(a0, &[a1]), (a1, &[a0]), (b0, &[b1]), (b1, &[b0])]);
        let kinds = kinds(&[
            ((a0, a1), 0b01000),
            ((a1, a0), 0b01000),
            ((b0, b1), 0b01000),
            ((b1, b0), 0b01000),
        ]);
        let guards = guards(&[((b0, b1), &["useboh"])]);
        assert_eq!(
            bootstrap_reduction(&cycles, &edges, &kinds, &guards, &|_, _| true),
            Some((b0.to_string(), "useboh".to_string()))
        );
    }

    /// All arms unconditional: no single-flag reduction exists, so the
    /// cycles are reported as today (STOP rule 1).
    #[test]
    fn no_single_flag_reduction_returns_none() {
        let a0 = "dev-libs/xa0:0";
        let a1 = "dev-libs/xa1:0";
        let cycles = vec![vec![a0.to_string(), a1.to_string()]];
        let edges = edges(&[(a0, &[a1]), (a1, &[a0])]);
        let kinds = kinds(&[((a0, a1), 0b01000), ((a1, a0), 0b01000)]);
        assert_eq!(
            bootstrap_reduction(&cycles, &edges, &kinds, &BTreeMap::new(), &|_, _| true),
            None
        );
    }

    /// Reported cycle order decides between two independent guarded cycles:
    /// same input in any map insertion order reduces the same way.
    #[test]
    fn reduction_order_is_sorted_cycle_order_deterministic() {
        let a0 = "dev-libs/xa0:0";
        let a1 = "dev-libs/xa1:0";
        let b0 = "dev-libs/xb0:0";
        let b1 = "dev-libs/xb1:0";
        let cycles = vec![
            vec![a0.to_string(), a1.to_string()],
            vec![b0.to_string(), b1.to_string()],
        ];
        let edges = edges(&[(a0, &[a1]), (a1, &[a0]), (b0, &[b1]), (b1, &[b0])]);
        let kinds = kinds(&[
            ((a0, a1), 0b01000),
            ((a1, a0), 0b01000),
            ((b0, b1), 0b01000),
            ((b1, b0), 0b01000),
        ]);
        let guards = guards(&[((a0, a1), &["zona"]), ((b0, b1), &["useboh"])]);
        let first = bootstrap_reduction(&cycles, &edges, &kinds, &guards, &|_, _| true);
        assert_eq!(first, Some((a0.to_string(), "zona".to_string())));
        assert_eq!(
            first,
            bootstrap_reduction(&cycles, &edges, &kinds, &guards, &|_, _| true)
        );
    }

    /// STOP rule 2: the reduced boot build still reaches the other member
    /// through an unguarded build-time path, so the bootstrap is refused.
    #[test]
    fn a_boot_closure_that_still_reaches_the_member_is_refused() {
        let other = "dev-libs/w753otherpkg:0";
        let new = "dev-libs/w753pkgnew:0";
        let mid = "dev-libs/w753mid:0";
        let graph = edges(&[(other, &[new, mid]), (mid, &[new]), (new, &[other])]);
        let kinds = kinds(&[
            ((other, new), 0b01000),
            ((other, mid), 0b01000),
            ((mid, new), 0b01000),
            ((new, other), 0b01000),
        ]);
        let guards = guards(&[((other, new), &["useboh"]), ((new, other), &["usefoo"])]);
        let members: BTreeSet<String> = [other, new].iter().map(|s| s.to_string()).collect();
        assert!(boot_closure_reaches_member(
            &graph, &kinds, &guards, other, "useboh", &members
        ));
        // The owner's pair has no such path: the reduction breaks the need.
        let plain = edges(&[(other, &[new]), (new, &[other])]);
        assert!(!boot_closure_reaches_member(
            &plain, &kinds, &guards, other, "useboh", &members
        ));
    }

    /// A USE-gated self-loop reduces like any other single-flag shape:
    /// the one arm drops under its flag, so the loop breaks (the boot
    /// closure then has nowhere to go).
    #[test]
    fn a_use_gated_self_loop_reduces() {
        let m = "dev-libs/w753self:0";
        let cycles = vec![vec![m.to_string()]];
        let edges = edges(&[(m, &[m])]);
        let kinds = kinds(&[((m, m), 0b01000)]);
        let guards = guards(&[((m, m), &["usefoo"])]);
        assert_eq!(
            bootstrap_reduction(&cycles, &edges, &kinds, &guards, &|_, _| true),
            Some((m.to_string(), "usefoo".to_string()))
        );
        let members: BTreeSet<String> = [m.to_string()].into_iter().collect();
        assert!(!boot_closure_reaches_member(
            &edges, &kinds, &guards, m, "usefoo", &members
        ));
    }

    /// The string→flags parser behind the guard map: nested conditionals
    /// accumulate, negated arms guard nothing, `||` markers carry none —
    /// and a repeated atom keeps one entry per occurrence, so an unguarded
    /// second arm is visible to the universal check.
    #[test]
    fn conditional_guards_collects_the_active_flag_stack_per_atom() {
        let guards = conditional_guards(
            "usefoo? ( dev-libs/a dev-libs/b ) !useboh? ( dev-libs/c ) dev-libs/d",
        );
        let of = |atom: &str| {
            guards
                .iter()
                .filter(|(a, _)| a == atom)
                .map(|(_, g)| g.clone())
                .collect::<Vec<_>>()
        };
        assert_eq!(
            of("dev-libs/a"),
            vec![BTreeSet::from(["usefoo".to_string()])]
        );
        assert_eq!(
            of("dev-libs/b"),
            vec![BTreeSet::from(["usefoo".to_string()])]
        );
        assert_eq!(of("dev-libs/c"), vec![BTreeSet::new()]);
        assert_eq!(of("dev-libs/d"), vec![BTreeSet::new()]);
        let nested = conditional_guards("a? ( b? ( dev-libs/x ) dev-libs/y )");
        let nof = |atom: &str| {
            nested
                .iter()
                .filter(|(a, _)| a == atom)
                .map(|(_, g)| g.clone())
                .collect::<Vec<_>>()
        };
        assert_eq!(
            nof("dev-libs/x"),
            vec![BTreeSet::from(["a".to_string(), "b".to_string()])]
        );
        assert_eq!(nof("dev-libs/y"), vec![BTreeSet::from(["a".to_string()])]);
        // A repeated atom keeps both occurrences: the unguarded arm keeps the edge.
        let repeated = conditional_guards("doc? ( dev-libs/x ) nls? ( dev-libs/x )");
        assert_eq!(
            repeated
                .iter()
                .filter(|(a, _)| a == "dev-libs/x")
                .map(|(_, g)| g.clone())
                .collect::<Vec<_>>(),
            vec![
                BTreeSet::from(["doc".to_string()]),
                BTreeSet::from(["nls".to_string()])
            ]
        );
    }
}
