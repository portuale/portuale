//! `euse`: describe USE flags and show where they are set. The forms that
//! edit `make.conf` or `package.use` are refused: this tool never writes.

use std::collections::BTreeSet;
use std::io::Write;

use super::args;
use super::useflags::{LocalDesc, PkgRef, Settings, global_descs, iuse_flags, local_descs, repos};
use crate::common::{Common, Output};
use crate::ctx::ReadDb;
use crate::json;
use crate::tree::Tree;

const USAGE: &str = "usage: euse [-g|-l] -i|-I|-a [flag...]  : describe USE flags (-i), with the installed packages that use them (-I), or show the active ones (-a)";
const KNOWN: &[&str] = &[
    "h",
    "help",
    "V",
    "version",
    "v",
    "i",
    "info",
    "I",
    "info-installed",
    "a",
    "active",
    "g",
    "global",
    "l",
    "local",
    "E",
    "enable",
    "D",
    "disable",
    "R",
    "remove",
    "P",
    "prune",
    "p",
    "package",
];
const WRITING: &[&str] = &[
    "E", "enable", "D", "disable", "R", "remove", "P", "prune", "p", "package",
];
const STARS: &str = "************************************************************";

/// Runs `euse`; 0 when something was shown, 1 when nothing matched.
pub fn run(c: &Common, argv: &[String], out: &mut dyn Write, err: &mut dyn Write) -> u8 {
    let p = match args::parse(argv, &[]) {
        Ok(p) => p,
        Err(e) => return fail(err, &e),
    };
    if p.has(&["h", "help"]) || p.opts.is_empty() && p.pos.is_empty() {
        let _ = writeln!(out, "{USAGE}");
        return 0;
    }
    if p.has(&["V", "version"]) {
        let _ = writeln!(out, "euse (sestante)");
        return 0;
    }
    if p.has(WRITING) {
        return fail(
            err,
            "this tool does not edit make.conf or package.use; edit them by hand",
        );
    }
    if let Some(bad) = p.unknown(KNOWN) {
        return fail(err, &format!("{bad} is not an option of euse"));
    }
    // The last mode given wins.
    let mode = p.opts.iter().rev().find_map(|(n, _)| match n.as_str() {
        "i" | "info" => Some('i'),
        "I" | "info-installed" => Some('I'),
        "a" | "active" => Some('a'),
        _ => None,
    });
    let Some(mode) = mode else {
        return fail(err, "give -i, -I or -a");
    };
    let (global, local) = match (p.has(&["g", "global"]), p.has(&["l", "local"])) {
        (true, false) => (true, false),
        (false, true) => (false, true),
        _ => (true, true),
    };
    let world = World::load(c);
    let r = match mode {
        'a' => active(&world, &p.pos, c.output, out),
        _ => {
            let db = if mode == 'I' {
                ReadDb::open(c).ok()
            } else {
                None
            };
            let form = Form {
                wanted: &p.pos,
                global,
                local,
                db: db.as_ref(),
                json: c.output == Output::Json,
            };
            describe(&world, &form, out)
        }
    };
    match r {
        Ok(true) => 0,
        Ok(false) => 1,
        Err(e) => fail(err, &e),
    }
}

fn fail(err: &mut dyn Write, msg: &str) -> u8 {
    let _ = writeln!(err, "euse: {msg}");
    crate::EXIT_ERROR
}

/// Everything the forms read.
struct World {
    tree: Tree,
    descs: std::collections::BTreeMap<String, String>,
    locals: Vec<LocalDesc>,
    settings: Settings,
}

impl World {
    fn load(c: &Common) -> World {
        let rs = repos(&c.root);
        let tree = Tree::open(&c.root).unwrap_or_else(|_| Tree::of(Vec::new()));
        let cps: BTreeSet<String> = tree.ebuilds().iter().map(|e| e.cp()).collect();
        World {
            descs: global_descs(&rs),
            locals: local_descs(&rs, &cps),
            settings: Settings::load(&c.root),
            tree,
        }
    }
}

/// Whether `flag` is wanted by `wanted` (everything when empty).
fn wanted_flag(wanted: &[String], flag: &str) -> bool {
    wanted.is_empty() || wanted.iter().any(|w| w == flag)
}

/// What a `-i` / `-I` run was asked for.
struct Form<'a> {
    wanted: &'a [String],
    global: bool,
    local: bool,
    /// The installed database, for `-I`.
    db: Option<&'a ReadDb>,
    json: bool,
}

