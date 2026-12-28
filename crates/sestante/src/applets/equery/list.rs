//! `equery list`, and the row printing `hasuse` and `has` share with it.

use std::io::Write;

use super::{Eq, query};
use crate::applets::args::{self, Parsed};
use crate::applets::pkgmatch::Pkg;
use crate::binpkgs::{self, Bin};
use crate::common::Output;
use crate::ctx::ReadDb;
use crate::json;

const USAGE: &str = "usage: equery list [-d] [-f] [-F TEMPLATE] <query>...  : list installed packages matching the query";
const KNOWN: &[&str] = &[
    "h",
    "help",
    "d",
    "duplicates",
    "f",
    "full-regex",
    "F",
    "format",
    "e",
    "exact-name",
    "i",
    "include-installed",
    "installed",
    "all",
    "m",
    "mask-reason",
    "I",
    "exclude-installed",
    "o",
    "overlay-tree",
    "p",
    "portage-tree",
    "b",
    "binpkgs-missing",
];
const LATER: &[&str] = &[];

/// The location column of a package that is installed; the tree is never read.
const LOCATION: &str = "I--";
/// The mask column: nothing is known about a mask without the tree.
const MASK: &str = "  ";

/// The columns of a row that come from the tree rather than the installed database.
pub(super) struct Cols {
    pub location: String,
    pub mask: String,
    pub keywords: String,
    /// The repository the package comes from.
    pub repo: String,
}

impl Cols {
    /// What an installed package shows when the tree is not read.
    pub(super) fn installed() -> Cols {
        Cols {
            location: LOCATION.to_string(),
            mask: MASK.to_string(),
            keywords: String::new(),
            repo: String::new(),
        }
    }
}

/// Prints `msg` as an error of `module` and gives the exit code.
pub(super) fn fail(err: &mut dyn Write, module: &str, msg: &str) -> u8 {
    let _ = writeln!(err, "equery {module}: {msg}");
    crate::EXIT_ERROR
}

/// What a module accepts on its command line.
pub(super) struct Spec<'a> {
    pub module: &'a str,
    /// Options that take a value.
    pub with_value: &'a [&'a str],
    pub known: &'a [&'a str],
    /// Options of the original that need the tree.
    pub later: &'a [&'a str],
    pub usage: &'a str,
}

/// Scans the options of a module.
///
/// `Err` carries the exit code, with the message already written: 0 for
/// `-h`, 2 for an unknown option, a missing value or an option that needs
/// the tree.
pub(super) fn options(
    spec: &Spec,
    argv: &[String],
    out: &mut dyn Write,
    err: &mut dyn Write,
) -> Result<Parsed, u8> {
    let module = spec.module;
    let p = args::parse(argv, spec.with_value).map_err(|e| fail(err, module, &e))?;
    if p.has(&["h", "help"]) {
        let _ = writeln!(out, "{}", spec.usage);
        return Err(0);
    }
    if let Some(bad) = p.unknown(spec.known) {
        let why = if spec.later.contains(&bad.trim_start_matches('-')) {
            "needs the repository tree and is not implemented yet"
        } else {
            "is not an option of this module"
        };
        return Err(fail(err, module, &format!("{bad} {why}")));
    }
    Ok(p)
}

/// The `-F` template, when given.
pub(super) fn template(p: &Parsed) -> Option<&str> {
    p.value(&["F", "format"])
}

/// The `* Searching for ...` line of the verbose text form.
pub(super) fn heading(eq: &Eq, out: &mut dyn Write, what: &str) {
    if eq.verbose() {
        let _ = writeln!(out, " * Searching for {what}");
    }
}

