//! `overlay-prune`: finds the packages of a secondary repository that the
//! primary one has caught up with, and deletes them when asked. Only a
//! `--delete` or an answered `--ask` writes, and only in the secondary.

use std::collections::{BTreeMap, HashMap};
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::Command;

use portage_dep::{match_from_list, parse_atom, without_use};
use portage_repo::RepoConfig;

use super::args;
use super::pkgmatch::Pkg;
use super::treekw::{Keywords, Kw, slot_of};
use crate::common::{self, Common};
use crate::ctx::ReadDb;
use crate::tree::{Ebuild, Tree};

const USAGE: &str = "usage: overlay-prune [options] <repository>  : remove what the primary repository has overtaken
  <repository>     the secondary repository, by name or path
  --against REPO   the primary repository [the main one]
  --by-slot        compare versions within the same slot only
  --delete         delete the packages listed as \"remove\"
  --ask            list, then ask before deleting
  --no-git         delete even where git cannot bring the files back
  -V, --version    show the version
  -h, --help       show this help

A package stays whole when one of its ebuilds has nothing as good in the
primary repository, or when its directory holds a .keep file.";
const KNOWN: &[&str] = &[
    "h", "help", "V", "version", "against", "by-slot", "delete", "ask", "no-git",
];
const DEPS: &[&str] = &["DEPEND", "RDEPEND", "BDEPEND", "PDEPEND", "IDEPEND"];

/// Runs `overlay-prune`; 0 when the list was made (and applied), 2 on a
/// usage, repository, read or delete error.
pub fn run(common: &Common, argv: &[String], out: &mut dyn Write, err: &mut dyn Write) -> u8 {
    match prune(common, argv, out, err) {
        Ok(code) => code,
        Err(e) => {
            let _ = writeln!(err, "overlay-prune: {e}");
            crate::EXIT_ERROR
        }
    }
}

/// One ebuild with its cache entry.
struct Entry {
    ebuild: Ebuild,
    meta: HashMap<String, String>,
    /// Whether the entry describes the ebuild as it is now.
    current: bool,
}

/// The ebuilds of one repository by `category/name`, oldest first.
type Packages = BTreeMap<String, Vec<Entry>>;

/// One package of the secondary that the primary also has.
enum Verdict {
    Keep(String),
    /// The text says which version replaces which.
    Remove(String),
}

fn prune(
    common: &Common,
    argv: &[String],
    out: &mut dyn Write,
    err: &mut dyn Write,
) -> Result<u8, String> {
    let p = args::parse(argv, &["against"])?;
    if p.has(&["h", "help"]) {
        let _ = writeln!(out, "{USAGE}");
        return Ok(0);
    }
    if let Some(rc) = args::write_version(&p, "overlay-prune", out) {
        return Ok(rc);
    }
    if let Some(bad) = p.unknown(KNOWN) {
        return Err(format!("{bad} is not an option of overlay-prune"));
    }
    let [name] = &p.pos[..] else {
        return Err(USAGE.to_string());
    };
    let repos =
        portage_repo::find_repos(&common::config_root(common)).map_err(|e| e.to_string())?;
    let primary = match p.value(&["against"]) {
        Some(n) => find(&repos, n)?,
        None => repos
            .iter()
            .find(|r| r.is_main)
            .ok_or("no main repository; name one with --against")?,
    };
    let secondary = find(&repos, name)?;
    if secondary.location == primary.location {
        return Err(format!("{name} is the primary repository"));
    }

    let ours = load(secondary)?;
    let theirs = load(primary)?;
    let masked = masks(&primary.location);
    let mut verdicts = judge(&ours, &theirs, &masked, &primary.name, p.has(&["by-slot"]));
    hold_needed(&mut verdicts, &ours, &theirs, &masked, err);
    if !p.has(&["no-git"]) {
        hold_unsaved(&mut verdicts, &secondary.location);
    }

    let notes = notes(common, secondary, &verdicts, err);
    let mut doomed = Vec::new();
    for (cp, verdict) in &verdicts {
        match verdict {
            Verdict::Keep(why) => {
                let _ = writeln!(out, "keep {cp}: {why}");
            }
            Verdict::Remove(why) => {
                let note = notes.get(cp).map_or(String::new(), |n| format!(" [{n}]"));
                let _ = writeln!(out, "remove {cp}: {why}{note}");
                doomed.push(cp);
            }
        }
    }
    let mut delete = p.has(&["delete"]);
    if p.has(&["ask"]) && !delete && !doomed.is_empty() {
        let _ = write!(out, "Delete {} packages? [y/N] ", doomed.len());
        let _ = out.flush();
        let mut answer = String::new();
        std::io::stdin()
            .read_line(&mut answer)
            .map_err(|e| e.to_string())?;
        delete = matches!(answer.trim(), "y" | "Y" | "yes");
    }
    if delete {
        for cp in &doomed {
            remove(&secondary.location, cp, &ours[*cp])?;
        }
        let _ = writeln!(out, "overlay-prune: {} packages removed", doomed.len());
    }
    Ok(0)
}

