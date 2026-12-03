//! `qlop`: merge, unmerge and sync history from `emerge.log`.

use std::collections::{BTreeMap, HashSet};
use std::io::Write;

use chrono::{Local, Months, NaiveDate, NaiveDateTime, TimeZone};

use super::args::{self, Parsed};
use super::atom_split::{Split, split_pnv};
use super::emergelog::{self, Invocation, Kind, Log, Op, local_stamp};
use super::format::expand;
use crate::common::{Common, Output};
use crate::json;

const USAGE: &str = "usage: qlop [-ctapHMmuUsElerv] [-d DATE] [-f FILE] [-w FILE] [-F FORMAT] [-q] [atom]...  : emerge log analyser";
const KNOWN: &[&str] = &[
    "c",
    "summary",
    "t",
    "time",
    "a",
    "average",
    "p",
    "predict",
    "H",
    "human",
    "M",
    "machine",
    "m",
    "merge",
    "u",
    "unmerge",
    "U",
    "autoclean",
    "s",
    "sync",
    "E",
    "emerge",
    "e",
    "endtime",
    "l",
    "lastmerge",
    "d",
    "date",
    "f",
    "logfile",
    "w",
    "atoms",
    "F",
    "format",
    "v",
    "verbose",
    "q",
    "quiet",
    "C",
    "nocolor",
    "color",
    "h",
    "help",
    "r",
    "running",
    "now",
];
const WITH_VALUE: &[&str] = &[
    "d", "date", "f", "logfile", "w", "atoms", "F", "format", "now",
];

/// What the options ask for, after the defaults and conflicts are settled.
#[derive(Default)]
struct Mode {
    time: bool,
    average: bool,
    summary: bool,
    predict: bool,
    human: bool,
    machine: bool,
    merge: bool,
    unmerge: bool,
    autoclean: bool,
    sync: bool,
    emerge: bool,
    end: bool,
    last: bool,
    verbose: bool,
    quiet: bool,
}

