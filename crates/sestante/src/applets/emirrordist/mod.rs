//! `emirrordist`: mirror a repository's distfiles into a distfiles directory.
//! Every Manifest name is checked, a missing or damaged distfile is fetched,
//! and with `--delete` an unused one is removed.

mod check;
mod content;
mod db;
mod fetch;
mod logs;
mod opts;

use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};

use portage_binpkg::bytes_hex_digest;

use crate::common::Common;
use check::{
    Check, DeleteArgs, check_all, delete_unused, expire_recycle, manifest_dists, read_whitelist,
    rel, unused_files,
};
use content::ContentDb;
use db::Db;
use logs::{
    Counters, log_line, show, summary, summary_line, write_lines, write_scheduled_deletion_log,
};
use opts::{USAGE, over_load};

/// Where a distfile lives under the distfiles directory.
#[derive(Debug, PartialEq)]
enum Layout {
    Flat,
    /// The hash of the file name, cut into directory names of this many hex digits each.
    Hash {
        algo: String,
        digits: Vec<usize>,
    },
    /// The file's own Manifest digest, cut the same way; the last element is
    /// the whole digest.
    Content {
        algo: String,
        digits: Vec<usize>,
    },
}

impl Layout {
    /// The path of `name` below `dir`.
    fn path(&self, dir: &Path, name: &str, digests: &[(String, String)]) -> PathBuf {
        match self {
            Layout::Flat => dir.join(name),
            Layout::Hash { algo, digits } => {
                let hash = bytes_hex_digest(name.as_bytes(), algo).unwrap_or_default();
                cut_dirs(dir, &hash, digits).join(name)
            }
            Layout::Content { algo, digits } => {
                let digest = digests
                    .iter()
                    .find(|(a, _)| a.eq_ignore_ascii_case(algo))
                    .map(|(_, h)| h.to_lowercase())
                    .unwrap_or_default();
                if digest.is_empty() {
                    return dir.join(name);
                }
                cut_dirs(dir, &digest, digits).join(&digest)
            }
        }
    }
}