fn find<'a>(repos: &'a [RepoConfig], name: &str) -> Result<&'a RepoConfig, String> {
    let path = name.contains('/').then(|| fs::canonicalize(name).ok());
    repos
        .iter()
        .find(|r| match &path {
            Some(path) => path.is_some() && fs::canonicalize(&r.location).ok() == *path,
            None => r.name == name,
        })
        .ok_or_else(|| format!("{name} is not a repository of repos.conf"))
}

/// Every ebuild of `repo` with its entry.
///
/// # Errors
/// Part of the repository cannot be read, so the list would be incomplete.
fn load(repo: &RepoConfig) -> Result<Packages, String> {
    let tree = Tree::of(vec![(repo.name.clone(), repo.location.clone())]);
    let (ebuilds, unread) = tree.ebuilds_and_unread();
    if !unread.is_empty() {
        return Err(format!("cannot read {}", unread.join("; ")));
    }
    let mut packages = Packages::new();
    for ebuild in ebuilds {
        let text = fs::read_to_string(ebuild.cache_path()).unwrap_or_default();
        let current = !text.is_empty()
            && portage_repo::md5_dict::entry_is_valid(
                &text,
                &ebuild.path(),
                &repo.location,
                &repo.masters,
                false,
            );
        packages.entry(ebuild.cp()).or_default().push(Entry {
            meta: portage_repo::parse_aux_entry(&text),
            ebuild,
            current,
        });
    }
    Ok(packages)
}

/// Whether this is a live ebuild, which no version number can be compared to.
fn is_live(e: &Entry) -> bool {
    let live = |v: &str| v.len() >= 4 && v.bytes().all(|b| b == b'9');
    e.ebuild.pv.split(['.', '-', '_']).any(live)
        || e.meta
            .get("PROPERTIES")
            .is_some_and(|p| p.split_whitespace().any(|w| w == "live"))
}

/// Whether `theirs` is keyworded at least as well as `ours` on every
/// architecture `ours` has. An unkeyworded `ours` is never covered.
fn covers(theirs: &Keywords, ours: &Keywords) -> bool {
    ours.any_keyworded()
        && ours.names().all(|arch| match ours.get(arch) {
            Kw::Stable => theirs.get(arch) == Kw::Stable,
            Kw::Testing => matches!(theirs.get(arch), Kw::Stable | Kw::Testing),
            Kw::Minus | Kw::None => true,
        })
}

fn keywords(e: &Entry) -> Keywords {
    Keywords::parse(e.meta.get("KEYWORDS").map_or("", String::as_str))
}

/// The names in `IUSE`, without their defaults.
fn flags(e: &Entry) -> impl Iterator<Item = &str> {
    let iuse = e.meta.get("IUSE").map_or("", String::as_str);
    iuse.split_whitespace()
        .map(|f| f.trim_start_matches(['+', '-']))
}

/// Whether `theirs` has every USE flag of `ours`. A copy that adds one, such
/// as a newer Python target, may be the only ebuild the user can configure.
fn offers_flags(theirs: &Entry, ours: &Entry) -> bool {
    let have: Vec<&str> = flags(theirs).collect();
    flags(ours).all(|f| have.contains(&f))
}

/// Whether `atom` matches the ebuild `e`, slot included.
fn atom_names(atom: &str, e: &Entry) -> bool {
    let candidate = format!("{}:{}", e.ebuild.cpv(), slot_of(&e.meta));
    match_from_list(atom, &[candidate.as_str()]).is_some_and(|m| !m.is_empty())
}

/// The newest ebuild of `theirs` that does everything `ours` does.
fn replacement<'a>(
    ours: &Entry,
    theirs: &'a [Entry],
    masked: &[String],
    by_slot: bool,
) -> Option<&'a Entry> {
    theirs.iter().rev().find(|t| {
        t.current
            && !is_live(t)
            && (!by_slot || slot_of(&t.meta) == slot_of(&ours.meta))
            && portage_versions::vercmp(&t.ebuild.pv, &ours.ebuild.pv).is_some_and(|c| c >= 0)
            && covers(&keywords(t), &keywords(ours))
            && offers_flags(t, ours)
            && !masked.iter().any(|atom| atom_names(atom, t))
    })
}