/// Runs `qlop`; 0 when something was shown, 1 when nothing matched.
pub fn run(common: &Common, argv: &[String], out: &mut dyn Write, err: &mut dyn Write) -> u8 {
    let p = match args::parse(argv, WITH_VALUE) {
        Ok(p) => p,
        Err(e) => return fail(err, &e, crate::EXIT_ERROR),
    };
    if p.has(&["h", "help"]) {
        let _ = writeln!(out, "{USAGE}");
        return 0;
    }
    if let Some(rc) = args::write_version(&p, "qlop", out) {
        return rc;
    }
    if let Some(bad) = p.unknown(KNOWN) {
        return fail(
            err,
            &format!("{bad} is not an option of qlop"),
            crate::EXIT_ERROR,
        );
    }
    let bad_count = |names: &[&str], what: &str| {
        (p.count(names) > 1 && names[0] == "f").then(|| format!("too many {what} options"))
    };
    if let Some(e) = bad_count(&["f", "logfile"], "-f") {
        return fail(err, &e, 1);
    }
    let dates: Vec<&str> = p
        .opts
        .iter()
        .filter(|(n, _)| n == "d" || n == "date")
        .filter_map(|(_, v)| v.as_deref())
        .collect();
    if dates.len() > 2 {
        return fail(err, "too many -d options", 1);
    }
    let mut bounds = Vec::new();
    for d in &dates {
        match parse_date(d) {
            Some(t) => bounds.push(t),
            None => return fail(err, &format!("invalid date: {d}"), 1),
        }
    }
    let mut atoms: Vec<String> = p.pos.clone();
    if let Some(f) = p.value(&["w", "atoms"]) {
        match std::fs::read_to_string(f) {
            Ok(t) => atoms.extend(
                t.lines()
                    .map(str::trim)
                    .filter(|l| !l.is_empty() && !l.starts_with('#'))
                    .map(str::to_string),
            ),
            Err(e) => return fail(err, &format!("Could not open atom file '{f}': {e}"), 2),
        }
    }
    let atoms_given = !atoms.is_empty() || p.has(&["w", "atoms"]);
    let running = p.has(&["r", "running"]);
    let mode = if running {
        running_mode(&p, err)
    } else {
        match settle(&p, atoms_given, !bounds.is_empty(), err) {
            Ok(m) => m,
            Err(e) => return fail(err, &e, 1),
        }
    };
    let quiet = mode.quiet;
    let atoms: Vec<Split> = atoms
        .iter()
        .filter_map(|a| match Split::parse(a) {
            Ok(s) => Some(s),
            Err(_) => {
                if !quiet {
                    let _ = writeln!(err, "qlop: invalid atom: {a}");
                }
                None
            }
        })
        .collect();

    let path = p.value(&["f", "logfile"]).map_or_else(
        || common.root.join("var/log/emerge.log"),
        std::path::PathBuf::from,
    );
    let text = match std::fs::read(&path) {
        Ok(b) => String::from_utf8_lossy(&b).into_owned(),
        Err(e) => {
            return fail(
                err,
                &format!("Could not open logfile '{}': {e}", path.display()),
                2,
            );
        }
    };
    let log = emergelog::parse(&text);
    let fmt = p
        .value(&["F", "format"])
        .map(str::to_string)
        .unwrap_or_else(|| {
            if mode.verbose {
                "%[CATEGORY]%[PF]".into()
            } else {
                "%[CATEGORY]%[PN]".into()
            }
        });
    let mut sink = Sink {
        out,
        json: common.output == Output::Json,
        shown: false,
    };
    if running {
        let now = args::now(&p);
        if let Err(e) = running_view(
            &log,
            RunningArgs {
                mode: &mode,
                fmt: &fmt,
                atoms: &atoms,
                atoms_given,
                now,
                root: &common.root,
                err,
                sink: &mut sink,
            },
        ) {
            return fail(err, &e, crate::EXIT_ERROR);
        }
        return 0;
    }
    let sel = Select {
        atoms: &atoms,
        atoms_given,
        lo: bounds.first().copied(),
        hi: bounds.get(1).copied(),
        window: mode.last.then(|| last_window(&log)),
        mode: &mode,
    };
    let r = if mode.emerge {
        emerge_view(&log, &sel, &fmt, &mut sink)
    } else if mode.predict {
        predict(&log, &sel, &fmt, &mut sink)
    } else if mode.average || mode.summary {
        averages(&log, &sel, &fmt, &mut sink)
    } else {
        rows(&log, &sel, &fmt, &mut sink)
    };
    if let Err(e) = r {
        return fail(err, &e, crate::EXIT_ERROR);
    }
    u8::from(!sink.shown)
}

fn fail(err: &mut dyn Write, msg: &str, rc: u8) -> u8 {
    let _ = writeln!(err, "qlop: {msg}");
    rc
}

/// The options `-r` uses: it skips the default `-slumt` block and drops
/// `-a`/`-p` with a warning, as the original does for `-r`.
// Portage: portage-utils qlop.c, qlop_main
fn running_mode(p: &Parsed, err: &mut dyn Write) -> Mode {
    let mut m = Mode {
        time: p.has(&["t", "time"]),
        average: p.has(&["a", "average"]) || p.has(&["c", "summary"]),
        predict: p.has(&["p", "predict"]),
        human: p.has(&["H", "human"]),
        machine: p.has(&["M", "machine"]),
        verbose: p.has(&["v", "verbose"]),
        quiet: p.has(&["q", "quiet"]),
        ..Mode::default()
    };
    if (m.average || m.predict) && m.time {
        qwarn(
            err,
            m.quiet,
            "-a/-p (or -c) and -t cannot be used together, dropping -t",
        );
        m.time = false;
    }
    if m.average || m.predict {
        qwarn(
            err,
            m.quiet,
            "-a/-p (or -c) and -r cannot be used together, dropping -a/-p",
        );
        m.average = false;
        m.predict = false;
    }
    if m.human && m.machine {
        qwarn(
            err,
            m.quiet,
            "-H and -M cannot be used together, dropping -M",
        );
        m.machine = false;
    }
    m
}

fn qwarn(err: &mut dyn Write, quiet: bool, text: &str) {
    if !quiet {
        let _ = writeln!(err, "qlop: {text}");
    }
}

/// What the running view reads.
struct RunningArgs<'a, 'w> {
    mode: &'a Mode,
    fmt: &'a str,
    atoms: &'a [Split],
    atoms_given: bool,
    now: i64,
    root: &'a std::path::Path,
    err: &'a mut dyn Write,
    sink: &'a mut Sink<'w>,
}