/// Runs `emirrordist`; 0 when the check and any fetch or deletion completed,
/// 2 for a usage error, an I/O error, an unsupported layout, or a command
/// without `--mirror`.
pub fn run(common: &Common, argv: &[String], out: &mut dyn Write, err: &mut dyn Write) -> u8 {
    let fail = |err: &mut dyn Write, msg: &str| {
        let _ = writeln!(err, "emirrordist: {msg}");
        crate::EXIT_ERROR
    };
    let env = |k: &str| std::env::var(k).ok();
    let mut o = match opts::parse(argv, &env) {
        Ok(o) => o,
        Err(e) => return fail(err, &e),
    };
    if o.help {
        let _ = writeln!(out, "{USAGE}");
        return 0;
    }
    if o.version {
        let _ = writeln!(out, "emirrordist (sestante) {}", env!("CARGO_PKG_VERSION"));
        return 0;
    }
    let config_root = o.config_root.clone().unwrap_or_else(|| common.root.clone());
    let (repo_name, repo_location) = match opts::resolve_repo(
        o.repo.as_deref(),
        &config_root,
        o.repositories_configuration.as_deref(),
    ) {
        Ok(r) => r,
        Err(e) => return fail(err, &e),
    };
    o.repo_name = repo_name;
    o.repo_location = repo_location;
    // The original has one action and rejects a command without one, after
    // the option checks; the usage is part of that error there too.
    if !o.mirror {
        return fail(err, &format!("No action specified\n{USAGE}"));
    }
    let dir = o.distfiles.clone();
    let dry = o.dry_run;
    let layouts = match load_layouts(&dir, o.layout_conf.as_deref()) {
        Ok(l) => l,
        Err(e) => return fail(err, &e),
    };
    let whitelist = match read_whitelist(&o.whitelist_from) {
        Ok(w) => w,
        Err(e) => return fail(err, &e),
    };
    let dists = match manifest_dists(&o, err) {
        Ok(d) => d,
        Err(e) => return fail(err, &e),
    };
    let mut content_db = match o.content_db.as_deref().map(|p| ContentDb::open(p, dry)) {
        None => None,
        Some(Ok(db)) => Some(db),
        Some(Err(e)) => return fail(err, &e),
    };
    if content_db.is_none() && layouts.iter().any(|l| matches!(l, Layout::Content { .. })) {
        return fail(
            err,
            "content-hash layout requires --content-db to be specified",
        );
    }

    let mut rows = Vec::new();
    let mut ok_names = Vec::new();
    // The check phase runs on `jobs` threads; rows are sorted below, so the
    // output never depends on the thread count.
    let threads = if over_load(o.load_average) { 1 } else { o.jobs };
    for (name, dist) in check_all(&dir, &layouts, &dists, threads) {
        match dist {
            Check::Ok => ok_names.push(name.clone()),
            Check::Missing => rows.push(logs::Row {
                status: "missing",
                name: name.clone(),
                path: rel(&dir, &layouts[0].path(&dir, &name, &dists[&name].hashes)),
                detail: String::new(),
            }),
            Check::Bad(path, why) => rows.push(logs::Row {
                status: "bad",
                name: name.clone(),
                path: rel(&dir, &path),
                detail: why,
            }),
        }
    }
    let mut counters = Counters::default();
    let mut cpv_failures = Vec::new();
    if let Err(e) = fetch_missing(
        FetchInput {
            rows: &mut rows,
            dists: &dists,
            opts: &o,
            layouts: &layouts,
            dir: &dir,
            content: content_db.as_mut(),
        },
        err,
        &mut counters,
        &mut cpv_failures,
    ) {
        let _ = writeln!(err, "emirrordist: {e}");
        return crate::EXIT_ERROR;
    }
    let (missing, bad) = (
        rows.iter().filter(|r| r.status == "missing").count(),
        rows.iter().filter(|r| r.status == "bad").count(),
    );
    let unused = unused_files(check::UnusedArgs {
        dir: &dir,
        layouts: &layouts,
        dists: &dists,
        whitelist: &whitelist,
        local: o.distfiles_local.as_deref(),
        content: content_db.as_ref(),
    });

    // The original's mirror action returns 0 across the run; a failed fetch is
    // counted and logged, not reflected in the exit status.
    let mut rc = 0;

    let mut deletion_db = match o.deletion_db.as_deref().map(|p| Db::open(p, dry)) {
        None => None,
        Some(Ok(db)) => Some(db),
        Some(Err(e)) => return fail(err, &e),
    };
    let mut recycle_db = match o.recycle_db.as_deref().map(|p| Db::open(p, dry)) {
        None => None,
        Some(Ok(db)) => Some(db),
        Some(Err(e)) => return fail(err, &e),
    };
    let mut distfiles_db = match o.distfiles_db.as_deref().map(|p| Db::open(p, dry)) {
        None => None,
        Some(Ok(db)) => Some(db),
        Some(Err(e)) => return fail(err, &e),
    };
    // The manifest scan already knows the owner of every distfile, so the
    // cpv map is filled here rather than only on the fetch path.
    if let Some(db) = distfiles_db.as_mut()
        && !dry
    {
        for (name, dist) in &dists {
            db.set(name, &dist.cpv);
        }
        if let Err(e) = db.commit() {
            let _ = writeln!(err, "emirrordist: {e}");
            rc = crate::EXIT_ERROR;
        }
    }

    let outcome = run_deletion(
        DeletionPhase {
            rows: &mut rows,
            unused: &unused,
            dir: &dir,
            o: &o,
            dry,
            deletion_db: &mut deletion_db,
            recycle_db: &mut recycle_db,
            distfiles_db: distfiles_db.as_ref(),
            content_db: &mut content_db,
        },
        err,
    );
    let deleted = outcome.deleted;
    let scheduled = outcome.scheduled;
    if outcome.failed {
        rc = crate::EXIT_ERROR;
    }
    rows.sort_by(|a, b| (&a.name, a.status).cmp(&(&b.name, b.status)));
    for r in &rows {
        show(out, common.output, r);
    }
    summary(
        out,
        common.output,
        [ok_names.len(), missing, bad, unused.len()],
    );

    counters.deleted = deleted.len() as u64;
    counters.scheduled = scheduled as u64;
    if write_reports(
        Report {
            o: &o,
            dry,
            rows: &rows,
            ok_names: &ok_names,
            deleted: &deleted,
            counters: &counters,
            cpv_failures: &cpv_failures,
            distfiles_db: distfiles_db.as_ref(),
            dir: &dir,
        },
        err,
    ) {
        rc = crate::EXIT_ERROR;
    }
    rc
}