/// A verdict for every package both repositories have.
fn judge(
    ours: &Packages,
    theirs: &Packages,
    masked: &[String],
    primary: &str,
    by_slot: bool,
) -> BTreeMap<String, Verdict> {
    let mut verdicts = BTreeMap::new();
    for (cp, entries) in ours {
        let Some(their) = theirs.get(cp) else {
            continue;
        };
        verdicts.insert(
            cp.clone(),
            verdict(entries, their, masked, primary, by_slot),
        );
    }
    verdicts
}

fn verdict(
    ours: &[Entry],
    theirs: &[Entry],
    masked: &[String],
    primary: &str,
    by_slot: bool,
) -> Verdict {
    let dir = ours[0].ebuild.path().with_file_name(".keep");
    if dir.exists() {
        return Verdict::Keep(".keep file".to_string());
    }
    let mut pairs = Vec::new();
    // Newest first, so a kept package names its newest reason.
    for entry in ours.iter().rev() {
        let pv = &entry.ebuild.pv;
        if !entry.current {
            return Verdict::Keep(format!("no current metadata for {pv}"));
        }
        if is_live(entry) {
            return Verdict::Keep(format!("{pv} is live"));
        }
        let Some(other) = replacement(entry, theirs, masked, by_slot) else {
            return Verdict::Keep(format!("nothing in {primary} replaces {pv}"));
        };
        let same = portage_versions::vercmp(&other.ebuild.pv, pv) == Some(0);
        let differs =
            same && fs::read(other.ebuild.path()).ok() != fs::read(entry.ebuild.path()).ok();
        let label = if differs { " (differs)" } else { "" };
        pairs.push(format!("{pv} <= {}{label}", other.ebuild.pv));
    }
    pairs.reverse();
    Verdict::Remove(pairs.join(", "))
}

/// `atom` without what the match here does not compare: USE dependencies,
/// the repository, the sub-slot and the slot operator.
fn plain_atom(atom: &str) -> String {
    let atom = without_use(atom);
    let atom = atom.split("::").next().unwrap_or(atom);
    match atom.split_once(':') {
        Some((head, slot)) => match slot.split(['/', '=', '*']).next().unwrap_or("") {
            "" => head.to_string(),
            slot => format!("{head}:{slot}"),
        },
        None => atom.to_string(),
    }
}

/// The `category/name` an atom is about.
fn atom_cp(atom: &str) -> Option<String> {
    parse_atom(atom).map(|a| format!("{}/{}", a.category, a.package))
}

/// Keeps every package that a staying ebuild of the secondary needs and the
/// primary cannot supply. A package kept this way is itself checked in the
/// next round.
fn hold_needed(
    verdicts: &mut BTreeMap<String, Verdict>,
    ours: &Packages,
    theirs: &Packages,
    masked: &[String],
    err: &mut dyn Write,
) {
    let removed =
        |v: &BTreeMap<String, Verdict>, cp: &str| matches!(v.get(cp), Some(Verdict::Remove(_)));
    loop {
        let mut held = Vec::new();
        for (user, entries) in ours {
            if removed(verdicts, user) {
                continue;
            }
            let words = entries
                .iter()
                .flat_map(|e| DEPS.iter().filter_map(|k| e.meta.get(*k)))
                .flat_map(|v| v.split_whitespace())
                .filter(|w| !w.starts_with('!'));
            for word in words {
                let atom = plain_atom(word);
                let Some(cp) = atom_cp(&atom).filter(|cp| removed(verdicts, cp)) else {
                    continue;
                };
                let supplied = theirs[&cp]
                    .iter()
                    .any(|e| atom_names(&atom, e) && !masked.iter().any(|m| atom_names(m, e)));
                if !supplied {
                    held.push((cp, format!("{user} needs {word}")));
                }
            }
        }
        if held.is_empty() {
            break;
        }
        for (cp, why) in held {
            verdicts.insert(cp, Verdict::Keep(why));
        }
    }
    for e in ours.values().flatten() {
        if !e.current && !removed(verdicts, &e.ebuild.cp()) {
            let _ = writeln!(
                err,
                "overlay-prune: warning: {} has no current metadata; its dependencies may be incomplete",
                e.ebuild.cpv()
            );
        }
    }
}