/// Fills a template: `$name` and `${name}` are replaced by what the installed
/// database knows, `$$` is a dollar, a name that is not known stays as written.
pub(super) fn expand(tpl: &str, pkg: &Pkg, repo: &str, cols: &Cols) -> String {
    let (version, revision) = split_revision(&pkg.pv);
    let name = |n: &str| -> Option<String> {
        Some(match n {
            "location" => cols.location.clone(),
            "mask" => cols.mask.clone(),
            "mask2" => String::new(),
            "keywords" => cols.keywords.clone(),
            "cpv" => pkg.cpv(),
            "cp" => pkg.name(false),
            "category" => pkg.key.category.clone(),
            "name" => pkg.pn.clone(),
            "version" => version.to_string(),
            "revision" => revision.to_string(),
            "fullversion" => pkg.pv.clone(),
            "slot" => pkg.slot.clone(),
            "repo" => repo.to_string(),
            _ => return None,
        })
    };
    let mut o = String::new();
    let mut rest = tpl;
    while let Some(i) = rest.find('$') {
        o.push_str(&rest[..i]);
        let tail = &rest[i + 1..];
        let (word, after) = if let Some(t) = tail.strip_prefix('$') {
            o.push('$');
            rest = t;
            continue;
        } else if let Some(t) = tail.strip_prefix('{') {
            match t.split_once('}') {
                Some((w, a)) => (w, a),
                None => ("", tail),
            }
        } else {
            let end = tail
                .find(|c: char| !(c.is_ascii_alphanumeric() || c == '_'))
                .unwrap_or(tail.len());
            (&tail[..end], &tail[end..])
        };
        match word
            .chars()
            .next()
            .filter(|c| c.is_ascii_alphabetic() || *c == '_')
            .and_then(|_| name(word))
        {
            Some(v) => {
                o.push_str(&v);
                rest = after;
            }
            None => {
                o.push('$');
                rest = tail;
            }
        }
    }
    o.push_str(rest);
    o
}

/// `4.10-r1` as `("4.10", "r1")`; the revision is empty when there is none.
fn split_revision(pv: &str) -> (&str, &str) {
    match pv.rsplit_once("-r") {
        Some((v, n)) if !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()) => {
            (v, &pv[v.len() + 1..])
        }
        _ => (pv, ""),
    }
}

/// Prints one package: a template row, a JSON line, or the `[I--] [  ] cpv:slot`
/// row (only `cpv` in the quiet form).
///
/// # Errors
/// The database or the output cannot be used.
pub(super) fn row(
    eq: &Eq,
    db: &ReadDb,
    pkg: &Pkg,
    tpl: Option<&str>,
    out: &mut dyn Write,
) -> Result<(), String> {
    let repo = db.field(&pkg.key, "repository")?;
    let cols = Cols {
        repo,
        ..Cols::installed()
    };
    row_with(eq, pkg, &cols, tpl, out)
}

/// Prints one package whose columns are already known.
///
/// # Errors
/// The output cannot be written.
pub(super) fn row_with(
    eq: &Eq,
    pkg: &Pkg,
    cols: &Cols,
    tpl: Option<&str>,
    out: &mut dyn Write,
) -> Result<(), String> {
    let line = if eq.common.output == Output::Json {
        json::object(&[
            ("location", json::string(&cols.location)),
            ("mask", json::string(&cols.mask)),
            ("cpv", json::string(&pkg.cpv())),
            ("slot", json::string(&pkg.slot)),
            ("repo", json::string(&cols.repo)),
        ])
    } else if let Some(t) = tpl {
        expand(t, pkg, &cols.repo, cols)
    } else if eq.quiet {
        pkg.cpv()
    } else {
        format!(
            "[{}] [{}] {}:{}",
            cols.location,
            cols.mask,
            pkg.cpv(),
            pkg.slot
        )
    };
    writeln!(out, "{line}").map_err(|e| e.to_string())
}

/// The heading text a query gets: a glob with a category names the category.
pub(super) fn query_title(q: &str) -> String {
    match q.split_once('/') {
        Some((cat, name)) if q.contains('*') && !q.starts_with(['<', '>', '=', '~', '!']) => {
            format!("{name} in {cat}")
        }
        _ => q.to_string(),
    }
}

/// Runs `equery list`.
pub fn run(eq: &Eq, argv: &[String], out: &mut dyn Write, err: &mut dyn Write) -> u8 {
    let p = match options(
        &Spec {
            module: "list",
            with_value: &["F", "format"],
            known: KNOWN,
            later: LATER,
            usage: USAGE,
        },
        argv,
        out,
        err,
    ) {
        Ok(p) => p,
        Err(rc) => return rc,
    };
    if p.pos.is_empty() {
        let _ = writeln!(err, "{USAGE}");
        return crate::EXIT_ERROR;
    }
    if let Some(set) = p.pos.iter().find(|a| a.starts_with('@')) {
        return fail(err, "list", &format!("{set}: sets are not implemented yet"));
    }
    let db = match ReadDb::open(eq.common) {
        Ok(d) => d,
        Err(e) => return fail(err, "list", &e),
    };
    match list(eq, &db, &p, out, err) {
        Ok(rc) => rc,
        Err(e) => fail(err, "list", &e),
    }
}