/// `-r`: the unfinished merge starts in the log, joined with the sandbox
/// processes under `<root>/proc`. Rows are newest start first, one per
/// `category/name`, `ETA: unknown`.
// Portage: portage-utils qlop.c, qlop_main (do_running)
fn running_view(log: &Log, a: RunningArgs<'_, '_>) -> Result<(), String> {
    let RunningArgs {
        mode,
        fmt,
        atoms,
        atoms_given,
        now,
        root,
        err,
        sink,
    } = a;
    let probes = crate::running::running_atoms(root);
    let cutoff = now - 10 * 24 * 60 * 60;
    let mut candidates: Vec<&Op> = log
        .ops
        .iter()
        .filter(|o| o.kind == Kind::Merge && o.end.is_none() && o.start >= cutoff)
        .collect();
    match &probes {
        None => qwarn(
            err,
            mode.quiet,
            "/proc doesn't exist, running merges are based on heuristics",
        ),
        Some(v) if v.is_empty() => {
            // The original cannot tell "nothing runs" from "no permission".
            // SAFETY: `geteuid` takes no arguments and returns a plain int.
            if unsafe { libc::geteuid() } != 0 {
                qwarn(
                    err,
                    mode.quiet,
                    "insufficient privileges for full /proc access, running merges are based on heuristics",
                );
            }
        }
        Some(v) => candidates.retain(|o| v.iter().any(|(cat, pf)| probe_matches(o, cat, pf))),
    }
    if atoms_given {
        candidates.retain(|o| atoms.iter().any(|a| name_matches(a, &o.name)));
    }
    let mut seen = HashSet::new();
    for o in candidates.into_iter().rev() {
        let Some((cat, pf)) = o.name.split_once('/') else {
            continue;
        };
        let Some((pn, _, _)) = split_pnv(pf) else {
            continue;
        };
        if !seen.insert(format!("{cat}/{pn}")) {
            continue;
        }
        let name = label(fmt, o)?;
        let elapsed = now - o.start;
        let mut text = format!("{} >>> {name}", mode_stamp(mode, o.start));
        if mode.time {
            text.push_str(&format!(": {}", mode_elapsed(mode, elapsed)));
        }
        text.push_str("...");
        if !o.counter.is_empty() {
            text.push(' ');
            text.push_str(&o.counter);
        }
        text.push_str(" ETA: unknown");
        sink.line(
            &text,
            &[
                ("kind", json::string("running")),
                ("time", o.start.to_string()),
                ("name", json::string(&name)),
                ("elapsed", elapsed.to_string()),
                ("eta", json::string("unknown")),
            ],
        )?;
    }
    Ok(())
}

/// Whether the log's `cat/pf` is the running `cat/pf` by category and name
/// (the probe atom keeps its version, the log match drops it).
fn probe_matches(o: &Op, cat: &str, pf: &str) -> bool {
    let Some((ocat, opf)) = o.name.split_once('/') else {
        return false;
    };
    let Some((opn, _, _)) = split_pnv(opf) else {
        return false;
    };
    ocat == cat && split_pnv(pf).is_some_and(|(pn, _, _)| pn == opn)
}