/// The `-i` and `-I` forms: global block, then local block.
fn describe(w: &World, f: &Form, out: &mut dyn Write) -> Result<bool, String> {
    let (wanted, global, local, db, json) = (f.wanted, f.global, f.local, f.db, f.json);
    let search = if wanted.is_empty() {
        "*".to_string()
    } else {
        wanted.join(" ")
    };
    let mut any = false;
    let mut first = true;
    for scope in ["global", "local"] {
        if (scope == "global" && !global) || (scope == "local" && !local) {
            continue;
        }
        if !json {
            if !first {
                let _ = writeln!(out);
            }
            let _ = writeln!(out, "{scope} use flags (searching: {search})");
            let _ = writeln!(out, "{STARS}");
        }
        first = false;
        let found = if scope == "global" {
            global_block(w, wanted, db, json, out)?
        } else {
            local_block(w, wanted, db, json, out)?
        };
        if !found && !json {
            let _ = writeln!(out, "no matching entries found");
        }
        any |= found;
    }
    Ok(any)
}

/// The installed packages whose recorded `IUSE` has `flag`, as `cpv`, sorted.
fn installed_with(db: &ReadDb, flag: &str) -> Result<Vec<String>, String> {
    let mut v = Vec::new();
    for k in db.entries()? {
        let iuse = db.field(&k, "IUSE").unwrap_or_default();
        if iuse_flags(&iuse).iter().any(|(f, _)| f == flag) {
            v.push(format!("{}/{}", k.category, k.pf));
        }
    }
    v.sort();
    Ok(v)
}

fn global_block(
    w: &World,
    wanted: &[String],
    db: Option<&ReadDb>,
    json: bool,
    out: &mut dyn Write,
) -> Result<bool, String> {
    let mut found = false;
    for (flag, desc) in &w.descs {
        if !wanted_flag(wanted, flag) {
            continue;
        }
        found = true;
        let st = w.settings.status(flag);
        if json {
            let line = json::object(&[
                ("scope", json::string("global")),
                ("flag", json::string(flag)),
                ("status", json::string(&st.render())),
                ("description", json::string(desc)),
            ]);
            let _ = writeln!(out, "{line}");
        } else {
            let _ = writeln!(out, "{} {flag} - {desc}", st.render());
        }
        if let Some(db) = db {
            let pk = installed_with(db, flag)?;
            if !json {
                let _ = writeln!(out, "\nInstalled packages matching this USE flag: ");
                if pk.is_empty() {
                    let _ = writeln!(out, "none");
                } else {
                    for p in pk {
                        let _ = writeln!(out, "{p}");
                    }
                }
            }
        }
    }
    Ok(found)
}

fn local_block(
    w: &World,
    wanted: &[String],
    db: Option<&ReadDb>,
    json: bool,
    out: &mut dyn Write,
) -> Result<bool, String> {
    let ebuilds = w.tree.ebuilds();
    let mut found = false;
    // The flag-major order of the original: by wanted flag, then package.
    let mut flags: Vec<String> = if wanted.is_empty() {
        let s: BTreeSet<_> = w.locals.iter().map(|l| l.flag.clone()).collect();
        s.into_iter().collect()
    } else {
        wanted.to_vec()
    };
    flags.dedup();
    for flag in &flags {
        let st = w.settings.status(flag);
        for l in w.locals.iter().filter(|l| &l.flag == flag) {
            let versions: Vec<_> = ebuilds.iter().filter(|e| e.cp() == l.cp).collect();
            if let Some(db) = db {
                // With -I only packages that are installed count.
                let mut installed = false;
                for k in db.entries()? {
                    installed |= format!("{}/{}", k.category, strip_version(&k.pf)) == l.cp;
                }
                if !installed {
                    continue;
                }
                found = true;
                if !json {
                    let _ = writeln!(out, "{} {flag} ({}):\n{}\n", st.render(), l.cp, l.desc);
                }
                continue;
            }
            found = true;
            let (cat, pn) = l.cp.split_once('/').unwrap_or(("", &l.cp));
            let mut rows = Vec::new();
            let mut active = st.active();
            let _ = &mut active;
            for e in &versions {
                let md = e.metadata();
                let slot = md.get("SLOT").cloned().unwrap_or_default();
                let default = iuse_flags(md.get("IUSE").map_or("", String::as_str))
                    .into_iter()
                    .find(|(f, _)| f == flag)
                    .map(|(_, d)| d);
                let pkg = PkgRef {
                    cat,
                    pn,
                    pv: &e.pv,
                    slot: &slot,
                    repo: &e.repo,
                    iuse: md.get("IUSE").map_or("", String::as_str),
                    keywords: md.get("KEYWORDS").map_or("", String::as_str),
                };
                let pu = w.settings.package_use(flag, pkg);
                rows.push((e.pv.clone(), e.repo.clone(), slot, default, pu));
            }
            if json {
                let vs: Vec<String> = rows
                    .iter()
                    .map(|(pv, repo, slot, d, pu)| {
                        json::object(&[
                            ("version", json::string(pv)),
                            ("repo", json::string(repo)),
                            ("slot", json::string(slot)),
                            ("in_iuse", d.is_some().to_string()),
                            ("package_use", opt_bool(*pu)),
                        ])
                    })
                    .collect();
                let line = json::object(&[
                    ("scope", json::string("local")),
                    ("flag", json::string(flag)),
                    ("status", json::string(&st.render())),
                    ("package", json::string(&l.cp)),
                    ("description", json::string(&l.desc)),
                    ("versions", json::array(&vs)),
                ]);
                let _ = writeln!(out, "{line}");
                continue;
            }
            let _ = writeln!(out, "{} {flag}", st.render());
            for line in wrap(&format!("{}: {}", l.cp, l.desc), 70) {
                let _ = writeln!(out, "    {line}");
            }
            for (pv, repo, slot, d, pu) in &rows {
                let slot = if slot.is_empty() || slot == "0" {
                    String::new()
                } else {
                    format!("({slot}) ")
                };
                match d {
                    // Not in this version's IUSE: no state to show.
                    None if pu.is_none() => {
                        let _ = writeln!(out, "              {slot}{pv} [{repo}]");
                    }
                    _ => {
                        let (sign, p, b) = local_state(st.active(), *pu, d.flatten());
                        let _ = writeln!(out, "        [{sign}{p}{b}] {slot}{pv} [{repo}]");
                    }
                }
            }
            let _ = writeln!(out);
        }
    }
    Ok(found)
}

