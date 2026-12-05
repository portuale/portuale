//! Fetching a missing or damaged distfile: filesystem mirrors first, then
//! the URIs `SRC_URI` names, with the emirrordist-specific `wget` line.

use std::collections::{HashMap, HashSet};
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};

use portage_fetch::{DistfileDigests, expand_and_split};

use super::check::Dist;
use super::logs::Counters;
use super::opts::Opts;

/// Portage's `_emirrordist/FetchTask.py:28` command, verbatim.
pub(super) const FETCHCOMMAND: &str = concat!(
    "wget -c -v -t 1 --passive-ftp --no-check-certificate --timeout=60 ",
    "-U \"Portage (Gentoo, gentoo.org) emirrordist\" ",
    "-O \"${DISTDIR}/${FILE}\" \"${URI}\""
);

/// One file to fetch: the ordered candidates and where it belongs.
pub(super) struct FetchPlan {
    pub name: String,
    pub cpv: String,
    pub uris: Vec<String>,
    pub dest: PathBuf,
    pub links: Vec<PathBuf>,
    pub size: u64,
    pub hashes: Vec<(String, String)>,
}

/// The candidates for `entry`, filesystem mirrors excluded (the caller
/// tries those first). `rng(n)` picks an index below `n`; tests inject it.
///
/// # Errors
/// The entry's `RESTRICT` is unbalanced.
pub(super) fn plan(
    entry: &Dist,
    meta: &HashMap<String, String>,
    opts: &Opts,
    rng: &mut dyn FnMut(usize) -> usize,
) -> Result<Option<FetchPlan>, String> {
    let use_set: HashSet<String> = meta
        .get("USE")
        .map(|u| u.split_whitespace().map(str::to_string).collect())
        .unwrap_or_default();
    let restrict = restrict_unconditional(meta.get("RESTRICT").map_or("", String::as_str))?;
    let restrict_fetch = restrict.iter().any(|r| r == "fetch");
    let restrict_mirror = restrict_fetch || restrict.iter().any(|r| r == "mirror");

    let mut thirdparty = portage_fetch::parse_thirdpartymirrors(
        &opts.repo_location.join("profiles/thirdpartymirrors"),
    )
    .unwrap_or_default();
    if let Some(file) = opts.mirror_overrides.as_deref()
        && let Ok(overrides) = portage_fetch::parse_thirdpartymirrors(file)
    {
        thirdparty.extend(overrides);
    }
    for skip in &opts.mirror_skip {
        thirdparty.insert(skip.clone(), Vec::new());
    }

    let src_uri = meta.get("SRC_URI").map_or("", String::as_str);
    let entries = portage_fetch::flatten_src_uri(src_uri, |negated, flag| {
        let set = use_set.contains(flag);
        if negated { !set } else { set }
    })
    .unwrap_or_default();

    let mut uris = Vec::new();
    for e in entries {
        if e.filename != entry.name {
            continue;
        }
        if restrict_fetch && !e.override_fetch {
            continue;
        }
        if restrict_mirror && !e.override_mirror {
            let exempt = e.uri.strip_prefix("mirror://").is_some_and(|rest| {
                rest.split('/')
                    .next()
                    .is_some_and(|name| opts.restrict_mirror_exemptions.iter().any(|x| x == name))
            });
            if !exempt {
                continue;
            }
        }
        let mut candidates =
            portage_fetch::resolve_mirror_candidates(&e.uri, &HashMap::new(), &thirdparty);
        if e.uri.starts_with("mirror://") {
            // The original pops a random mirror for each try.
            for i in (1..candidates.len()).rev() {
                let j = rng(i + 1).min(i);
                candidates.swap(i, j);
            }
        }
        uris.extend(candidates);
    }
    if uris.is_empty() {
        return Ok(None);
    }
    Ok(Some(FetchPlan {
        name: entry.name.clone(),
        cpv: entry.cpv.clone(),
        uris,
        dest: PathBuf::new(),
        links: Vec::new(),
        size: entry.size,
        hashes: entry.hashes.clone(),
    }))
}