/// Applies the defaults and drops the options that cannot go together.
fn settle(p: &Parsed, atoms: bool, dated: bool, err: &mut dyn Write) -> Result<Mode, String> {
    let has = |n: &[&str]| p.has(n);
    let mut m = Mode {
        time: has(&["t", "time"]),
        average: has(&["a", "average"]),
        summary: has(&["c", "summary"]),
        predict: has(&["p", "predict"]),
        human: has(&["H", "human"]),
        machine: has(&["M", "machine"]),
        merge: has(&["m", "merge"]),
        unmerge: has(&["u", "unmerge"]),
        autoclean: has(&["U", "autoclean"]),
        sync: has(&["s", "sync"]),
        emerge: has(&["E", "emerge"]),
        end: has(&["e", "endtime"]),
        last: has(&["l", "lastmerge"]),
        verbose: has(&["v", "verbose"]),
        quiet: has(&["q", "quiet"]),
    };
    let mut warn = |m: &Mode, text: &str| {
        if !m.quiet {
            let _ = writeln!(err, "qlop: {text}");
        }
    };
    if m.emerge {
        m.merge = true;
        m.unmerge = true;
        m.autoclean = true;
        m.last = true;
    }
    let any_mode = m.time
        || m.merge
        || m.unmerge
        || m.autoclean
        || m.sync
        || m.average
        || m.predict
        || m.summary;
    if !any_mode {
        m.merge = true;
        m.unmerge = true;
        m.time = true;
        m.sync = !atoms;
        m.last |= !dated;
    }
    m.average |= m.summary;
    if m.average && m.predict {
        warn(&m, "-a and -p cannot be used together, dropping -a");
        m.average = false;
    }
    if (m.average || m.predict || m.summary) && m.time {
        warn(
            &m,
            "-a/-p (or -c) and -t cannot be used together, dropping -t",
        );
        m.time = false;
    }
    if !(m.merge || m.unmerge || m.autoclean || m.sync) {
        m.merge = true;
        m.unmerge = true;
        m.sync = !atoms;
    }
    if m.human && m.machine {
        warn(&m, "-H and -M cannot be used together, dropping -M");
        m.machine = false;
    }
    if m.sync && atoms {
        warn(&m, "-s cannot be used when specifying atoms, dropping -s");
        m.sync = false;
    }
    if m.predict && !atoms {
        return Err("-p requires at least one atom".into());
    }
    if m.last && dated {
        if !m.emerge {
            warn(&m, "-l and -d cannot be used together, dropping -l");
        }
        m.last = false;
    }
    Ok(m)
}

/// The time range of the last `emerge` run that merged or unmerged something.
fn last_window(log: &Log) -> Option<(i64, i64, usize)> {
    let invs = &log.invocations;
    for i in (0..invs.len()).rev() {
        let hi = invs.get(i + 1).map_or(i64::MAX, |n| n.ts);
        let lo = invs[i].ts;
        let did = log
            .ops
            .iter()
            .any(|o| o.kind != Kind::Sync && o.start >= lo && o.start < hi);
        if did {
            return Some((lo, hi, i));
        }
    }
    None
}

/// Which operations are of interest.
struct Select<'a> {
    atoms: &'a [Split],
    atoms_given: bool,
    lo: Option<i64>,
    hi: Option<i64>,
    window: Option<Option<(i64, i64, usize)>>,
    mode: &'a Mode,
}

impl Select<'_> {
    fn wants(&self, o: &Op) -> bool {
        let m = self.mode;
        let kind_ok = match o.kind {
            Kind::Merge => m.merge,
            Kind::Unmerge => m.unmerge,
            Kind::Autoclean => m.autoclean,
            Kind::Sync => m.sync,
        };
        if !kind_ok
            || self.lo.is_some_and(|l| o.start < l)
            || self.hi.is_some_and(|h| o.end.unwrap_or(o.start) > h)
        {
            return false;
        }
        match self.window {
            Some(None) => return false,
            Some(Some((lo, hi, _))) if o.kind != Kind::Sync && !(o.start >= lo && o.start < hi) => {
                return false;
            }
            _ => {}
        }
        o.kind == Kind::Sync
            || !self.atoms_given
            || self.atoms.iter().any(|a| name_matches(a, &o.name))
    }

    fn ops<'l>(&self, log: &'l Log) -> Vec<&'l Op> {
        log.ops
            .iter()
            .filter(|o| o.end.is_some() && self.wants(o))
            .collect()
    }
}

/// Whether the atom `a` names the package `cpv` (`category/pf`).
fn name_matches(a: &Split, cpv: &str) -> bool {
    let Some((cat, pf)) = cpv.split_once('/') else {
        return false;
    };
    let Some((pn, v, r)) = split_pnv(pf) else {
        return false;
    };
    let mut plain = a.clone();
    plain.slot = None;
    plain.subslot = None;
    plain.repo = None;
    if a.pfx.is_empty() && a.sfx.is_empty() {
        let pvr = r.map_or(v.to_string(), |r| format!("{v}-{r}"));
        return a.pn == pn
            && a.category.as_deref().is_none_or(|c| c == cat)
            && a.pvr().is_none_or(|x| x == pvr);
    }
    plain.category.get_or_insert_with(|| cat.to_string());
    portage_dep::match_from_list(&plain.render(), &[cpv]).is_some_and(|m| !m.is_empty())
}

