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
///
/// `mirrors` holds one group per `SRC_URI` `mirror://` entry, each in the
/// order the injected `rng` shuffled it. `primary` holds the other URIs in
/// `SRC_URI` order.
pub(super) struct FetchPlan {
    pub name: String,
    pub cpv: String,
    pub mirrors: Vec<Vec<String>>,
    pub primary: Vec<String>,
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

    let mut mirrors = Vec::new();
    let mut primary = Vec::new();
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
            if !candidates.is_empty() {
                mirrors.push(candidates);
            }
        } else {
            primary.extend(candidates);
        }
    }
    if mirrors.is_empty() && primary.is_empty() {
        return Ok(None);
    }
    Ok(Some(FetchPlan {
        name: entry.name.clone(),
        cpv: entry.cpv.clone(),
        mirrors,
        primary,
        dest: PathBuf::new(),
        links: Vec::new(),
        size: entry.size,
        hashes: entry.hashes.clone(),
    }))
}

/// The digests the Manifest verifier wants for this plan.
fn digests_of(plan: &FetchPlan) -> DistfileDigests {
    DistfileDigests {
        size: plan.size,
        hashes: plan.hashes.iter().cloned().collect(),
    }
}

/// Streams `path` through the Manifest verifier so a large distfile is never
/// held in memory.
fn verified(path: &Path, digests: &DistfileDigests) -> bool {
    fs::File::open(path).is_ok_and(|f| {
        portage_fetch::verify_digests_reader(&path.to_string_lossy(), f, digests).is_ok()
    })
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

/// Fetches one file: filesystem mirrors, then [`next_uri`]'s order over the
/// planned candidates.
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
        if fs::metadata(&src).is_ok_and(|m| m.is_file()) && verified(&src, &digests) {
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
    let mut mirrors: Vec<std::vec::IntoIter<String>> = plan
        .mirrors
        .iter()
        .rev()
        .map(|group| group.clone().into_iter())
        .collect();
    let mut primary: Vec<String> = plan.primary.iter().rev().cloned().collect();
    let mut tried: HashSet<String> = HashSet::new();
    let mut transcript = String::new();
    while let Some(uri) = next_uri(&tried, opts.tries, &mut mirrors, &mut primary) {
        tried.insert(uri.clone());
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
            && verified(&tmp, &digests)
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
    if tried.is_empty() {
        return Err("no fetchable uris".to_string());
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

/// The next URI to try, or `None` once every budget rule has been spent.
///
/// A line-for-line port of Portage's `FetchTask._next_uri`: primaries come
/// first while at most half the budget is left, otherwise every mirror group
/// in `SRC_URI` order and then the primaries. `--tries 0` is unlimited here
/// (a decided difference: the original then never reaches a mirror).
fn next_uri(
    tried: &HashSet<String>,
    tries: i64,
    mirrors: &mut Vec<std::vec::IntoIter<String>>,
    primary: &mut Vec<String>,
) -> Option<String> {
    // Portage: lib/portage/_emirrordist/FetchTask.py, _next_uri
    let tries = if tries == 0 { i64::MAX } else { tries };
    let remaining = tries - tried.len() as i64;
    if remaining > 0 || !primary.is_empty() {
        if remaining <= tries.div_euclid(2) {
            while let Some(uri) = primary.pop() {
                if !tried.contains(&uri) {
                    return Some(uri);
                }
            }
        }
        while let Some(group) = mirrors.last_mut() {
            match group.next() {
                Some(uri) => {
                    if !tried.contains(&uri) {
                        return Some(uri);
                    }
                }
                None => {
                    mirrors.pop();
                }
            }
        }
        while let Some(uri) = primary.pop() {
            if !tried.contains(&uri) {
                return Some(uri);
            }
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap as Map;

    /// A plan for `src_uri` over `thirdpartymirrors`, with no I/O.
    fn plan_for(
        tag: &str,
        src_uri: &str,
        thirdpartymirrors: &str,
        order: usize,
    ) -> Option<FetchPlan> {
        let dir = std::env::temp_dir().join(format!(
            "sestante-fetch-plan-{tag}-{}-{order}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(dir.join("repo/profiles")).unwrap();
        fs::write(
            dir.join("repo/profiles/thirdpartymirrors"),
            thirdpartymirrors,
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
        meta.insert("SRC_URI".to_string(), src_uri.to_string());
        let mut rng = |_: usize| order;
        plan(&dist, &meta, &opts, &mut rng).unwrap()
    }

    /// A plan for a `mirror://` SRC_URI over two roots, with no I/O.
    fn mirror_plan(order: usize) -> FetchPlan {
        plan_for(
            "mirror",
            "mirror://gentoo/f.tar",
            "gentoo https://one/ https://two/\n",
            order,
        )
        .unwrap()
    }

    #[test]
    fn mirror_order_comes_from_the_injected_rng() {
        assert_eq!(
            mirror_plan(0).mirrors,
            vec![vec!["https://two/f.tar", "https://one/f.tar"]]
        );
        assert_eq!(
            mirror_plan(1).mirrors,
            vec![vec!["https://one/f.tar", "https://two/f.tar"]]
        );
    }

    /// One group per `mirror://` entry, kept apart from the primaries.
    #[test]
    fn plan_keeps_mirror_groups_and_primaries_apart() {
        let plan = plan_for(
            "groups",
            "https://p1/f.tar mirror://g1/f.tar https://p2/f.tar mirror://g2/f.tar",
            "g1 https://one/\ng2 https://two/\n",
            0,
        )
        .unwrap();
        assert_eq!(
            plan.mirrors,
            vec![
                vec!["https://one/f.tar".to_string()],
                vec!["https://two/f.tar".to_string()],
            ]
        );
        assert_eq!(
            plan.primary,
            vec![
                "https://p1/f.tar".to_string(),
                "https://p2/f.tar".to_string()
            ]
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

    /// The stacks for `SRC_URI="p1 mirror://g1 p2 mirror://g2"` with one
    /// mirror per group, assembled as `_start_fetch` does: groups and
    /// primaries are pushed in reverse `SRC_URI` order and popped.
    fn captured_stacks() -> (Vec<std::vec::IntoIter<String>>, Vec<String>) {
        let mirrors = vec![
            vec!["http://127.0.0.1:9/g1/f.tar".to_string()],
            vec!["http://127.0.0.1:9/g2/f.tar".to_string()],
        ]
        .into_iter()
        .rev()
        .map(|g| g.into_iter())
        .collect();
        let primary = vec![
            "http://127.0.0.1:9/p1/f.tar".to_string(),
            "http://127.0.0.1:9/p2/f.tar".to_string(),
        ]
        .into_iter()
        .rev()
        .collect();
        (mirrors, primary)
    }

    fn attempts(tries: i64) -> Vec<String> {
        attempts_after(tries, &[])
    }

    fn attempts_after(tries: i64, tried: &[&str]) -> Vec<String> {
        let (mut mirrors, mut primary) = captured_stacks();
        let mut tried: HashSet<String> = tried.iter().map(|s| (*s).to_string()).collect();
        let mut out = Vec::new();
        while let Some(uri) = next_uri(&tried, tries, &mut mirrors, &mut primary) {
            tried.insert(uri.clone());
            out.push(uri);
        }
        out
    }

    fn uri(host: &str, file: &str) -> String {
        format!("http://127.0.0.1:9/{host}/{file}")
    }

    /// The attempt order captured from the host emirrordist 3.0.83 in
    /// `LLM/evidence/09.968/t5-tries.txt`.
    #[test]
    fn next_uri_matches_the_captured_attempt_order() {
        for (tries, want) in [
            (
                1,
                vec![uri("g1", "f.tar"), uri("p1", "f.tar"), uri("p2", "f.tar")],
            ),
            (
                2,
                vec![uri("g1", "f.tar"), uri("p1", "f.tar"), uri("p2", "f.tar")],
            ),
            (
                3,
                vec![
                    uri("g1", "f.tar"),
                    uri("g2", "f.tar"),
                    uri("p1", "f.tar"),
                    uri("p2", "f.tar"),
                ],
            ),
            (
                10,
                vec![
                    uri("g1", "f.tar"),
                    uri("g2", "f.tar"),
                    uri("p1", "f.tar"),
                    uri("p2", "f.tar"),
                ],
            ),
        ] {
            assert_eq!(attempts(tries), want, "tries={tries}");
        }
    }

    /// `--tries 0` is unlimited here; the original tries the primaries only.
    #[test]
    fn next_uri_tries_zero_is_unlimited() {
        assert_eq!(
            attempts(0),
            vec![
                uri("g1", "f.tar"),
                uri("g2", "f.tar"),
                uri("p1", "f.tar"),
                uri("p2", "f.tar"),
            ]
        );
    }

    /// A negative budget leaves only the primaries, and none without them.
    #[test]
    fn next_uri_negative_tries_is_primaries_only() {
        for tries in [-1, -2] {
            assert_eq!(
                attempts(tries),
                vec![uri("p1", "f.tar"), uri("p2", "f.tar")],
                "tries={tries}"
            );
        }
        let (mut mirrors, mut primary) = (Vec::new(), Vec::new());
        assert_eq!(
            next_uri(&HashSet::new(), -1, &mut mirrors, &mut primary),
            None
        );
    }

    #[test]
    fn next_uri_skips_tried_uris() {
        assert_eq!(
            attempts_after(
                10,
                &["http://127.0.0.1:9/g1/f.tar", "http://127.0.0.1:9/p1/f.tar",]
            ),
            vec![uri("g2", "f.tar"), uri("p2", "f.tar")]
        );
    }
}