/// The inputs of [`run_deletion`]; the databases stay owned by `run`.
struct DeletionPhase<'a> {
    rows: &'a mut Vec<logs::Row>,
    unused: &'a [(String, PathBuf)],
    dir: &'a Path,
    o: &'a opts::Opts,
    dry: bool,
    deletion_db: &'a mut Option<Db>,
    recycle_db: &'a mut Option<Db>,
    distfiles_db: Option<&'a Db>,
    content_db: &'a mut Option<ContentDb>,
}

struct DeletionOutcome {
    deleted: Vec<String>,
    scheduled: usize,
    failed: bool,
}

/// Deletion, recycle expiry, the scheduled log and the database commits.
fn run_deletion(phase: DeletionPhase<'_>, err: &mut dyn Write) -> DeletionOutcome {
    let DeletionPhase {
        rows,
        unused,
        dir,
        o,
        dry,
        deletion_db,
        recycle_db,
        distfiles_db,
        content_db,
    } = phase;
    let mut out = DeletionOutcome {
        deleted: Vec::new(),
        scheduled: 0,
        failed: false,
    };
    match delete_unused(
        DeleteArgs {
            dir,
            unused,
            dry,
            delete: o.delete,
            recycle_dir: o.recycle_dir.as_deref(),
            now: o.now,
            delay: o.deletion_delay,
        },
        deletion_db.as_mut(),
    ) {
        Ok(done) => {
            rows.extend(done.rows);
            out.deleted = done.deleted;
            out.scheduled = done.scheduled;
        }
        Err(e) => {
            let _ = writeln!(err, "emirrordist: {e}");
            out.failed = true;
        }
    }
    if let (Some(rd), Some(db)) = (o.recycle_dir.as_deref(), recycle_db.as_mut())
        && let Err(e) = expire_recycle(rd, db, o.recycle_deletion_delay, dry, o.now)
    {
        let _ = writeln!(err, "emirrordist: {e}");
        out.failed = true;
    }
    if !dry
        && let Some(path) = o.scheduled_deletion_log.as_deref()
        && let Some(db) = deletion_db.as_ref()
    {
        let tracked: Vec<(String, i64)> = db
            .keys()
            .filter_map(|k| {
                db.get(k)
                    .and_then(|v| v.parse().ok())
                    .map(|t| (k.clone(), t))
            })
            .collect();
        let cpv_of = |name: &str| {
            distfiles_db
                .and_then(|db| db.get(name))
                .unwrap_or("unknown")
                .to_string()
        };
        if let Err(e) = write_scheduled_deletion_log(
            path,
            &tracked,
            o.deletion_delay.unwrap_or(0),
            o.now,
            &cpv_of,
        ) {
            let _ = writeln!(err, "emirrordist: {e}");
            out.failed = true;
        }
    }
    if let Some(cdb) = content_db.as_mut() {
        for name in &out.deleted {
            cdb.remove(name);
        }
        if let Err(e) = cdb.commit() {
            let _ = writeln!(err, "emirrordist: {e}");
            out.failed = true;
        }
    }
    for db in [deletion_db.as_ref(), recycle_db.as_ref()] {
        if let Some(db) = db
            && let Err(e) = db.commit()
        {
            let _ = writeln!(err, "emirrordist: {e}");
            out.failed = true;
        }
    }
    out
}

struct Report<'a> {
    o: &'a opts::Opts,
    dry: bool,
    rows: &'a [logs::Row],
    ok_names: &'a [String],
    deleted: &'a [String],
    counters: &'a Counters,
    /// Whole-cpv failure lines (empty file column), already formatted.
    cpv_failures: &'a [String],
    distfiles_db: Option<&'a Db>,
    dir: &'a Path,
}