/// How an operation is named in the output.
fn label(fmt: &str, o: &Op) -> Result<String, String> {
    if o.kind == Kind::Sync {
        return Ok(o.name.clone());
    }
    match Split::parse(&o.name) {
        Ok(s) => Ok(expand(fmt, &s)),
        Err(_) => Ok(o.name.clone()),
    }
}

struct Sink<'a> {
    out: &'a mut dyn Write,
    json: bool,
    shown: bool,
}

impl Sink<'_> {
    /// Writes a text line, or the JSON object when `--json` is on.
    fn line(&mut self, text: &str, obj: &[(&str, String)]) -> Result<(), String> {
        self.shown = true;
        let s = if self.json {
            json::object(obj)
        } else {
            text.to_string()
        };
        writeln!(self.out, "{s}").map_err(|e| e.to_string())
    }
}

fn marker(k: Kind) -> &'static str {
    match k {
        Kind::Merge => ">>>",
        Kind::Unmerge | Kind::Autoclean => "<<<",
        Kind::Sync => "***",
    }
}

fn kind_name(k: Kind) -> &'static str {
    match k {
        Kind::Merge => "merge",
        Kind::Unmerge => "unmerge",
        Kind::Autoclean => "autoclean",
        Kind::Sync => "sync",
    }
}

fn mode_elapsed(m: &Mode, s: i64) -> String {
    if m.machine || s < 0 {
        s.to_string()
    } else if m.human {
        human(s)
    } else {
        short(s)
    }
}

/// `3 days, 1 hour, 2 minutes, 5 seconds`, zero parts left out.
fn human(s: i64) -> String {
    let parts = [
        (s / 86400, "day"),
        (s % 86400 / 3600, "hour"),
        (s % 3600 / 60, "minute"),
        (s % 60, "second"),
    ];
    let v: Vec<String> = parts
        .iter()
        .filter(|(n, _)| *n > 0)
        .map(|(n, u)| format!("{n} {u}{}", if *n == 1 { "" } else { "s" }))
        .collect();
    if v.is_empty() {
        "0 seconds".into()
    } else {
        v.join(", ")
    }
}

/// `45s`, `2′28″` or `3144:21:42`.
fn short(s: i64) -> String {
    if s < 60 {
        format!("{s}s")
    } else if s < 3600 {
        format!("{}\u{2032}{:02}\u{2033}", s / 60, s % 60)
    } else {
        format!("{}:{:02}:{:02}", s / 3600, s % 3600 / 60, s % 60)
    }
}

fn mode_stamp(m: &Mode, ts: i64) -> String {
    if m.machine {
        ts.to_string()
    } else {
        local_stamp(ts)
    }
}

/// The plain list: one row per finished operation.
fn rows(log: &Log, sel: &Select, fmt: &str, sink: &mut Sink) -> Result<(), String> {
    let m = sel.mode;
    for o in sel.ops(log) {
        let el = o.elapsed().unwrap_or(0);
        let when = if m.end {
            o.end.unwrap_or(o.start)
        } else {
            o.start
        };
        let name = label(fmt, o)?;
        let mut text = if m.quiet {
            name.clone()
        } else {
            format!("{} {} {name}", mode_stamp(m, when), marker(o.kind))
        };
        if m.time {
            text.push_str(&format!(": {}", mode_elapsed(m, el)));
        }
        sink.line(
            &text,
            &[
                ("kind", json::string(kind_name(o.kind))),
                ("time", when.to_string()),
                ("name", json::string(&name)),
                ("elapsed", el.to_string()),
            ],
        )?;
    }
    Ok(())
}

fn plural(n: usize, word: &str) -> String {
    format!("{n} {word}{}", if n == 1 { "" } else { "s" })
}