/// The digests `verify_digests` wants for this plan.
fn digests_of(plan: &FetchPlan) -> DistfileDigests {
    DistfileDigests {
        size: plan.size,
        hashes: plan.hashes.iter().cloned().collect(),
    }
}

/// `RESTRICT` tokens with every `flag? ( ... )` and `!flag? ( ... )` group
/// dropped, nested groups included (Portage `use_reduce(flat=True,
/// matchnone=True)`); the flags are not evaluated.
///
/// # Errors
/// A group is unbalanced.
fn restrict_unconditional(text: &str) -> Result<Vec<String>, String> {
    fn parse(tokens: &[&str], pos: &mut usize) -> Result<Vec<String>, String> {
        let mut out = Vec::new();
        while *pos < tokens.len() {
            let tok = tokens[*pos];
            if tok == ")" {
                return Ok(out);
            }
            *pos += 1;
            if tok.strip_suffix('?').is_some() {
                if tokens.get(*pos) != Some(&"(") {
                    return Err(format!("expected '(', got {:?}", tokens.get(*pos)));
                }
                *pos += 1;
                parse(tokens, pos)?;
                if tokens.get(*pos) != Some(&")") {
                    return Err("Missing ')' at end of string".to_string());
                }
                *pos += 1;
            } else if tok == "(" {
                out.extend(parse(tokens, pos)?);
                if tokens.get(*pos) != Some(&")") {
                    return Err("Missing ')' at end of string".to_string());
                }
                *pos += 1;
            } else {
                out.push(tok.to_string());
            }
        }
        Ok(out)
    }
    let tokens: Vec<&str> = text.split_whitespace().collect();
    let mut pos = 0;
    let out = parse(&tokens, &mut pos)?;
    if pos < tokens.len() {
        return Err("no matching '(' for ')'".to_string());
    }
    Ok(out)
}

/// Fetches one file: filesystem mirrors, then up to `--tries` candidates.
///
/// # Errors
/// Every source failed, or no URI was fetchable.
pub(super) fn fetch_one(plan: &FetchPlan, opts: &Opts, c: &mut Counters) -> Result<(), String> {
    let digests = digests_of(plan);
    for dir in [opts.distfiles_local.as_deref(), opts.recycle_dir.as_deref()]
        .into_iter()
        .flatten()
    {
        let src = dir.join(&plan.name);
        if fs::metadata(&src).is_ok_and(|m| m.is_file())
            && portage_fetch::verify_digests(&src, &digests).is_ok()
        {
            install(&src, plan, opts)?;
            c.added += 1;
            c.bytes += plan.size;
            return Ok(());
        }
    }

    let dir = opts.temp_dir.as_deref().unwrap_or(&opts.distfiles);
    let log = opts
        .fetch_log_dir
        .as_deref()
        .map(|d| d.join(format!("{}.log", plan.name)));
    let limit = if opts.tries == 0 {
        plan.uris.len()
    } else {
        (opts.tries as usize).min(plan.uris.len())
    };
    if limit == 0 {
        return Err("no fetchable uris".to_string());
    }
    let mut transcript = String::new();
    for uri in plan.uris.iter().take(limit) {
        let tmp = temp_path(dir);
        let vars = HashMap::from([
            ("DISTDIR".to_string(), dir.display().to_string()),
            (
                "FILE".to_string(),
                tmp.file_name()
                    .unwrap_or_default()
                    .to_string_lossy()
                    .into_owned(),
            ),
            ("URI".to_string(), uri.clone()),
        ]);
        let argv = expand_and_split(FETCHCOMMAND, &vars);
        let Some((prog, args)) = argv.split_first() else {
            return Err("empty fetch command".to_string());
        };
        let out = std::process::Command::new(prog)
            .args(args)
            .stdin(std::process::Stdio::null())
            .output()
            .map_err(|e| format!("failed to spawn {prog}: {e}"))?;
        let noise = format!(
            "{}{}",
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr)
        );
        transcript.push_str(&noise);
        if out.status.success()
            && fs::metadata(&tmp).is_ok_and(|m| m.is_file())
            && portage_fetch::verify_digests(&tmp, &digests).is_ok()
        {
            install(&tmp, plan, opts)?;
            c.added += 1;
            c.bytes += plan.size;
            if let Some(log) = &log {
                let _ = fs::remove_file(log);
            }
            return Ok(());
        }
        let _ = fs::remove_file(&tmp);
    }
    if let Some(log) = &log {
        let _ = append(log, &transcript);
    }
    Err("all uris failed".to_string())
}

