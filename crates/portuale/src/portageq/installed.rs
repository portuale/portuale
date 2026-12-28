//! The installed-package queries: `match`, `mass_best_version`,
//! `expand_virtual`, `metadata`, `contents`, `owners` and
//! `list_preserved_libs`.
//!
//! They read the installed database through `portage_vdb`, so files,
//! sqlite and redb roots answer alike. Under a running `mrg` a redb
//! database answers over the parent socket (`PORTUALE_VDB_IPC`).

use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::path::Path;

use portage_vdb::{EntryKey, InstalledDb};

use super::{EX_INTERNAL, Lookup};

/// Open the installed database of `eroot`: registers a sqlite or redb file
/// when the environment names one, or an `IpcDb` over the parent socket
/// when `mrg` holds the redb file. Exit code 4 when it cannot be read;
/// an old server (one that predates the `v2` tag) keeps its exit 4 and
/// its message, never a hang.
pub(super) fn open_for_query(eroot: &str) -> Result<(), u8> {
    match super::setup_backend(Path::new(eroot)) {
        Ok(Lookup::Local) => Ok(()),
        Ok(Lookup::Parent(socket)) => {
            // `setup_backend` registered the `IpcDb`; a probe tells an
            // old server from a live one before the command runs.
            let db = crate::vdb_ipc::IpcDb::new(socket, Path::new(eroot));
            match db.generation() {
                Ok(_) => Ok(()),
                Err(e) => {
                    eprintln!("portageq: {e}");
                    Err(EX_INTERNAL)
                }
            }
        }
        Err(e) => {
            eprintln!("portageq: {e}");
            Err(EX_INTERNAL)
        }
    }
}

fn wrong_count(want: usize, got: usize) -> u8 {
    println!("ERROR: expected {want} parameters, got {got}!");
    2
}

pub(super) fn match_cmd(args: &[String]) -> u8 {
    if args.len() != 2 {
        return wrong_count(2, args.len());
    }
    if let Err(code) = open_for_query(&args[0]) {
        return code;
    }
    let root = Path::new(&args[0]);
    let raw = if args[1].is_empty() { "*/*" } else { &args[1] };
    let atom = match match_atom(root, raw) {
        Ok(atom) => atom,
        Err(code) => return code,
    };
    // Portage's `dbapi._iter_match_use` half: the entry's own recorded `USE`,
    // with the profile's `IUSE_EFFECTIVE` as the implicit fallback.
    let use_deps = portage_dep::parse_match_atom(&atom)
        .and_then(|a| a.use_deps)
        .unwrap_or_default();
    let implicit = std::cell::OnceCell::new();
    let implicit_iuse = || {
        implicit.get_or_init(|| {
            crate::pretend::load_repos_and_config(&portage_repo::config_root_from_env(), root)
                .map(|(_, config)| config.iuse_effective)
                .unwrap_or_default()
        })
    };
    match portage_repo::installed_matches(root, &atom) {
        Some(list) => {
            for cpv in list {
                if !use_deps.is_empty() && !cpv_admits_use(root, &cpv, &use_deps, implicit_iuse()) {
                    continue;
                }
                println!("{cpv}");
            }
            0
        }
        None => {
            eprintln!("ERROR: Invalid atom: '{raw}'");
            2
        }
    }
}

/// The atom `match` queries: wildcard atoms pass as given; anything else
/// goes through `dep_expand` over the installed categories.
fn match_atom(root: &Path, raw: &str) -> Result<String, u8> {
    if super::parses_as_match_atom(raw) {
        return Ok(raw.to_string());
    }
    match super::dep_expand_with(raw, |pn| Ok(super::installed_categories_of(root, pn))) {
        Ok(atom) => Ok(atom),
        Err(super::ExpandError::Invalid) => {
            eprintln!("ERROR: Invalid atom: '{raw}'");
            Err(2)
        }
        Err(super::ExpandError::Ambiguous(list)) => {
            eprintln!("ERROR: ambiguous package name '{raw}': {}", list.join(" "));
            Err(1)
        }
        Err(super::ExpandError::Internal(e)) => {
            eprintln!("portageq: {e}");
            Err(EX_INTERNAL)
        }
    }
}

/// Whether the installed `cat/pkg-version` satisfies `use_deps`; an
/// unparsable `cpv` admits nothing (there is no entry to read).
fn cpv_admits_use(
    root: &Path,
    cpv: &str,
    use_deps: &[portage_dep::UseDep],
    implicit_iuse: &HashSet<String>,
) -> bool {
    cpv.split_once('/')
        .and_then(|(cat, pf)| {
            portage_repo::split_pf(pf).map(|(package, version)| {
                portage_repo::installed_entry_satisfies_use(
                    root,
                    cat,
                    &package,
                    &version,
                    use_deps,
                    implicit_iuse,
                )
            })
        })
        .unwrap_or(false)
}