/// `-a` and `-c`: the average per package, and the total with `-c`.
fn averages(log: &Log, sel: &Select, fmt: &str, sink: &mut Sink) -> Result<(), String> {
    let m = sel.mode;
    let mut groups: BTreeMap<(u8, String), (i64, usize)> = BTreeMap::new();
    let mut totals = [(0i64, 0usize); 3];
    for o in sel.ops(log) {
        let el = o.elapsed().unwrap_or(0);
        let class = match o.kind {
            Kind::Merge => 0,
            Kind::Unmerge | Kind::Autoclean => 1,
            Kind::Sync => 2,
        };
        let key = if o.kind == Kind::Sync {
            "sync".to_string()
        } else {
            label(fmt, o)?
        };
        let g = groups.entry((class, key)).or_default();
        g.0 += el;
        g.1 += 1;
        totals[class as usize].0 += el;
        totals[class as usize].1 += 1;
    }
    let nouns = ["merge", "unmerge", "sync"];
    let mut sorted: Vec<_> = groups.iter().collect();
    sorted.sort_by_key(|a| sort_key(a.0));
    for ((class, key), (sum, n)) in sorted {
        let avg = sum / *n as i64;
        sink.line(
            &format!(
                "{key}: {} average for {}",
                mode_elapsed(m, avg),
                plural(*n, nouns[*class as usize])
            ),
            &[
                ("kind", json::string("average")),
                ("action", json::string(nouns[*class as usize])),
                ("name", json::string(key)),
                ("average", avg.to_string()),
                ("count", n.to_string()),
            ],
        )?;
    }
    if m.summary && totals.iter().any(|t| t.1 > 0) {
        let sum: i64 = totals.iter().map(|t| t.0).sum();
        let parts: Vec<String> = totals
            .iter()
            .zip(nouns)
            .filter(|(t, _)| t.1 > 0)
            .map(|(t, n)| plural(t.1, n))
            .collect();
        sink.line(
            &format!("total: {} for {}", mode_elapsed(m, sum), parts.join(", ")),
            &[
                ("kind", json::string("total")),
                ("elapsed", sum.to_string()),
                ("merges", totals[0].1.to_string()),
                ("unmerges", totals[1].1.to_string()),
                ("syncs", totals[2].1.to_string()),
            ],
        )?;
    }
    Ok(())
}

/// Orders averages: merges first, names without regard to case, newer versions first.
fn sort_key(k: &(u8, String)) -> impl Ord + use<> {
    let s = Split::parse(&k.1).ok();
    let name = s.as_ref().map_or(k.1.to_lowercase(), |s| {
        format!("{}/{}", s.category.clone().unwrap_or_default(), s.pn).to_lowercase()
    });
    let ver = s.and_then(|s| s.pvr()).unwrap_or_default();
    (k.0, name, std::cmp::Reverse(VersionKey(ver)))
}

/// A version string ordered by the PMS rules.
#[derive(PartialEq, Eq)]
struct VersionKey(String);

impl Ord for VersionKey {
    fn cmp(&self, o: &Self) -> std::cmp::Ordering {
        portage_versions::vercmp(&self.0, &o.0).unwrap_or(0).cmp(&0)
    }
}

impl PartialOrd for VersionKey {
    fn partial_cmp(&self, o: &Self) -> Option<std::cmp::Ordering> {
        Some(self.cmp(o))
    }
}