/// The log files and the `-v` detail; true on a write error.
fn write_reports(r: Report<'_>, err: &mut dyn Write) -> bool {
    let mut failed = false;
    if r.dry {
        if r.o.success_log.is_some() || r.o.failure_log.is_some() || r.o.deletion_log.is_some() {
            let _ = writeln!(err, "emirrordist: a dry run writes no logs");
        }
    } else {
        let cpv_of = |name: &str| {
            r.distfiles_db
                .and_then(|db| db.get(name))
                .map(str::to_string)
        };
        let failure_lines: Vec<String> = r
            .cpv_failures
            .iter()
            .cloned()
            .chain(
                r.rows
                    .iter()
                    .filter(|row| matches!(row.status, "missing" | "bad"))
                    .map(|row| {
                        let msg = if row.detail.is_empty() {
                            row.status
                        } else {
                            &row.detail
                        };
                        log_line(cpv_of(&row.name).as_deref(), &row.name, msg)
                    }),
            )
            .collect();
        let success_lines: Vec<String> = r
            .ok_names
            .iter()
            .map(|n| log_line(cpv_of(n).as_deref(), n, "ok"))
            .collect();
        let deletion_lines: Vec<String> = r
            .deleted
            .iter()
            .map(|n| log_line(cpv_of(n).as_deref(), n, "removed"))
            .collect();
        for (path, lines) in [
            (r.o.success_log.as_deref(), success_lines),
            (r.o.failure_log.as_deref(), failure_lines),
            (r.o.deletion_log.as_deref(), deletion_lines),
        ] {
            if let Some(path) = path
                && let Err(e) = write_lines(path, lines)
            {
                let _ = writeln!(err, "emirrordist: {e}");
                failed = true;
            }
        }
    }
    if r.o.verbose >= 1 {
        for row in r.rows {
            let _ = writeln!(err, "emirrordist: {} {}", row.status, row.name);
        }
        for line in summary_line(r.counters).lines() {
            let _ = writeln!(err, "emirrordist: {line}");
        }
        if r.o.verbose >= 2 {
            for name in r.ok_names {
                let _ = writeln!(err, "emirrordist: ok {name}");
            }
            let _ = writeln!(err, "emirrordist: distfiles {}", r.dir.display());
            let _ = writeln!(err, "emirrordist: repository {}", r.o.repo_name);
        }
    }
    failed
}

/// The layouts of `dir`: from `layout.conf` (or `file`) when there is one,
/// flat otherwise. The first is where a file is expected.
///
/// # Errors
/// The file named with `--layout-conf` is missing, or a structure is not
/// supported.
fn load_layouts(dir: &Path, file: Option<&Path>) -> Result<Vec<Layout>, String> {
    let path = file.map_or_else(|| dir.join("layout.conf"), Path::to_path_buf);
    let text = match fs::read_to_string(&path) {
        Ok(t) => t,
        Err(e) if file.is_none() && e.kind() == std::io::ErrorKind::NotFound => {
            return Ok(vec![Layout::Flat]);
        }
        Err(e) => return Err(format!("{}: {e}", path.display())),
    };
    parse_layouts(&text).map_err(|e| format!("{}: {e}", path.display()))
}

/// The `[structure]` section of a `layout.conf`: `0 = flat`,
/// `1 = filename-hash BLAKE2B 4`. The form `structure = ...` is read as entry 0.
fn parse_layouts(text: &str) -> Result<Vec<Layout>, String> {
    let mut entries: Vec<(u32, Layout)> = Vec::new();
    let mut in_structure = false;
    for line in text.lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') || line.starts_with(';') {
            continue;
        }
        if let Some(sec) = line.strip_prefix('[').and_then(|l| l.strip_suffix(']')) {
            in_structure = sec.trim() == "structure";
            continue;
        }
        let Some((key, value)) = line.split_once(['=', ':']) else {
            continue;
        };
        if !in_structure {
            continue;
        }
        let order = key.trim().parse::<u32>().unwrap_or(0);
        entries.push((order, parse_structure(value.trim())?));
    }
    entries.sort_by_key(|e| e.0);
    if entries.is_empty() {
        return Ok(vec![Layout::Flat]);
    }
    Ok(entries.into_iter().map(|e| e.1).collect())
}