pub(super) fn mass_best_version(args: &[String]) -> u8 {
    if args.len() < 2 {
        println!("ERROR: insufficient parameters!");
        return 2;
    }
    if let Err(code) = open_for_query(&args[0]) {
        return code;
    }
    for pack in &args[1..] {
        let best = portage_repo::installed_matches(Path::new(&args[0]), pack)
            .and_then(|l| l.into_iter().last())
            .unwrap_or_default();
        println!("{pack}:{best}");
    }
    0
}

/// One element of a dependency string.
enum Dep {
    Atom(String),
    AnyOf(Vec<Dep>),
    All(Vec<Dep>),
}

/// Parse reduced dependency tokens: atoms, `( ... )` and `|| ( ... )`.
fn parse_deps(tokens: &[String], pos: &mut usize) -> Vec<Dep> {
    let mut out = Vec::new();
    while let Some(t) = tokens.get(*pos) {
        *pos += 1;
        match t.as_str() {
            ")" => break,
            "(" => out.push(Dep::All(parse_deps(tokens, pos))),
            "||" => {
                *pos += 1; // the "("
                out.push(Dep::AnyOf(parse_deps(tokens, pos)));
            }
            atom => out.push(Dep::Atom(atom.to_string())),
        }
    }
    out
}

/// Whether every non-blocker atom of `d` has an installed match.
fn satisfied(root: &Path, d: &Dep) -> bool {
    match d {
        Dep::Atom(a) => {
            a.starts_with('!')
                || portage_repo::installed_matches(root, a).is_some_and(|l| !l.is_empty())
        }
        Dep::All(v) => v.iter().all(|d| satisfied(root, d)),
        Dep::AnyOf(v) => v.iter().any(|d| satisfied(root, d)),
    }
}

/// Collect the atoms `deps` selects: all of a group, and of a `||` the
/// first satisfied branch (else the first).
fn pick(root: &Path, deps: &[Dep], out: &mut Vec<String>) {
    for d in deps {
        match d {
            Dep::Atom(a) => out.push(a.clone()),
            Dep::All(v) => pick(root, v, out),
            Dep::AnyOf(v) => {
                let branch = v.iter().find(|b| satisfied(root, b)).or_else(|| v.first());
                if let Some(b) = branch {
                    pick(root, std::slice::from_ref(b), out);
                }
            }
        }
    }
}

/// Expand one virtual atom through its installed `RDEPEND`, recursively.
/// An unsatisfied or non-virtual atom is yielded as is.
fn expand(root: &Path, atom: &str, seen: &mut HashSet<String>, out: &mut BTreeSet<String>) {
    let parsed = portage_dep::parse_atom(atom);
    let is_virtual = parsed
        .as_ref()
        .is_some_and(|a| a.category == "virtual" && a.blocker == portage_dep::Blocker::None);
    if !is_virtual {
        out.insert(atom.to_string());
        return;
    }
    let Some(cpv) = portage_repo::installed_matches(root, atom).and_then(|l| l.into_iter().last())
    else {
        out.insert(atom.to_string());
        return;
    };
    if !cpv.starts_with("virtual/") {
        out.insert(atom.to_string());
        return;
    }
    if !seen.insert(cpv.clone()) {
        return;
    }
    let db = portage_vdb::for_root(root);
    let (category, pf) = cpv.split_once('/').unwrap_or_default();
    let key = EntryKey::new(category, pf);
    let aux = |f: &str| db.aux_get(&key, f).ok().flatten().unwrap_or_default();
    let (rdepend, use_str) = (aux("RDEPEND"), aux("USE"));
    let uses: HashSet<String> = use_str.split_whitespace().map(String::from).collect();
    let tokens: Vec<String> = rdepend.split_whitespace().map(String::from).collect();
    let Ok(reduced) = portage_use_reduce::use_reduce_structured(
        &tokens,
        &uses,
        portage_use_reduce::MatchMode::Normal,
    ) else {
        out.insert(atom.to_string());
        return;
    };
    let mut atoms = Vec::new();
    pick(root, &parse_deps(&reduced, &mut 0), &mut atoms);
    for a in atoms {
        expand(root, &a, seen, out);
    }
}