fn list(
    eq: &Eq,
    db: &ReadDb,
    p: &Parsed,
    out: &mut dyn Write,
    err: &mut dyn Write,
) -> Result<u8, String> {
    let dups = p.has(&["d", "duplicates"]);
    let missing = p.has(&["b", "binpkgs-missing"]);
    let tpl = template(p);
    if !dups
        && !missing
        && p.has(&[
            "p",
            "portage-tree",
            "o",
            "overlay-tree",
            "I",
            "exclude-installed",
            "m",
            "mask-reason",
        ])
    {
        return super::list_tree::list(eq, db, p, out, err);
    }
    for (i, q) in p.pos.iter().enumerate() {
        if i > 0 && eq.verbose() {
            writeln!(out).map_err(|e| e.to_string())?;
        }
        heading(eq, out, &format!("{} ...", query_title(q)));
        let mut pkgs = query::select(db, q, p.has(&["f", "full-regex"]))?;
        if dups {
            let cp = |x: &Pkg| x.name(false);
            let keep: Vec<bool> = pkgs
                .iter()
                .map(|x| pkgs.iter().filter(|y| cp(y) == cp(x)).count() > 1)
                .collect();
            let mut k = keep.into_iter();
            pkgs.retain(|_| k.next().unwrap_or(false));
        }
        if pkgs.is_empty() {
            if !eq.quiet {
                let _ = writeln!(err, "!!! No installed packages matching '{q}'");
            }
            return Ok(1);
        }
        if missing {
            let bins = binpkgs::read(&binpkgs::pkgdir(eq.common, None)?)?;
            pkgs = without_binpkg(pkgs, &bins);
        }
        for pkg in &pkgs {
            row(eq, db, pkg, tpl, out)?;
        }
    }
    Ok(0)
}

/// The installed packages whose cpv has no binary package. Runs after the
/// query matched, so an empty result is a successful query with no rows.
// Portage: gentoolkit/equery/list_.py, get_binpkgs_missing
fn without_binpkg(installed: Vec<Pkg>, bins: &[Bin]) -> Vec<Pkg> {
    installed
        .into_iter()
        .filter(|pkg| !bins.iter().any(|b| b.cpv() == pkg.cpv()))
        .collect()
}

#[cfg(test)]
mod tests {
    use portage_vdb::EntryKey;

    use super::*;

    fn pkg() -> Pkg {
        Pkg {
            key: EntryKey::new("sys-apps", "sed-4.10-r1"),
            pn: "sed".into(),
            pv: "4.10-r1".into(),
            slot: "0/1".into(),
        }
    }

    #[test]
    fn template_fills_known_names_and_keeps_the_rest() {
        let t = "$location|$mask|$cp|${name}x|$revision|$fullversion|$slot|$repo|$zz|$$|$";
        assert_eq!(
            expand(t, &pkg(), "gentoo", &Cols::installed()),
            "I--|  |sys-apps/sed|sedx|r1|4.10-r1|0/1|gentoo|$zz|$|$"
        );
        assert_eq!(
            expand("$nameX $keywords.", &pkg(), "g", &Cols::installed()),
            "$nameX ."
        );
    }

    #[test]
    fn revision_splits_only_on_a_real_revision() {
        assert_eq!(split_revision("4.10-r1"), ("4.10", "r1"));
        assert_eq!(split_revision("4.10"), ("4.10", ""));
        assert_eq!(split_revision("1.0_rc1"), ("1.0_rc1", ""));
    }

    #[test]
    fn a_glob_with_a_category_names_the_category() {
        assert_eq!(query_title("sys-apps/s*"), "s* in sys-apps");
        assert_eq!(query_title("sed"), "sed");
    }
}