fn parse_structure(value: &str) -> Result<Layout, String> {
    let t: Vec<&str> = value.split_whitespace().collect();
    match t.as_slice() {
        ["flat"] => Ok(Layout::Flat),
        ["filename-hash", algo, cutoffs] => {
            let (algo, digits) = hash_args(algo, cutoffs, value)?;
            Ok(Layout::Hash { algo, digits })
        }
        ["content-hash", algo, cutoffs] => {
            let (algo, digits) = hash_args(algo, cutoffs, value)?;
            Ok(Layout::Content { algo, digits })
        }
        _ => Err(format!("structure {value:?} is not supported")),
    }
}

/// The content digest a content-hash layout wants for this distfile.
fn content_digest(layouts: &[Layout], dist: &check::Dist) -> Option<String> {
    layouts.iter().find_map(|l| match l {
        Layout::Content { algo, .. } => dist
            .hashes
            .iter()
            .find(|(a, _)| a.eq_ignore_ascii_case(algo))
            .map(|(_, h)| format!("{}:{}", algo.to_uppercase(), h.to_lowercase())),
        _ => None,
    })
}

/// A small deterministic random source for the mirror order; `--seed`
/// pins it so a test can assert the order.
struct Lcg(u64);

impl Lcg {
    fn new(seed: u64) -> Lcg {
        Lcg(seed)
    }

    fn pick(&mut self, n: usize) -> usize {
        if n == 0 {
            return 0;
        }
        self.0 = self
            .0
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        ((self.0 >> 33) as usize) % n
    }
}

/// Fetches every missing or bad distfile that has fetchable URIs.
struct FetchInput<'a> {
    rows: &'a mut [logs::Row],
    dists: &'a std::collections::BTreeMap<String, check::Dist>,
    opts: &'a opts::Opts,
    layouts: &'a [Layout],
    dir: &'a Path,
    content: Option<&'a mut ContentDb>,
}

fn fetch_missing(
    input: FetchInput<'_>,
    err: &mut dyn Write,
    counters: &mut Counters,
    cpv_failures: &mut Vec<String>,
) -> Result<(), String> {
    let FetchInput {
        rows,
        dists,
        opts: o,
        layouts,
        dir,
        content,
    } = input;
    let mut content = content;
    if o.dry_run {
        for r in rows
            .iter()
            .filter(|r| matches!(r.status, "missing" | "bad"))
        {
            let _ = writeln!(err, "emirrordist: dry-run: fetch '{}'", r.name);
        }
        return Ok(());
    }
    let seed = o.seed.unwrap_or(o.now as u64);
    let mut rng = Lcg::new(seed);
    let mut jobs = Vec::new();
    let mut failed_cpvs: std::collections::HashSet<String> = Default::default();
    for r in rows.iter() {
        if !matches!(r.status, "missing" | "bad") {
            continue;
        }
        let Some(dist) = dists.get(&r.name) else {
            continue;
        };
        match fetch::plan(dist, &dist.meta, o, &mut |n| rng.pick(n)) {
            Ok(Some(mut p)) => {
                p.dest = layouts[0].path(dir, &r.name, &dist.hashes);
                p.links = layouts[1..]
                    .iter()
                    .map(|l| l.path(dir, &r.name, &dist.hashes))
                    .collect();
                jobs.push(p);
            }
            Ok(None) => {}
            Err(e) => {
                if failed_cpvs.insert(dist.cpv.clone()) {
                    cpv_failures.push(format!("{}\t\tuse_reduce exception {e}\n", dist.cpv));
                }
            }
        }
    }
    // Portage reads RESTRICT once per cpv, before any fetch task is made.
    jobs.retain(|p| !failed_cpvs.contains(&p.cpv));
    jobs.sort_by(|a, b| a.name.cmp(&b.name));
    let results = fetch_all(&jobs, o);
    let by_name: std::collections::BTreeMap<&str, &Result<Counters, String>> =
        results.iter().map(|(n, r)| (n.as_str(), r)).collect();
    for r in rows.iter_mut() {
        match by_name.get(r.name.as_str()) {
            Some(Ok(c)) => {
                counters.added += c.added;
                counters.bytes += c.bytes;
                r.status = "fetched";
                r.detail = String::new();
                if let Some(cdb) = content.as_deref_mut()
                    && let Some(dist) = dists.get(&r.name)
                    && let Some(digest) = content_digest(layouts, dist)
                {
                    cdb.add(&digest, &r.name);
                }
            }
            Some(Err(e)) => {
                counters.failed += 1;
                r.detail = format!("fetch failed: {e}");
                let _ = writeln!(err, "emirrordist: {}: {e}", r.name);
            }
            None if matches!(r.status, "missing" | "bad") => {
                // RESTRICT left nothing to fetch: the original skips it.
                r.status = "skipped";
                r.detail = String::new();
            }
            None => {}
        }
    }
    Ok(())
}