pub(super) fn expand_virtual(args: &[String]) -> u8 {
    if args.len() != 2 {
        eprintln!("ERROR: expected 2 parameters, got {}!", args.len());
        return 2;
    }
    if portage_dep::parse_atom(&args[1]).is_none() {
        eprintln!("ERROR: Invalid atom: '{}'", args[1]);
        return 2;
    }
    if let Err(code) = open_for_query(&args[0]) {
        return code;
    }
    let mut out = BTreeSet::new();
    expand(Path::new(&args[0]), &args[1], &mut HashSet::new(), &mut out);
    for a in out.into_iter().filter(|a| !a.starts_with('!')) {
        println!("{a}");
    }
    0
}

/// `cat/pf` of a `metadata`/`contents` spec: the `::repo` and `:slot`
/// suffixes removed.
fn strip_suffixes(spec: &str) -> &str {
    spec.split(':').next().unwrap_or(spec)
}

pub(super) fn metadata(args: &[String]) -> u8 {
    if args.len() < 4 {
        eprintln!("ERROR: insufficient parameters!");
        return 2;
    }
    let (eroot, pkgtype, spec) = (&args[0], args[1].as_str(), strip_suffixes(&args[2]));
    let keys = &args[3..];
    let not_found = || {
        eprintln!("Package not found: '{spec}'");
        1
    };
    let Some((category, pf)) = spec.split_once('/') else {
        return not_found();
    };
    let Some((pn, version)) = portage_repo::split_pf(pf) else {
        return not_found();
    };
    let values: Option<Vec<String>> = match pkgtype {
        "installed" => {
            if let Err(code) = open_for_query(eroot) {
                return code;
            }
            installed_values(Path::new(eroot), category, pf, keys)
        }
        "ebuild" => {
            let config_root = portage_repo::config_root_from_env();
            let Ok(repos) = portage_repo::find_repos_quiet(&config_root) else {
                return not_found();
            };
            portage_repo::list_candidates(&repos, category, &pn)
                .ok()
                .and_then(|c| {
                    c.iter().find(|c| c.version == version).and_then(|c| {
                        portage_repo::repo_aux_metadata(&c.repo_location, category, pf).ok()
                    })
                })
                .map(|m| {
                    keys.iter()
                        .map(|k| m.get(k).cloned().unwrap_or_default())
                        .collect()
                })
        }
        "binary" => {
            let config_root = portage_repo::config_root_from_env();
            let root = portage_repo::root_from_env();
            let Ok(config) = crate::pretend::load_config_quiet(&config_root, &root) else {
                return not_found();
            };
            let index = portage_repo::build_local_binpkg_index(&config);
            portage_repo::read_binary_metadata_instance(
                &index,
                category,
                &pn,
                &version,
                portage_repo::BinaryBuild::default(),
            )
            .map(|m| {
                keys.iter()
                    .map(|k| m.get(k).cloned().unwrap_or_default())
                    .collect()
            })
        }
        other => {
            eprintln!("Unrecognized package type: '{other}'");
            return 1;
        }
    };
    match values {
        Some(vs) => {
            for v in vs {
                println!("{v}");
            }
            0
        }
        None => not_found(),
    }
}

/// Whether a metadata key keeps its newlines (Portage `_aux_multi_line_re`).
fn keeps_newlines(key: &str) -> bool {
    key == "CONTENTS" || key.starts_with("NEEDED.")
}

/// One metadata value with Portage's whitespace collapsing.
fn aux_field_text(key: &str, raw: &str) -> String {
    if keeps_newlines(key) {
        raw.to_string()
    } else {
        raw.split_whitespace().collect::<Vec<_>>().join(" ")
    }
}

/// Metadata values of one installed entry: the 23 snapshot fields through
/// `aux_get`, any other named file read directly, and the rest looked up in
/// `environment.bz2` (Portage `vartree._aux_get` / `_aux_env_search`).
fn installed_values(root: &Path, category: &str, pf: &str, keys: &[String]) -> Option<Vec<String>> {
    let db = portage_vdb::for_root(root);
    let key = EntryKey::new(category, pf);
    if !db.has_entry(&key).unwrap_or(false) {
        return None;
    }
    let mut env: Option<Option<String>> = None;
    Some(
        keys.iter()
            .map(|k| {
                if portage_vdb::in_metadata_file(k) {
                    return db.aux_get(&key, k).ok().flatten().unwrap_or_default();
                }
                if let Some(bytes) = db.read_file(&key, k).ok().flatten() {
                    return aux_field_text(k, &String::from_utf8_lossy(&bytes));
                }
                if k.starts_with("NEEDED.") {
                    return String::new();
                }
                let text = env.get_or_insert_with(|| {
                    db.read_file(&key, "environment.bz2")
                        .ok()
                        .flatten()
                        .and_then(|b| crate::ebuild_merge::decode_saved_environment(&b))
                        .map(|b| String::from_utf8_lossy(&b).into_owned())
                });
                let raw = text
                    .as_deref()
                    .and_then(|t| env_search(t, k))
                    .unwrap_or_default();
                aux_field_text(k, &raw)
            })
            .collect(),
    )
}