/// The `[A P B]` characters of one version: the result (starting from the
/// global setting), what `package.use` says, what the ebuild's IUSE default says.
fn local_state(global: bool, pu: Option<bool>, default: Option<bool>) -> (char, char, char) {
    let col = |v: Option<bool>, c: char| match v {
        Some(true) => c,
        Some(false) => c.to_ascii_lowercase(),
        None => ' ',
    };
    let mut sign = if global { '+' } else { '-' };
    for v in [pu, default] {
        match v {
            Some(true) => sign = '+',
            Some(false) => {
                sign = '-';
                break;
            }
            None => {}
        }
    }
    (sign, col(pu, 'P'), col(default, 'B'))
}

fn opt_bool(v: Option<bool>) -> String {
    v.map_or("null".to_string(), |b| b.to_string())
}

/// `name` of `name-1.2-r1`.
fn strip_version(pf: &str) -> String {
    super::atom_split::split_pnv(pf).map_or(pf.to_string(), |(n, _, _)| n.to_string())
}

/// Breaks `s` at spaces into lines of at most `width` characters.
fn wrap(s: &str, width: usize) -> Vec<String> {
    let mut lines = Vec::new();
    let mut cur = String::new();
    for word in s.split_whitespace() {
        if !cur.is_empty() && cur.len() + 1 + word.len() > width {
            lines.push(std::mem::take(&mut cur));
        }
        if !cur.is_empty() {
            cur.push(' ');
        }
        cur.push_str(word);
    }
    if !cur.is_empty() {
        lines.push(cur);
    }
    lines
}

/// The `-a` form: the flags that are on, or the given ones, with their origin.
fn active(
    w: &World,
    wanted: &[String],
    output: Output,
    out: &mut dyn Write,
) -> Result<bool, String> {
    let mut names = w.settings.known_flags();
    names.extend(wanted.iter().cloned());
    let mut any = false;
    for flag in names {
        let st = w.settings.status(&flag);
        let show = st.active() && wanted_flag(wanted, &flag);
        if !show {
            continue;
        }
        any = true;
        if output == Output::Json {
            let line = json::object(&[
                ("flag", json::string(&flag)),
                ("active", st.active().to_string()),
                ("status", json::string(&st.render())),
            ]);
            let _ = writeln!(out, "{line}");
        } else {
            let _ = writeln!(out, "{flag:<19} {}", st.render());
        }
    }
    Ok(any)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn local_state_starts_from_the_global_setting() {
        assert_eq!(local_state(true, None, None), ('+', ' ', ' '));
        assert_eq!(local_state(true, None, Some(false)), ('-', ' ', 'b'));
        assert_eq!(local_state(false, Some(true), Some(true)), ('+', 'P', 'B'));
        assert_eq!(local_state(true, Some(false), Some(true)), ('-', 'p', 'B'));
    }

    #[test]
    fn wrap_breaks_at_spaces() {
        assert_eq!(wrap("aa bb cc", 5), vec!["aa bb", "cc"]);
    }

    #[test]
    fn wanted_empty_means_all() {
        assert!(wanted_flag(&[], "x"));
        assert!(!wanted_flag(&["y".to_string()], "x"));
    }
}