/// Puts a verified file at the primary layout path and links the others.
fn install(src: &Path, plan: &FetchPlan, opts: &Opts) -> Result<(), String> {
    if let Some(parent) = plan.dest.parent() {
        fs::create_dir_all(parent).map_err(|e| format!("{}: {e}", parent.display()))?;
    }
    fs::rename(src, &plan.dest)
        .or_else(|e| {
            if e.kind() != std::io::ErrorKind::CrossesDevices {
                return Err(e);
            }
            fs::copy(src, &plan.dest).and_then(|_| fs::remove_file(src))
        })
        .map_err(|e| format!("{}: {e}", plan.dest.display()))?;
    for link in &plan.links {
        link_one(&plan.dest, link, opts.symlinks)?;
    }
    Ok(())
}

fn link_one(target: &Path, link: &Path, symlink: bool) -> Result<(), String> {
    if let Some(parent) = link.parent() {
        fs::create_dir_all(parent).map_err(|e| format!("{}: {e}", parent.display()))?;
    }
    let mut tmp = link.as_os_str().to_os_string();
    tmp.push(format!(".mirrordist-tmp.{}", std::process::id()));
    let tmp = PathBuf::from(tmp);
    let _ = fs::remove_file(&tmp);
    let made = if symlink {
        let dir = link.parent().unwrap_or(Path::new("."));
        let rel = relative(target, dir);
        std::os::unix::fs::symlink(rel, &tmp)
    } else {
        fs::hard_link(target, &tmp).or_else(|e| {
            if e.kind() != std::io::ErrorKind::CrossesDevices {
                return Err(e);
            }
            fs::copy(target, &tmp).map(|_| ())
        })
    };
    made.and_then(|()| fs::rename(&tmp, link)).map_err(|e| {
        let _ = fs::remove_file(&tmp);
        format!("{}: {e}", link.display())
    })
}

fn relative(target: &Path, from: &Path) -> PathBuf {
    let target: Vec<_> = target.components().collect();
    let from: Vec<_> = from.components().collect();
    let common = target.iter().zip(&from).take_while(|(a, b)| a == b).count();
    let mut out = PathBuf::new();
    for _ in common..from.len() {
        out.push("..");
    }
    for c in &target[common..] {
        out.push(c.as_os_str());
    }
    out
}

fn temp_path(dir: &Path) -> PathBuf {
    use std::sync::atomic::{AtomicU64, Ordering};
    static SEQ: AtomicU64 = AtomicU64::new(0);
    let n = SEQ.fetch_add(1, Ordering::Relaxed);
    let p = dir.join(format!("._emirrordist_fetch_.{}.{n}", std::process::id()));
    let _ = fs::remove_file(&p);
    p
}