/// Search a decompressed `environment.bz2` for one variable, as Portage's
/// `vartree._aux_env_search` does on a `declare`/`export` assignment line.
fn env_search(text: &str, var: &str) -> Option<String> {
    let mut lines = text.lines();
    while let Some(line) = lines.next() {
        let Some((key, quote, rest)) = env_assignment(line) else {
            continue;
        };
        let mut value = rest.to_string();
        if let Some(q) = quote {
            if !have_end_quote(q, &value) {
                for next in lines.by_ref() {
                    value.push('\n');
                    value.push_str(next);
                    if have_end_quote(q, next) {
                        break;
                    }
                }
            }
            let trimmed = value.trim_end();
            value = trimmed.strip_suffix(q).unwrap_or(trimmed).to_string();
        } else {
            value = value.trim_end().to_string();
        }
        if key == var {
            return Some(value);
        }
    }
    None
}

/// One line of a saved environment as `(name, opening quote, value)`.
fn env_assignment(line: &str) -> Option<(&str, Option<char>, &str)> {
    let mut s = line;
    if let Some(after) = line.strip_prefix("declare")
        && after.starts_with(char::is_whitespace)
    {
        let trimmed = after.trim_start();
        if let Some(flag) = trimmed.strip_prefix('-') {
            let end = flag.find(char::is_whitespace)?;
            s = flag[end..].trim_start();
        } else {
            s = trimmed;
        }
    } else if let Some(after) = line.strip_prefix("export")
        && after.starts_with(char::is_whitespace)
    {
        s = after.trim_start();
    }
    let eq = s.find('=')?;
    let name = &s[..eq];
    if name.is_empty() || name.contains(char::is_whitespace) {
        return None;
    }
    let value = &s[eq + 1..];
    match value.chars().next() {
        Some(q @ ('"' | '\'')) => Some((name, Some(q), &value[1..])),
        _ => Some((name, None, value)),
    }
}

/// Whether `line` ends the quoted value opened with `quote`.
fn have_end_quote(quote: char, line: &str) -> bool {
    let trimmed = line.trim_end();
    if !trimmed.ends_with(quote) {
        return false;
    }
    !(quote == '"' && trimmed[..trimmed.len() - 1].ends_with('\\'))
}

/// The eroot without a trailing slash, to prefix install-relative paths.
fn eroot_prefix(eroot: &str) -> &str {
    eroot.trim_end_matches('/')
}

pub(super) fn contents(args: &[String]) -> u8 {
    if args.len() != 2 {
        return wrong_count(2, args.len());
    }
    if let Err(code) = open_for_query(&args[0]) {
        return code;
    }
    let spec = &args[1];
    let key = spec.split_once('/').map(|(c, pf)| EntryKey::new(c, pf));
    let db = portage_vdb::for_root(Path::new(&args[0]));
    let text = key
        .as_ref()
        .and_then(|k| db.read_file(k, "CONTENTS").ok().flatten());
    let Some(bytes) = text.filter(|_| key.is_some_and(|k| db.has_entry(&k).unwrap_or(false)))
    else {
        eprintln!("Package not found: '{spec}'");
        return 1;
    };
    let text = String::from_utf8_lossy(&bytes);
    let prefix = eroot_prefix(&args[0]);
    let mut files: Vec<String> = portage_vdb::paths(&text)
        .map(|(_, p)| format!("{prefix}{p}"))
        .collect();
    files.sort();
    for f in files {
        println!("{f}");
    }
    0
}