/// Keeps what git could not bring back after a delete.
fn hold_unsaved(verdicts: &mut BTreeMap<String, Verdict>, location: &Path) {
    for (cp, verdict) in verdicts.iter_mut() {
        if !matches!(verdict, Verdict::Remove(_)) {
            continue;
        }
        let status = Command::new("git")
            .arg("-C")
            .arg(location)
            .args([
                "status",
                "--porcelain",
                "--ignored",
                "--untracked-files=all",
                "--",
                cp,
            ])
            .output();
        match status {
            Ok(o) if o.status.success() && o.stdout.is_empty() => {}
            Ok(o) if o.status.success() => {
                *verdict = Verdict::Keep("uncommitted changes".to_string());
            }
            _ => *verdict = Verdict::Keep("not under git (see --no-git)".to_string()),
        }
    }
}

/// The files at or below `path`; nothing when it does not exist.
fn files(path: &Path, found: &mut Vec<PathBuf>) {
    if path.is_dir() {
        for entry in fs::read_dir(path).into_iter().flatten().flatten() {
            files(&entry.path(), found);
        }
    } else if path.is_file() {
        found.push(path.to_path_buf());
    }
}

/// The first word of every line that is not a comment, in the files at
/// `path`, as an atom.
fn atoms_in(path: &Path) -> Vec<String> {
    let mut found = Vec::new();
    files(path, &mut found);
    found
        .iter()
        .filter_map(|f| fs::read_to_string(f).ok())
        .flat_map(|text| {
            text.lines()
                .filter_map(|l| l.split('#').next()?.split_whitespace().next())
                .map(str::to_string)
                .collect::<Vec<_>>()
        })
        .collect()
}

/// The atoms the primary repository masks in every profile.
fn masks(location: &Path) -> Vec<String> {
    atoms_in(&location.join("profiles/package.mask"))
        .iter()
        .filter(|a| !a.starts_with('-'))
        .map(|a| plain_atom(a))
        .collect()
}

/// What the user should know about a package before it goes: that it is
/// installed from the secondary, or named by a setting.
fn notes(
    common: &Common,
    secondary: &RepoConfig,
    verdicts: &BTreeMap<String, Verdict>,
    err: &mut dyn Write,
) -> BTreeMap<String, String> {
    let mut notes: BTreeMap<String, Vec<String>> = BTreeMap::new();
    let mut add = |cp: String, note: String| {
        if matches!(verdicts.get(&cp), Some(Verdict::Remove(_))) {
            let list = notes.entry(cp).or_default();
            if !list.contains(&note) {
                list.push(note);
            }
        }
    };
    if let Err(e) = installed(common, &secondary.name, &mut add) {
        let _ = writeln!(
            err,
            "overlay-prune: warning: installed packages unknown: {e}"
        );
    }
    let portage = common::config_root(common).join("etc/portage");
    let settings = fs::read_dir(&portage)
        .into_iter()
        .flatten()
        .flatten()
        .filter(|e| e.file_name().to_string_lossy().starts_with("package."))
        .map(|e| e.path())
        .chain([secondary.location.join("profiles")]);
    for path in settings {
        for word in atoms_in(&path) {
            let atom = plain_atom(word.trim_start_matches(['-', '*']));
            if let Some(cp) = atom_cp(&atom) {
                let shown = path.file_name().unwrap_or_default().to_string_lossy();
                add(cp, format!("named in {shown}"));
            }
        }
    }
    notes
        .into_iter()
        .map(|(cp, list)| (cp, list.join(", ")))
        .collect()
}

/// Adds a note for every package installed from the repository `repo`.
fn installed(
    common: &Common,
    repo: &str,
    add: &mut dyn FnMut(String, String),
) -> Result<(), String> {
    let db = ReadDb::open(common)?;
    for pkg in Pkg::all(&db)? {
        if db.field(&pkg.key, "repository")?.trim() == repo {
            add(
                format!("{}/{}", pkg.key.category, pkg.pn),
                format!("{} installed", pkg.pv),
            );
        }
    }
    Ok(())
}

/// Deletes the package `cp`, its cache entries and a category left empty.
///
/// # Errors
/// A file or directory cannot be removed.
fn remove(location: &Path, cp: &str, entries: &[Entry]) -> Result<(), String> {
    let gone = |path: &Path, e: std::io::Error| format!("{}: {e}", path.display());
    let dir = location.join(cp);
    fs::remove_dir_all(&dir).map_err(|e| gone(&dir, e))?;
    for entry in entries {
        let cache = entry.ebuild.cache_path();
        match fs::remove_file(&cache) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => return Err(gone(&cache, e)),
            _ => {}
        }
    }
    let category = entries[0].ebuild.category.as_str();
    // These fail, as wanted, while the directory still holds something.
    let _ = fs::remove_dir(location.join(category));
    let _ = fs::remove_dir(location.join("metadata/md5-cache").join(category));
    Ok(())
}