fn append(path: &Path, text: &str) -> std::io::Result<()> {
    let mut f = fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)?;
    f.write_all(text.as_bytes())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap as Map;

    /// A plan for a `mirror://` SRC_URI over two roots, with no I/O.
    fn mirror_plan(order: usize) -> Vec<String> {
        let dir = std::env::temp_dir().join(format!(
            "sestante-fetch-plan-{}-{order}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(dir.join("repo/profiles")).unwrap();
        fs::write(
            dir.join("repo/profiles/thirdpartymirrors"),
            "gentoo https://one/ https://two/\n",
        )
        .unwrap();
        let opts = crate::applets::emirrordist::opts::test_opts(&dir.join("repo"));
        let dist = Dist {
            name: "f.tar".to_string(),
            size: 1,
            hashes: Vec::new(),
            cpv: "app-misc/x-1".to_string(),
            meta: Map::new(),
        };
        let mut meta = Map::new();
        meta.insert("SRC_URI".to_string(), "mirror://gentoo/f.tar".to_string());
        let mut rng = |_: usize| order;
        plan(&dist, &meta, &opts, &mut rng).unwrap().unwrap().uris
    }

    #[test]
    fn mirror_order_comes_from_the_injected_rng() {
        assert_eq!(
            mirror_plan(0),
            vec!["https://two/f.tar", "https://one/f.tar"]
        );
        assert_eq!(
            mirror_plan(1),
            vec!["https://one/f.tar", "https://two/f.tar"]
        );
    }

    #[test]
    fn restrict_fetch_drops_every_uri() {
        let dir =
            std::env::temp_dir().join(format!("sestante-fetch-restrict-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(dir.join("repo/profiles")).unwrap();
        let opts = crate::applets::emirrordist::opts::test_opts(&dir.join("repo"));
        let dist = Dist {
            name: "f.tar".to_string(),
            size: 1,
            hashes: Vec::new(),
            cpv: "app-misc/x-1".to_string(),
            meta: Map::new(),
        };
        let mut meta = Map::new();
        meta.insert("SRC_URI".to_string(), "https://x/f.tar".to_string());
        meta.insert("RESTRICT".to_string(), "fetch".to_string());
        let mut rng = |n: usize| n.saturating_sub(1);
        assert!(plan(&dist, &meta, &opts, &mut rng).unwrap().is_none());
    }

    /// A plan for a plain HTTPS URI under `restrict` and `use_flags`, with no
    /// I/O beyond the scratch repository directory.
    fn restrict_plan(
        tag: &str,
        restrict: &str,
        use_flags: &str,
    ) -> Result<Option<FetchPlan>, String> {
        let dir = std::env::temp_dir().join(format!(
            "sestante-fetch-restrict-{tag}-{}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(dir.join("repo/profiles")).unwrap();
        let opts = crate::applets::emirrordist::opts::test_opts(&dir.join("repo"));
        let dist = Dist {
            name: "f.tar".to_string(),
            size: 1,
            hashes: Vec::new(),
            cpv: "app-misc/x-1".to_string(),
            meta: Map::new(),
        };
        let mut meta = Map::new();
        meta.insert("SRC_URI".to_string(), "https://x/f.tar".to_string());
        meta.insert("RESTRICT".to_string(), restrict.to_string());
        if !use_flags.is_empty() {
            meta.insert("USE".to_string(), use_flags.to_string());
        }
        let mut rng = |n: usize| n.saturating_sub(1);
        plan(&dist, &meta, &opts, &mut rng)
    }

    #[test]
    fn restrict_unconditional_drops_every_conditional_group() {
        assert_eq!(restrict_unconditional("").unwrap(), Vec::<String>::new());
        assert_eq!(
            restrict_unconditional("fetch mirror").unwrap(),
            ["fetch", "mirror"]
        );
        assert_eq!(
            restrict_unconditional("a? ( fetch ) mirror").unwrap(),
            ["mirror"]
        );
        assert_eq!(
            restrict_unconditional("!a? ( fetch ) mirror").unwrap(),
            ["mirror"]
        );
        assert_eq!(
            restrict_unconditional("a? ( b? ( fetch ) mirror ) keep").unwrap(),
            ["keep"]
        );
        assert_eq!(
            restrict_unconditional("|| ( fetch mirror )").unwrap(),
            ["||", "fetch", "mirror"]
        );
    }

    #[test]
    fn restrict_unconditional_rejects_unbalanced_groups() {
        for text in ["test? ( fetch", "fetch )", "a? ( b? ( fetch )"] {
            assert!(restrict_unconditional(text).is_err(), "{text}");
        }
        assert_eq!(
            restrict_unconditional("test? ( fetch").unwrap_err(),
            "Missing ')' at end of string"
        );
    }

    #[test]
    fn negated_conditional_is_inactive() {
        let plan = restrict_plan("negated", "!test? ( mirror )", "").unwrap();
        assert!(plan.is_some(), "a negated conditional restricted a fetch");
    }

    #[test]
    fn positive_conditional_is_inactive() {
        let plan = restrict_plan("positive", "test? ( fetch )", "test").unwrap();
        assert!(plan.is_some(), "a positive conditional restricted a fetch");
    }

    #[test]
    fn plain_restrict_still_applies() {
        assert!(restrict_plan("plain", "mirror", "").unwrap().is_none());
    }
}