/// Runs [`fetch::fetch_one`] over the jobs, on `--jobs` threads when that
/// helps; results stay in job (name) order.
fn fetch_all(jobs: &[fetch::FetchPlan], o: &opts::Opts) -> Vec<(String, Result<Counters, String>)> {
    let run = |p: &fetch::FetchPlan| {
        let mut c = Counters::default();
        let result = fetch::fetch_one(p, o, &mut c);
        (p.name.clone(), result.map(|()| c))
    };
    let threads = if over_load(o.load_average) { 1 } else { o.jobs };
    if threads <= 1 || jobs.len() < 2 {
        return jobs.iter().map(run).collect();
    }
    let chunk = jobs.len().div_ceil(threads);
    std::thread::scope(|s| {
        jobs.chunks(chunk)
            .map(|c| s.spawn(move || c.iter().map(run).collect::<Vec<_>>()))
            .collect::<Vec<_>>()
            .into_iter()
            .flat_map(|h| h.join().unwrap())
            .collect()
    })
}

/// The directory levels of a hex digest, `digits` characters each.
fn cut_dirs(dir: &Path, hex: &str, digits: &[usize]) -> PathBuf {
    let mut rest = hex.to_string();
    let mut p = dir.to_path_buf();
    for &d in digits {
        let tail = rest.split_off(d.min(rest.len()));
        p.push(&rest);
        rest = tail;
    }
    p
}

/// The `ALGO CUTOFFS` arguments shared by the two hash structures.
fn hash_args(algo: &str, cutoffs: &str, value: &str) -> Result<(String, Vec<usize>), String> {
    let algo = algo.to_uppercase();
    if bytes_hex_digest(b"", &algo).is_none() {
        return Err(format!("unknown hash {algo} in structure {value:?}"));
    }
    let digits = cutoffs
        .split(':')
        .map(|c| match c.parse::<usize>() {
            Ok(n) if n > 0 && n % 4 == 0 => Ok(n / 4),
            _ => Err(format!("bad cutoff {c:?} in structure {value:?}")),
        })
        .collect::<Result<Vec<_>, _>>()?;
    Ok((algo, digits))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn layout_conf_forms() {
        assert_eq!(parse_layouts("").unwrap(), vec![Layout::Flat]);
        let l = parse_layouts("[structure]\n0 = filename-hash BLAKE2B 8:4\n1 = flat\n").unwrap();
        assert_eq!(
            l,
            vec![
                Layout::Hash {
                    algo: "BLAKE2B".into(),
                    digits: vec![2, 1]
                },
                Layout::Flat
            ]
        );
        assert!(parse_layouts("[structure]\n0 = content-hash\n").is_err());
        assert!(parse_layouts("[structure]\n0 = filename-hash BLAKE2B 5\n").is_err());
    }

    #[test]
    fn hashed_path_uses_the_hash_of_the_name() {
        let l = parse_structure("filename-hash SHA1 4:4").unwrap();
        let h = bytes_hex_digest(b"f.tar", "SHA1").unwrap();
        let p = l.path(Path::new("/d"), "f.tar", &[]);
        assert_eq!(
            p,
            PathBuf::from(format!("/d/{}/{}/f.tar", &h[0..1], &h[1..2]))
        );
    }
}