/// `-p`: the time a merge of each atom is expected to take.
fn predict(log: &Log, sel: &Select, fmt: &str, sink: &mut Sink) -> Result<(), String> {
    let m = sel.mode;
    // Average per full version, oldest first.
    let mut hist: BTreeMap<String, (i64, usize)> = BTreeMap::new();
    for o in log
        .ops
        .iter()
        .filter(|o| o.kind == Kind::Merge && o.end.is_some())
    {
        if sel.lo.is_some_and(|l| o.start < l)
            || sel.hi.is_some_and(|h| o.end.unwrap_or(o.start) > h)
        {
            continue;
        }
        let g = hist.entry(o.name.clone()).or_default();
        g.0 += o.elapsed().unwrap_or(0);
        g.1 += 1;
    }
    let mut done: Vec<String> = Vec::new();
    for a in sel.atoms {
        let mut hs: Vec<(String, String, i64)> = hist
            .iter()
            .filter(|(cpv, _)| {
                let mut bare = a.clone();
                bare.pfx.clear();
                bare.sfx.clear();
                bare.pv = None;
                bare.pr = None;
                name_matches(&bare, cpv)
            })
            .filter_map(|(cpv, (s, n))| {
                let (_, pf) = cpv.split_once('/')?;
                let (_, v, r) = split_pnv(pf)?;
                let full = r.map_or(v.to_string(), |r| format!("{v}-{r}"));
                Some((v.to_string(), full, s / *n as i64))
            })
            .collect();
        hs.sort_by(|x, y| portage_versions::vercmp(&x.1, &y.1).unwrap_or(0).cmp(&0));
        let want = a.pv.as_deref();
        if let Some(w) = want {
            hs.retain(|h| portage_versions::vercmp(&h.0, w).is_none_or(|c| c <= 0));
        }
        let exact: Option<i64> = want.and_then(|w| {
            let same: Vec<_> = hs.iter().filter(|h| h.0 == w).collect();
            same.iter()
                .find(|h| Some(h.1.as_str()) == a.pvr().as_deref())
                .or(same.last())
                .map(|h| h.2)
        });
        let guess = exact.or_else(|| match hs.as_slice() {
            [] => None,
            [only] => Some(only.2),
            [.., prev, newest] => Some(newest.2 + (newest.2 - prev.2)),
        });
        let Some(g) = guess else { continue };
        let mut shown = Split::parse(&a.render()).map_err(|e| e.to_string())?;
        shown.pfx.clear();
        shown.sfx.clear();
        let name = expand(fmt, &shown);
        if done.contains(&name) {
            continue;
        }
        done.push(name.clone());
        sink.line(
            &format!("{name}: prediction {}", mode_elapsed(m, g)),
            &[
                ("kind", json::string("prediction")),
                ("name", json::string(&name)),
                ("prediction", g.to_string()),
            ],
        )?;
    }
    Ok(())
}

/// `-E`: the last emerge run as emerge itself would have listed it.
fn emerge_view(log: &Log, sel: &Select, fmt: &str, sink: &mut Sink) -> Result<(), String> {
    let m = sel.mode;
    if let (true, Some(Some((_, _, i)))) = (m.verbose, sel.window) {
        let inv: &Invocation = &log.invocations[i];
        sink.line(
            &format!("emerge {}", fold_options(&inv.args)),
            &[
                ("kind", json::string("emerge")),
                ("args", json::string(&inv.args)),
            ],
        )?;
    }
    for o in log.ops.iter().filter(|o| sel.wants(o)) {
        let el = o.elapsed();
        let (status, shown, old) = match o.kind {
            Kind::Merge if el.is_some() => merge_status(log, o),
            Kind::Unmerge if el.is_some() => ("D    ", o.name.clone(), None),
            _ => continue,
        };
        let mut text = if m.quiet {
            label(fmt, o)?
        } else {
            format!("{status}{shown}")
        };
        if let Some(old) = old.as_ref().filter(|_| !m.quiet) {
            text.push_str(&format!(" [{old}]"));
        }
        if m.time {
            text.push_str(&format!(": {}", mode_elapsed(m, el.unwrap_or(0))));
        }
        sink.line(
            &text,
            &[
                ("kind", json::string("emerge")),
                ("status", json::string(status.trim())),
                ("name", json::string(&shown)),
                ("old", json::opt(old.as_deref())),
                ("elapsed", el.map_or("null".into(), |e| e.to_string())),
            ],
        )?;
    }
    Ok(())
}

/// New, reinstall, upgrade or downgrade, from the autoclean seen during the merge.
fn merge_status(log: &Log, merge: &Op) -> (&'static str, String, Option<String>) {
    let split = |n: &str| {
        let (cat, pf) = n.split_once('/')?;
        let (pn, v, r) = split_pnv(pf)?;
        Some((
            format!("{cat}/{pn}"),
            r.map_or(v.to_string(), |r| format!("{v}-{r}")),
        ))
    };
    let new = split(&merge.name);
    let old = new.as_ref().and_then(|(cp, _)| {
        log.ops
            .iter()
            .filter(|o| o.kind == Kind::Autoclean)
            .filter(|o| o.start >= merge.start && merge.end.is_none_or(|e| o.start <= e))
            .filter_map(|o| split(&o.name))
            .find(|(c, _)| c == cp)
    });
    match (new, old) {
        (Some((_, nv)), Some((_, ov))) => {
            let c = portage_versions::vercmp(&nv, &ov).unwrap_or(0);
            let st = match c.cmp(&0) {
                std::cmp::Ordering::Equal => " R   ",
                std::cmp::Ordering::Greater => "  U  ",
                std::cmp::Ordering::Less => "  UD ",
            };
            (st, merge.name.clone(), (c != 0).then_some(ov))
        }
        _ => ("N    ", merge.name.clone(), None),
    }
}