pub(super) fn owners(args: &[String]) -> u8 {
    if args.len() < 2 {
        eprintln!("ERROR: insufficient parameters!");
        return 2;
    }
    let eroot = &args[0];
    let prefix = eroot_prefix(eroot);
    let cwd = std::env::current_dir().ok();
    // (install-relative path, as given) for absolute queries; names apart.
    let mut abs: Vec<String> = Vec::new();
    let mut names: Vec<String> = Vec::new();
    for arg in &args[1..] {
        let mut f = crate::info_files::normalize_path(arg);
        let is_basename = !f.contains('/');
        if !is_basename && !f.starts_with('/') {
            let Some(cwd) = &cwd else {
                eprintln!("ERROR: cwd does not exist!");
                return 2;
            };
            f = crate::info_files::normalize_path(&format!("{}/{f}", cwd.display()));
        }
        if !is_basename && !f.starts_with(eroot.as_str()) {
            eprintln!("ERROR: file paths must begin with <eroot>!");
            return 2;
        }
        if is_basename {
            names.push(f);
        } else {
            abs.push(f);
        }
    }
    if let Err(code) = open_for_query(eroot) {
        return code;
    }
    let db = portage_vdb::for_root(Path::new(eroot));
    // package -> claimed absolute paths
    let mut found: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    let mut orphan_abs: BTreeSet<String> = abs.iter().cloned().collect();
    let mut orphan_names: BTreeSet<String> = names.iter().cloned().collect();
    for f in &abs {
        let rel = f.strip_prefix(prefix).unwrap_or(f);
        let spelled = portage_vdb::spellings(rel, Path::new(eroot));
        let wanted: Vec<&[u8]> = spelled.iter().map(|s| s.as_bytes()).collect();
        for (path, key) in db.owners(&wanted).unwrap_or_default() {
            let full = format!("{prefix}{}", String::from_utf8_lossy(&path));
            found
                .entry(format!("{}/{}", key.category, key.pf))
                .or_default()
                .insert(full);
            orphan_abs.remove(f);
        }
    }
    if !names.is_empty() {
        for (key, bytes) in db.read_file_all("CONTENTS").unwrap_or_default() {
            let Some(bytes) = bytes else { continue };
            let text = String::from_utf8_lossy(&bytes);
            for (_, path) in portage_vdb::paths(&text) {
                let base = path.rsplit('/').next().unwrap_or(path);
                if names.iter().any(|n| n == base) {
                    found
                        .entry(format!("{}/{}", key.category, key.pf))
                        .or_default()
                        .insert(format!("{prefix}{path}"));
                    orphan_names.remove(base);
                }
            }
        }
    }
    for (cpv, files) in &found {
        println!("{cpv}");
        for f in files {
            println!("\t{f}");
        }
    }
    if !orphan_abs.is_empty() || !orphan_names.is_empty() {
        let mut orphans: Vec<&String> = orphan_abs.iter().chain(orphan_names.iter()).collect();
        orphans.sort();
        eprintln!("None of the installed packages claim these files:");
        for o in orphans {
            eprintln!("\t{o}");
        }
    }
    u8::from(found.is_empty())
}

pub(super) fn list_preserved_libs(args: &[String]) -> u8 {
    if args.len() != 1 {
        println!("ERROR: wrong number of arguments");
        return 2;
    }
    if let Err(code) = open_for_query(&args[0]) {
        return code;
    }
    let libs = portage_vdb::for_root(Path::new(&args[0]))
        .preserved_libs()
        .unwrap_or_default();
    let mut entries: Vec<_> = libs.entries.values().collect();
    entries.sort_by(|a, b| a.cpv.cmp(&b.cpv));
    let mut any = false;
    for entry in entries {
        any |= !entry.paths.is_empty();
        let mut line = entry.cpv.clone();
        for p in &entry.paths {
            line.push(' ');
            line.push_str(p);
        }
        println!("{line}");
    }
    u8::from(!any)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn env_search_reads_declare_export_and_quoted_values() {
        let text = "declare -x CATEGORY=\"dev-libs\"\n\
                    export PF='a-1'\n\
                    declare -- MYVAR=$'line one\\nline two'\n\
                    declare -x MULTI=\"first\nsecond\"\n";
        assert_eq!(env_search(text, "CATEGORY").as_deref(), Some("dev-libs"));
        assert_eq!(env_search(text, "PF").as_deref(), Some("a-1"));
        assert_eq!(
            env_search(text, "MYVAR").as_deref(),
            Some("$'line one\\nline two'")
        );
        assert_eq!(env_search(text, "MULTI").as_deref(), Some("first\nsecond"));
        assert_eq!(env_search(text, "NOPE"), None);
    }

    #[test]
    fn aux_field_text_collapses_spaces_except_multiline_keys() {
        assert_eq!(aux_field_text("HOMEPAGE", "a  b\n"), "a b");
        assert_eq!(
            aux_field_text("CONTENTS", "dir /a\nobj /b\n"),
            "dir /a\nobj /b\n"
        );
        assert_eq!(aux_field_text("NEEDED.ELF.2", "x\ny\n"), "x\ny\n");
    }
}