/// The long options emerge has short forms for, written short.
fn fold_options(args: &str) -> String {
    args.split(' ')
        .map(|t| match t {
            "--ask" => "-a",
            "--verbose" => "-v",
            "--oneshot" => "-1",
            "--deep" => "-D",
            "--update" => "-u",
            "--depclean" => "-c",
            "--clean" => "-C",
            o => o,
        })
        .collect::<Vec<_>>()
        .join(" ")
}

/// A date given to `-d`, as epoch seconds.
fn parse_date(s: &str) -> Option<i64> {
    let s = s.trim();
    let now = Local::now();
    match s {
        "today" => return Some(now.timestamp() - 86400),
        "yesterday" => return Some(now.timestamp() - 2 * 86400),
        _ => {}
    }
    if let Some(e) = s.strip_prefix('@') {
        return e.parse().ok();
    }
    if !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit()) {
        return s.parse().ok();
    }
    let local = |n: NaiveDateTime| {
        Local
            .from_local_datetime(&n)
            .earliest()
            .map(|d| d.timestamp())
    };
    if let Some((f, v)) = s.split_once('|') {
        return NaiveDateTime::parse_from_str(v, f)
            .ok()
            .or_else(|| {
                NaiveDate::parse_from_str(v, f)
                    .ok()
                    .and_then(|d| d.and_hms_opt(0, 0, 0))
            })
            .and_then(local);
    }
    if let Ok(d) = NaiveDateTime::parse_from_str(s, "%Y-%m-%dT%H:%M:%S") {
        return local(d);
    }
    if let Ok(d) = NaiveDate::parse_from_str(s, "%Y-%m-%d") {
        return d.and_hms_opt(0, 0, 0).and_then(local);
    }
    let mut w = s.split_whitespace();
    let n: u32 = w.next()?.parse().ok()?;
    let unit = w.next()?.trim_end_matches('s');
    if !matches!(w.next(), None | Some("ago")) || w.next().is_some() {
        return None;
    }
    let secs = i64::from(n) * 86400;
    match unit {
        "day" => Some(now.timestamp() - secs),
        "week" => Some(now.timestamp() - 7 * secs),
        "month" => now
            .checked_sub_months(Months::new(n))
            .map(|d| d.timestamp()),
        "year" => now
            .checked_sub_months(Months::new(n.checked_mul(12)?))
            .map(|d| d.timestamp()),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn elapsed_styles() {
        assert_eq!(short(45), "45s");
        assert_eq!(short(148), "2\u{2032}28\u{2033}");
        assert_eq!(short(3144 * 3600 + 21 * 60 + 42), "3144:21:42");
        assert_eq!(human(202), "3 minutes, 22 seconds");
        assert_eq!(human(90061), "1 day, 1 hour, 1 minute, 1 second");
        assert_eq!(human(0), "0 seconds");
    }

    #[test]
    fn dates() {
        assert_eq!(parse_date("1740264416"), Some(1740264416));
        assert_eq!(parse_date("@5"), Some(5));
        assert!(parse_date("2025-02-22").is_some());
        assert!(parse_date("3 days ago").is_some());
        assert!(parse_date("2 months").is_some());
        assert!(parse_date("bogus").is_none());
        assert!(parse_date("3 fortnights").is_none());
    }

    #[test]
    fn atoms_match_names_and_versions() {
        let a = |s: &str| Split::parse(s).unwrap();
        assert!(name_matches(&a("gcc"), "sys-devel/gcc-13.2.0"));
        assert!(!name_matches(&a("gcc"), "sys-devel/gcc-config-2"));
        assert!(name_matches(
            &a("sys-devel/gcc-13.2.0"),
            "sys-devel/gcc-13.2.0"
        ));
        assert!(!name_matches(
            &a("sys-devel/gcc-13.2.0"),
            "sys-devel/gcc-14.1.0"
        ));
        assert!(name_matches(&a(">=gcc-13"), "sys-devel/gcc-14.1.0"));
    }
}
