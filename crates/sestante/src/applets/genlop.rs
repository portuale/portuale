//! `genlop`: the merge, unmerge and sync history from `emerge.log`,
//! plus the running merge (`-c`), per-package info (`-i`) and pending-merge
//! prediction (`-p`).

use std::io::{IsTerminal, Read, Write};

use chrono::{DateTime, Duration, Local, Months, NaiveDate, NaiveTime, TimeZone, Utc};
use regex::{Regex, RegexBuilder, escape};

use super::args::{self, Parsed};
use super::emergelog::{self, Kind, Op};
use crate::common::{Common, Output};
use crate::json;

const USAGE: &str = "usage: genlop [-c] [-e] [-f LOGFILE]... [-g] [-i] [-l] [-p] [-q] [-r] [-s|-S] [-t] [-u] [-n] [--date DATE [--date DATE]] [category/package]...";
const KNOWN: &[&str] = &[
    "c", "current", "h", "?", "help", "t", "time", "u", "unmerge", "n", "nocolor", "l", "list",
    "s", "search", "S", "g", "gmt", "e", "r", "rsync", "f", "v", "version", "i", "info", "p",
    "pretend", "q",
];
const VERSION: &str = "genlop (sestante), behaviour of genlop 0.30.12";
/// `(from, to)` in epoch seconds.
type Range = (i64, i64);
const STAMP: &str = "%a %b %e %H:%M:%S %Y";

/// Runs `genlop`; 0 when something was shown, 1 when nothing matched.
pub fn run(common: &Common, argv: &[String], out: &mut dyn Write, err: &mut dyn Write) -> u8 {
    match run_inner(common, argv, out, err) {
        Ok(true) => 0,
        Ok(false) => 1,
        Err(Stop::Done) => 0,
        Err(Stop::Fail(e)) => {
            let _ = writeln!(err, "genlop: {e}");
            crate::EXIT_ERROR
        }
    }
}

enum Stop {
    /// Help or version was shown.
    Done,
    Fail(String),
}

impl From<String> for Stop {
    fn from(e: String) -> Self {
        Stop::Fail(e)
    }
}

/// The options that change what is listed and how.
struct Opts {
    gmt: bool,
    list: bool,
    unmerge: bool,
    time: bool,
    search: bool,
    sensitive: bool,
    json: bool,
    info: bool,
    /// Whether the history rows are shown: with `-i` they stay hidden
    /// unless the history is asked for too, as in the original.
    rows: bool,
    range: Option<Range>,
}

fn run_inner(
    common: &Common,
    argv: &[String],
    out: &mut dyn Write,
    err: &mut dyn Write,
) -> Result<bool, Stop> {
    let (rest, range) = split_dates(argv, Local::now())?;
    let p = args::parse(&rest, &["f"])?;
    if p.has(&["h", "?", "help"]) {
        let _ = writeln!(out, "{USAGE}");
        return Err(Stop::Done);
    }
    if p.has(&["v", "version"]) {
        let _ = writeln!(out, "{VERSION}");
        return Err(Stop::Done);
    }
    if let Some(bad) = p.unknown(KNOWN) {
        return Err(Stop::Fail(format!("{bad} is not an option of genlop")));
    }
    // `-q` is obsolete: parsed above, ignored.
    let info = p.has(&["i", "info"]);
    let o = Opts {
        gmt: p.has(&["g", "gmt"]),
        list: p.has(&["l", "list"]),
        unmerge: p.has(&["u", "unmerge"]),
        time: p.has(&["t", "time"]),
        search: p.has(&["s", "search"]),
        sensitive: p.has(&["S"]),
        json: common.output == Output::Json,
        info,
        rows: !info || p.has(&["t", "time"]) || p.has(&["l", "list"]) || p.has(&["e"]),
        range,
    };
    let rsync = p.has(&["r", "rsync"]);
    let files: Vec<&str> = p
        .opts
        .iter()
        .filter(|(n, _)| n == "f")
        .filter_map(|(_, v)| v.as_deref())
        .collect();
    let texts = read_logs(common, &files, &mut *out, &o)?;
    if rsync {
        return Ok(show_syncs(&texts, &o, out));
    }
    // Like the original, `-p` wins over `-c`, and both win over the listing.
    if p.has(&["p", "pretend"]) {
        return Ok(show_pretend(&texts, &p, &o, out, err));
    }
    if p.has(&["c", "current"]) {
        return Ok(show_current(common, &texts, &o, out, err));
    }
    if p.pos.is_empty() && !o.list && !o.unmerge {
        return Err(Stop::Fail(USAGE.to_string()));
    }
    let mut ops = Vec::new();
    for t in &texts {
        ops.extend(emergelog::parse(t).ops);
    }
    let items = events(&ops, &o);
    if o.list || o.unmerge {
        let ms = matchers(&p.pos, &o)?;
        Ok(show_pass(&items, &ms, None, &o, out))
    } else {
        let mut shown = false;
        for arg in &p.pos {
            let m = vec![Matcher::new(arg, &o)?];
            if show_pass(&items, &m, Some(arg), &o, out) {
                shown = true;
                if o.info {
                    show_info(
                        &Info {
                            arg,
                            m: &m,
                            items: &items,
                            ops: &ops,
                            common,
                            o: &o,
                        },
                        out,
                    );
                }
            } else {
                let _ = writeln!(err, "!!! Error: no merge found for '{arg}'");
            }
        }
        Ok(shown)
    }
}

/// Reads the log files, oldest first; with no `-f`, the log under the root.
fn read_logs(
    common: &Common,
    files: &[&str],
    out: &mut dyn Write,
    o: &Opts,
) -> Result<Vec<String>, String> {
    let default = common.root.join("var/log/emerge.log");
    let paths: Vec<&std::path::Path> = if files.is_empty() {
        vec![default.as_path()]
    } else {
        files.iter().map(std::path::Path::new).collect()
    };
    let mut texts = Vec::new();
    for path in paths {
        let bytes =
            std::fs::read(path).map_err(|e| format!("cannot read {}: {e}", path.display()))?;
        if !files.is_empty() && !o.json {
            let _ = writeln!(out, "using logfile {}", path.display());
        }
        texts.push(String::from_utf8_lossy(&bytes).into_owned());
    }
    // Several files: the one that starts first goes first.
    texts.sort_by_key(|t| first_stamp(t));
    Ok(texts)
}

fn first_stamp(text: &str) -> i64 {
    text.lines()
        .next()
        .and_then(|l| l.split(':').next())
        .and_then(|s| s.trim().parse().ok())
        .unwrap_or(0)
}

/// One thing the history shows.
struct Event<'a> {
    at: i64,
    merge: bool,
    op: &'a Op,
}

/// The finished merges and unmerges inside the date range, by time.
fn events<'a>(ops: &'a [Op], o: &Opts) -> Vec<Event<'a>> {
    let mut v: Vec<Event> = ops
        .iter()
        .filter_map(|op| {
            let at = op.end?;
            let merge = match op.kind {
                Kind::Merge => true,
                Kind::Unmerge | Kind::Autoclean => false,
                Kind::Sync => return None,
            };
            let inside = o.range.is_none_or(|(a, b)| at >= a && at <= b);
            inside.then_some(Event { at, merge, op })
        })
        .collect();
    // At one second the cleaning inside a merge is logged before the merge ends.
    v.sort_by_key(|e| (e.at, e.merge, e.op.start));
    v
}

fn matchers(targets: &[String], o: &Opts) -> Result<Vec<Matcher>, String> {
    targets.iter().map(|t| Matcher::new(t, o)).collect()
}

/// One package argument turned into a pattern over `category/pf`.
struct Matcher {
    merge: Regex,
    unmerge: Regex,
}

impl Matcher {
    fn new(arg: &str, o: &Opts) -> Result<Self, String> {
        let ver = "(-[0-9]{1,7}.*?)";
        let core = if o.search {
            match arg.strip_prefix('=') {
                Some(r) => format!("(.*{r})(.*?)"),
                None => format!("(.*{arg}.*?){ver}"),
            }
        } else if arg.ends_with('/') {
            format!("({}.*?){ver}", escape(arg))
        } else if let Some((cat, rest)) = arg.split_once('/') {
            let cat = escape(cat.trim_start_matches('='));
            let split = rest
                .match_indices('-')
                .map(|(i, _)| i)
                .find(|&i| i > 0 && rest[i + 1..].starts_with(|c: char| c.is_ascii_digit()));
            match split {
                Some(i) => format!("({cat}/{})({})", escape(&rest[..i]), escape(&rest[i..])),
                None => format!("({cat}/{}){ver}", escape(rest)),
            }
        } else {
            format!("(.*?/{}){ver}", escape(arg))
        };
        let build = |p: String| {
            RegexBuilder::new(&p)
                .case_insensitive(!o.sensitive)
                .build()
                .map_err(|e| format!("invalid pattern '{arg}': {e}"))
        };
        Ok(Matcher {
            merge: build(format!("^(?:{core})$"))?,
            unmerge: build(format!("^(?:{core})"))?,
        })
    }

    /// The part of `cpv` the first group matched, for a merge.
    fn merge_head<'a>(&self, cpv: &'a str) -> Option<&'a str> {
        self.merge
            .captures(cpv)
            .and_then(|c| c.get(1))
            .map(|m| m.as_str())
    }
}

fn matches(ms: &[Matcher], e: &Event) -> bool {
    ms.is_empty()
        || ms.iter().any(|m| {
            if e.merge {
                m.merge.is_match(&e.op.name)
            } else {
                m.unmerge.is_match(&e.op.name)
            }
        })
}

/// Shows the events that match; `arg` is the package argument of a name
/// search and gives the header. With `rows` off only the header is shown,
/// for `-i` without the history options. Returns whether anything matched.
fn show_pass(
    items: &[Event],
    ms: &[Matcher],
    arg: Option<&String>,
    o: &Opts,
    out: &mut dyn Write,
) -> bool {
    let listing = arg.is_none();
    // `-u` alone lists unmerges only; `-l` adds the merges.
    let want_merge = !o.unmerge || o.list || !listing;
    let want_unmerge = o.unmerge && listing;
    let mut matched = false;
    for e in items {
        if (e.merge && !want_merge) || (!e.merge && !want_unmerge) || !matches(ms, e) {
            continue;
        }
        if !matched && !o.json {
            let head = match arg {
                Some(a) if !o.search && !a.ends_with('/') => {
                    ms[0].merge_head(&e.op.name).unwrap_or(a).to_string()
                }
                Some(a) if !o.search => a.clone(),
                _ => format!("{}:", header(o)),
            };
            let _ = write!(out, " * {head}\n\n");
        }
        matched = true;
        if o.rows {
            write_event(e, o, out);
        }
    }
    matched
}

fn header(o: &Opts) -> &'static str {
    match (o.search, o.list, o.unmerge) {
        (true, ..) => "matches found",
        (_, true, true) => "packages merged and unmerged",
        (_, true, false) => "packages merged",
        _ => "packages unmerged",
    }
}

fn write_event(e: &Event, o: &Opts, out: &mut dyn Write) {
    let secs = e.op.elapsed().filter(|s| *s > 0);
    if o.json {
        let mut f = vec![
            (
                "event",
                json::string(if e.merge { "merge" } else { "unmerge" }),
            ),
            ("timestamp", e.at.to_string()),
            ("time", json::string(&iso(e.at, o.gmt))),
            ("package", json::string(&e.op.name)),
        ];
        if e.merge {
            f.push((
                "merge_seconds",
                secs.map_or("null".into(), |s| s.to_string()),
            ));
        }
        let _ = writeln!(out, "{}", json::object(&f));
        return;
    }
    let arrow = if e.merge { ">>>" } else { "<<<" };
    let _ = writeln!(out, "     {} {arrow} {}", stamp(e.at, o.gmt), e.op.name);
    if o.time && e.merge {
        match secs {
            Some(s) => {
                let _ = write!(out, "       merge time: {}\n\n", span(s));
            }
            None => {
                let _ = write!(out, "       merge time: log error; merge time unknown.\n\n");
            }
        }
    }
}

/// `-r`: the syncs and git pulls, one per line.
fn show_syncs(texts: &[String], o: &Opts, out: &mut dyn Write) -> bool {
    let mut shown = false;
    for line in texts.iter().flat_map(|t| t.lines()) {
        let Some((ts, rest)) = line.split_once(':') else {
            continue;
        };
        let Ok(ts) = ts.trim().parse::<i64>() else {
            continue;
        };
        let what = if rest.starts_with(" === Sync completed") {
            "rsync'ed at"
        } else if rest.starts_with(" >>> Git pull in ") && rest.ends_with("successful") {
            "Git pulled at"
        } else {
            continue;
        };
        if o.range.is_some_and(|(a, b)| ts < a || ts > b) {
            continue;
        }
        shown = true;
        if o.json {
            let f = [
                ("event", json::string("sync")),
                ("timestamp", ts.to_string()),
                ("time", json::string(&iso(ts, o.gmt))),
            ];
            let _ = writeln!(out, "{}", json::object(&f));
        } else {
            let _ = writeln!(out, "     {what} >>> {}", stamp(ts, o.gmt));
        }
    }
    shown
}

/// `Sun Jun  1 00:03:10 2025`, local time or UTC.
fn stamp(ts: i64, gmt: bool) -> String {
    if gmt {
        Utc.timestamp_opt(ts, 0)
            .single()
            .map_or_else(|| ts.to_string(), |d| d.format(STAMP).to_string())
    } else {
        Local
            .timestamp_opt(ts, 0)
            .single()
            .map_or_else(|| ts.to_string(), |d| d.format(STAMP).to_string())
    }
}

fn iso(ts: i64, gmt: bool) -> String {
    if gmt {
        Utc.timestamp_opt(ts, 0).single().map_or_else(
            || ts.to_string(),
            |d| d.format("%Y-%m-%dT%H:%M:%SZ").to_string(),
        )
    } else {
        emergelog::local_stamp(ts)
    }
}

/// `1 day, 2 hours, 3 minutes and 4 seconds`, without the full stop.
fn words(secs: i64) -> String {
    let parts = [
        (secs / 86400, "day"),
        (secs / 3600 % 24, "hour"),
        (secs / 60 % 60, "minute"),
        (secs % 60, "second"),
    ];
    let mut s = String::new();
    let last = parts.iter().rposition(|(n, _)| *n > 0);
    let mut seen = false;
    for (i, (n, unit)) in parts.iter().enumerate() {
        if *n == 0 {
            continue;
        }
        if seen {
            s.push_str(if Some(i) == last { " and " } else { ", " });
        }
        seen = true;
        s.push_str(&format!("{n} {unit}{}", if *n > 1 { "s" } else { "" }));
    }
    s
}

/// `words` with the full stop, for the merge-time line.
fn span(secs: i64) -> String {
    let mut s = words(secs);
    s.push('.');
    s
}

/// A live duration the way genlop words it: under a minute is
/// `less than a minute`, not a second count.
fn live_words(secs: i64) -> String {
    if secs > 0 && secs < 60 {
        "less than a minute".to_string()
    } else {
        words(secs)
    }
}

/// Takes every `--date` and the words that form its date off `argv`.
/// Returns what is left and the `(from, to)` range in epoch seconds.
fn split_dates(
    argv: &[String],
    now: DateTime<Local>,
) -> Result<(Vec<String>, Option<Range>), String> {
    let mut rest = Vec::new();
    let mut dates: Vec<i64> = Vec::new();
    let mut i = 0;
    while i < argv.len() {
        let a = &argv[i];
        i += 1;
        let inline = a.strip_prefix("--date=");
        if a != "--date" && inline.is_none() {
            rest.push(a.clone());
            continue;
        }
        let words: Vec<&str> = if let Some(v) = inline {
            v.split_whitespace().collect()
        } else {
            let avail = argv[i..]
                .iter()
                .take(6)
                .take_while(|w| !w.starts_with('-'))
                .count();
            let k = (1..=avail)
                .rev()
                .find(|&k| {
                    let w: Vec<&str> = argv[i..i + k].iter().map(String::as_str).collect();
                    parse_date(&w, now).is_some()
                })
                .unwrap_or(0);
            i += k;
            argv[i - k..i].iter().map(String::as_str).collect()
        };
        let ts = parse_date(&words, now)
            .ok_or("invalid date format (try yyyy-mm-dd or '3 days ago')".to_string())?;
        dates.push(ts);
    }
    let range = match dates.as_slice() {
        [] => None,
        [a] if *a > now.timestamp() => return Err("the date is in the future".to_string()),
        [a] => Some((*a, now.timestamp())),
        [a, b] => Some((*a.min(b), *a.max(b))),
        _ => return Err("too many --date arguments".to_string()),
    };
    Ok((rest, range))
}

/// A date as words: `now`, `today`, `yesterday`, `N units ago`,
/// `YYYY-MM-DD`, `YYYYMMDD`, `MM/DD/YYYY`, `Nov 15 2023`, each with an
/// optional `HH:MM[:SS]`. A date without a time is local midnight.
fn parse_date(words: &[&str], now: DateTime<Local>) -> Option<i64> {
    let w: Vec<String> = words.iter().map(|s| s.to_lowercase()).collect();
    let midnight = |d: NaiveDate| local(d, NaiveTime::MIN);
    match w.iter().map(String::as_str).collect::<Vec<_>>().as_slice() {
        ["now"] => return Some(now.timestamp()),
        ["today"] => return midnight(now.date_naive()),
        ["yesterday"] => return midnight(now.date_naive().pred_opt()?),
        ["tomorrow"] => return midnight(now.date_naive().succ_opt()?),
        [n, unit, "ago"] => return ago(n.parse().ok()?, unit, now),
        _ => {}
    }
    let (time, day) = match w.last() {
        Some(t) if t.contains(':') && w.len() > 1 => (parse_time(t)?, &w[..w.len() - 1]),
        _ => (NaiveTime::MIN, &w[..]),
    };
    let (day, time) = match day {
        [one] if one.contains('t') && time == NaiveTime::MIN => {
            let (d, t) = one.split_once('t')?;
            (vec![d.to_string()], parse_time(t)?)
        }
        _ => (day.to_vec(), time),
    };
    local(parse_day(&day)?, time)
}

fn parse_time(t: &str) -> Option<NaiveTime> {
    let mut it = t.split(':').map(|x| x.parse::<u32>().ok());
    let (h, m) = (it.next()??, it.next()??);
    let s = it.next().unwrap_or(Some(0))?;
    NaiveTime::from_hms_opt(h, m, s)
}

fn parse_day(day: &[String]) -> Option<NaiveDate> {
    let num = |s: &str| s.trim_end_matches(',').parse::<u32>().ok();
    match day {
        [one] => {
            if let Some((y, rest)) = one.split_once('-').or_else(|| one.split_once('/')) {
                let (a, b) = rest.split_once(['-', '/'])?;
                return if y.len() == 4 {
                    NaiveDate::from_ymd_opt(y.parse().ok()?, num(a)?, num(b)?)
                } else {
                    NaiveDate::from_ymd_opt(b.parse().ok()?, num(y)?, num(a)?)
                };
            }
            if one.len() == 8 && one.bytes().all(|b| b.is_ascii_digit()) {
                return NaiveDate::from_ymd_opt(
                    one[..4].parse().ok()?,
                    one[4..6].parse().ok()?,
                    one[6..].parse().ok()?,
                );
            }
            None
        }
        [a, b, y] => {
            let year = y.parse().ok()?;
            match (month(a), month(b)) {
                (Some(m), None) => NaiveDate::from_ymd_opt(year, m, num(b)?),
                (None, Some(m)) => NaiveDate::from_ymd_opt(year, m, num(a)?),
                _ => None,
            }
        }
        _ => None,
    }
}

fn month(name: &str) -> Option<u32> {
    const M: [&str; 12] = [
        "jan", "feb", "mar", "apr", "may", "jun", "jul", "aug", "sep", "oct", "nov", "dec",
    ];
    let n = name.trim_end_matches(',');
    (n.len() >= 3)
        .then(|| M.iter().position(|m| n.starts_with(m)))
        .flatten()
        .map(|i| i as u32 + 1)
}

fn local(d: NaiveDate, t: NaiveTime) -> Option<i64> {
    Local
        .from_local_datetime(&d.and_time(t))
        .earliest()
        .map(|d| d.timestamp())
}

fn ago(n: i64, unit: &str, now: DateTime<Local>) -> Option<i64> {
    let unit = unit.strip_suffix('s').unwrap_or(unit);
    let months = |m: i64| {
        let m = Months::new(u32::try_from(m).ok()?);
        now.checked_sub_months(m).map(|d| d.timestamp())
    };
    let secs = |s: i64| Some(now.timestamp() - s);
    match unit {
        "sec" | "second" => secs(n),
        "min" | "minute" => secs(n * 60),
        "hour" => secs(n * 3600),
        "day" => now
            .checked_sub_signed(Duration::days(n))
            .map(|d| d.timestamp()),
        "week" => now
            .checked_sub_signed(Duration::weeks(n))
            .map(|d| d.timestamp()),
        "month" => months(n),
        "year" => months(n * 12),
        _ => None,
    }
}

/// Whether the merge `op` is of `pn`, in `cat` when given.
fn same_pkg(op: &Op, cat: Option<&str>, pn: &str) -> bool {
    let Some((ocat, opf)) = op.name.split_once('/') else {
        return false;
    };
    if cat.is_some_and(|c| c != ocat) {
        return false;
    }
    op_pn(opf) == pn
}

/// The package name of `category/pf`, cut at the first `-digit`.
fn op_pn(pf: &str) -> &str {
    ver_split(pf).map_or(pf, |(pn, _)| pn)
}

/// Splits `name-version` at the first `-digit`, like the name matcher.
fn ver_split(s: &str) -> Option<(&str, &str)> {
    s.match_indices('-')
        .map(|(i, _)| i)
        .find(|&i| i > 0 && s[i + 1..].starts_with(|c: char| c.is_ascii_digit()))
        .map(|i| (&s[..i], &s[i + 1..]))
}

/// `(cat, pn)` from a `-p` argument; the version, when given, is dropped so
/// the whole history of the package counts.
fn split_target(arg: &str) -> (Option<String>, String) {
    match arg.split_once('/') {
        Some((cat, rest)) => match ver_split(rest) {
            Some((pn, _)) => (Some(cat.to_string()), pn.to_string()),
            None => (Some(cat.to_string()), rest.to_string()),
        },
        None => match ver_split(arg) {
            Some((pn, _)) => (None, pn.to_string()),
            None => (None, arg.to_string()),
        },
    }
}

/// `(cat, pn)` from one piped `emerge -p` line, e.g. `[ebuild  N    ] a/b-1`.
fn pretend_line(line: &str) -> Option<(Option<String>, String)> {
    let rest = line.strip_prefix('[')?;
    if !rest.starts_with('e') {
        return None;
    }
    let (_, after) = line.split_once(']')?;
    let (cat, pf) = after.split_whitespace().next()?.split_once('/')?;
    ver_split(pf).map(|(pn, _)| (Some(cat.to_string()), pn.to_string()))
}

/// The pending packages: the arguments, or the piped `emerge -p` lines on
/// standard input when there are none. Standard input is only read when it is
/// not a terminal, so this never blocks on a question.
fn stdin_targets(out: &mut dyn Write) -> Vec<(Option<String>, String)> {
    if std::io::stdin().is_terminal() {
        return Vec::new();
    }
    let mut buf = String::new();
    if std::io::stdin().read_to_string(&mut buf).is_err() {
        return Vec::new();
    }
    let mut targets = Vec::new();
    for line in buf.lines() {
        if let Some(t) = pretend_line(line) {
            let _ = writeln!(out, "{line}");
            targets.push(t);
        }
    }
    targets
}

/// `-p`: the time a merge of each pending package is expected to take, one
/// history average per package. Reads the piped `emerge -p` output like the
/// original, or plain package arguments so tests stay in-process.
fn show_pretend(
    texts: &[String],
    p: &Parsed,
    o: &Opts,
    out: &mut dyn Write,
    err: &mut dyn Write,
) -> bool {
    let mut ops = Vec::new();
    for t in texts {
        ops.extend(emergelog::parse(t).ops);
    }
    let targets: Vec<(Option<String>, String)> = if p.pos.is_empty() {
        stdin_targets(out)
    } else {
        p.pos.iter().map(|a| split_target(a)).collect()
    };
    if !o.json {
        let _ = writeln!(
            out,
            "These are the pretended packages: (this may take a while; wait...)\n"
        );
    }
    if targets.is_empty() {
        let _ = writeln!(err, "\n!!! Error: no pretended packages found.");
        return false;
    }
    let mut total = 0.0;
    let (mut last_ok, mut last_name) = (false, String::new());
    for (cat, pn) in &targets {
        let name = cat
            .as_deref()
            .map_or_else(|| pn.clone(), |c| format!("{c}/{pn}"));
        let (mut tm, mut n) = (0i64, 0i64);
        for op in &ops {
            if op.kind != Kind::Merge || op.end.is_none() || !same_pkg(op, cat.as_deref(), pn) {
                continue;
            }
            tm += op.elapsed().unwrap_or(0);
            n += 1;
        }
        if n == 0 {
            let _ = write!(
                err,
                "\n!!! Error: couldn't get previous merge of {name}; skipping..."
            );
            last_ok = false;
        } else {
            let avg = tm as f64 / n as f64;
            total += avg;
            if o.json {
                let f = [
                    ("event", json::string("prediction")),
                    ("name", json::string(&name)),
                    ("prediction", (avg as i64).to_string()),
                ];
                let _ = writeln!(out, "{}", json::object(&f));
            }
            last_ok = true;
        }
        last_name = name;
    }
    // Like the original, only the last package decides between the estimate
    // and the error.
    if !last_ok {
        let _ = writeln!(
            err,
            "\n!!! Error: {last_name} never merged; estimated time unknown."
        );
        return false;
    }
    let secs = total as i64;
    if o.json {
        let f = [
            ("event", json::string("pretend_total")),
            ("prediction", secs.to_string()),
        ];
        let _ = writeln!(out, "{}", json::object(&f));
    } else {
        let _ = writeln!(out, "\n\nEstimated update time: {}.", live_words(secs));
    }
    true
}

/// The sandbox processes under `<root>/proc`, oldest pid first: what the
/// original finds with `ps` looking for `sandbox`. The `cmdline` files are
/// NUL-separated; the package is the `[category/name-version]` token.
fn sandbox_targets(root: &std::path::Path) -> Vec<(String, String)> {
    let proc = root.join("proc");
    let Ok(dirs) = std::fs::read_dir(&proc) else {
        return Vec::new();
    };
    let mut pids: Vec<u64> = dirs
        .filter_map(|e| e.ok())
        .filter_map(|e| e.file_name().to_string_lossy().parse().ok())
        .collect();
    pids.sort_unstable();
    let mut targets = Vec::new();
    for pid in pids {
        let Ok(cmd) = std::fs::read(proc.join(pid.to_string()).join("cmdline")) else {
            continue;
        };
        let cmd = String::from_utf8_lossy(&cmd).replace('\0', " ");
        if cmd.contains("sandbox")
            && let Some(t) = sandbox_pkg(&cmd)
        {
            targets.push(t);
        }
    }
    targets
}

/// The first `[category/name-version]` token of a sandbox command line.
fn sandbox_pkg(cmd: &str) -> Option<(String, String)> {
    let mut rest = cmd;
    while let Some(l) = rest.find('[') {
        rest = &rest[l + 1..];
        let Some(r) = rest.find(']') else { break };
        if let Some((cat, pf)) = rest[..r].split_once('/')
            && let Some((pn, _)) = ver_split(pf)
        {
            return Some((cat.to_string(), pn.to_string()));
        }
        rest = &rest[r + 1..];
    }
    None
}

/// The `(X of Y)` counter of a merge start, or `?` when it does not parse.
fn counter(counter: &str) -> (String, String) {
    counter
        .strip_prefix('(')
        .and_then(|c| c.strip_suffix(')'))
        .and_then(|c| c.split_once(" of "))
        .map_or_else(
            || ("?".to_string(), "?".to_string()),
            |(x, y)| (x.to_string(), y.to_string()),
        )
}

/// The mean of the newest ten durations, dropping the best and worst of ten.
// Portage: genlop, `current` (last-ten bias, min/max trim).
fn trimmed_mean(hist: &[i64]) -> Option<f64> {
    if hist.is_empty() {
        return None;
    }
    let mut hs: Vec<i64> = hist.iter().rev().take(10).copied().collect();
    hs.sort_unstable();
    if hs.len() == 10 {
        hs = hs[1..9].to_vec();
    }
    Some(hs.iter().sum::<i64>() as f64 / hs.len() as f64)
}

/// `-c`: the merges running now, from the sandbox processes under
/// `<root>/proc` and their starts in the log. The elapsed time needs the
/// clock; the history average it is weighed against comes from the log.
fn show_current(
    common: &Common,
    texts: &[String],
    o: &Opts,
    out: &mut dyn Write,
    err: &mut dyn Write,
) -> bool {
    let targets = sandbox_targets(&common.root);
    if targets.is_empty() {
        let _ = writeln!(
            err,
            "!!! Error: no working merge found.\n(the -c option only works if there is an ongoing compilation, see manpage)"
        );
        return false;
    }
    let mut ops = Vec::new();
    for t in texts {
        ops.extend(emergelog::parse(t).ops);
    }
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0);
    let mut shown = false;
    for (cat, pn) in targets {
        let (mut running, mut hist) = (None, Vec::new());
        for op in &ops {
            if op.kind != Kind::Merge || !same_pkg(op, Some(&cat), &pn) {
                continue;
            }
            if op.end.is_some() {
                hist.push(op.elapsed().unwrap_or(0));
            } else {
                running = Some(op);
            }
        }
        let Some(run) = running else {
            let _ = writeln!(err, "!!! Error: no merge found for '{cat}/{pn}'");
            continue;
        };
        let (x, y) = counter(&run.counter);
        let avg = trimmed_mean(&hist);
        let elapsed = now - run.start;
        if o.json {
            let f = [
                ("event", json::string("current")),
                ("package", json::string(&run.name)),
                ("position", num_or_str(&x)),
                ("of", num_or_str(&y)),
                ("elapsed", elapsed.to_string()),
                (
                    "prediction",
                    avg.map_or_else(|| "null".to_string(), |a| (a as i64).to_string()),
                ),
            ];
            let _ = writeln!(out, "{}", json::object(&f));
        } else {
            let _ = write!(out, "\n Currently merging {x} out of {y}\n");
            let _ = write!(out, "\n * {}\n\n", run.name);
            let _ = writeln!(out, "       current merge time: {}.", live_words(elapsed));
            match avg {
                None => {
                    let _ = writeln!(out, "       ETA: unknown.");
                }
                Some(a) if elapsed as f64 >= a => {
                    let _ = writeln!(out, "       ETA: any time now.");
                }
                Some(a) => {
                    let _ = writeln!(
                        out,
                        "       ETA: {}.",
                        live_words((a - elapsed as f64) as i64)
                    );
                }
            }
        }
        shown = true;
    }
    shown
}

/// A counter for JSON: a number when it parses, a string otherwise.
fn num_or_str(s: &str) -> String {
    s.parse::<u64>()
        .map_or_else(|_| json::string(s), |_| s.to_string())
}

/// Everything `-i` needs for one package argument.
struct Info<'a> {
    arg: &'a str,
    m: &'a [Matcher],
    items: &'a [Event<'a>],
    ops: &'a [Op],
    common: &'a Common,
    o: &'a Opts,
}

/// `-i`: the totals and average over the log history, then the installed
/// ebuilds: install date, USE with the unused flags negated, and the flag
/// files the build used.
fn show_info(info: &Info, out: &mut dyn Write) {
    let merges: Vec<&Event> = info
        .items
        .iter()
        .filter(|e| e.merge && matches(info.m, e))
        .collect();
    if merges.is_empty() {
        return;
    }
    // The original reports the last start line's package; the last merge
    // here is the same thing once the rows are hidden.
    let head = merges
        .last()
        .and_then(|e| info.m[0].merge_head(&e.op.name))
        .unwrap_or(info.arg)
        .to_string();
    let (mut tm, mut bad) = (0i64, 0i64);
    for e in &merges {
        match e.op.elapsed() {
            Some(s) if s > 0 => tm += s,
            _ => bad += 1,
        }
    }
    let n = merges.len() as i64;
    let good = n - bad;
    let o = info.o;
    if o.json {
        let avg = if good > 0 && n > 1 {
            (tm / good).to_string()
        } else {
            "null".to_string()
        };
        let f = [
            ("event", json::string("info")),
            ("package", json::string(&head)),
            ("builds", n.to_string()),
            ("total", tm.to_string()),
            ("average", avg),
        ];
        let _ = writeln!(out, "{}", json::object(&f));
    } else {
        if good == 0 {
            let _ = write!(out, "\nTotal merge time unknown.\n\n");
        } else {
            let _ = write!(out, "\n   Total builds: {n}\n");
            let _ = write!(out, "   Global build time: {}.", words(tm));
            if bad > 0 {
                let _ = write!(out, " Global build time of {good} merges.");
            }
            let _ = writeln!(out);
            if n > 1 {
                let _ = writeln!(out, "   Average merge time: {}.", words(tm / good));
            }
        }
        let _ = writeln!(out, "\n   Info about currently installed ebuild:");
    }
    if !show_installed(&head, info.ops, info.common, o, out) && !o.json {
        let _ = writeln!(out, "   none installed.");
    }
}

/// The installed `head-*` ebuilds under `<root>/var/db/pkg`, oldest first.
/// Returns whether any was shown.
fn show_installed(head: &str, ops: &[Op], common: &Common, o: &Opts, out: &mut dyn Write) -> bool {
    use portage_vdb::InstalledDb;
    let vdb = portage_vdb::FilesDb::new(&common.root)
        .vdb_dir()
        .unwrap_or_default();
    let Ok(cats) = std::fs::read_dir(&vdb) else {
        return false;
    };
    let mut cats: Vec<String> = cats
        .filter_map(|e| e.ok())
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .filter(|c| head.starts_with(c.as_str()))
        .collect();
    cats.sort();
    let mut shown = false;
    for cat in cats {
        let dir = vdb.join(&cat);
        let Ok(pfs) = std::fs::read_dir(&dir) else {
            continue;
        };
        let mut pfs: Vec<String> = pfs
            .filter_map(|e| e.ok())
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .collect();
        pfs.sort();
        for pf in pfs {
            let full = format!("{cat}/{pf}");
            let prefix = format!("{head}-");
            if !full.starts_with(&prefix)
                || !full[prefix.len()..].starts_with(|c: char| c.is_ascii_digit())
            {
                continue;
            }
            shown = true;
            let at = ops
                .iter()
                .rfind(|op| op.kind == Kind::Merge && op.name == full && op.end.is_some())
                .map(|op| op.end.unwrap_or(op.start));
            let (used, unused, cflags, cxxflags, ldflags) = installed_flags(&dir.join(&pf), &pf);
            if o.json {
                let f = [
                    ("event", json::string("installed")),
                    ("package", json::string(&full)),
                    (
                        "installed",
                        at.map_or_else(|| "null".to_string(), |t| t.to_string()),
                    ),
                    (
                        "time",
                        at.map_or_else(|| "null".to_string(), |t| json::string(&iso(t, o.gmt))),
                    ),
                    (
                        "use",
                        json::array(&used.iter().map(|u| json::string(u)).collect::<Vec<_>>()),
                    ),
                    (
                        "unused_use",
                        json::array(&unused.iter().map(|u| json::string(u)).collect::<Vec<_>>()),
                    ),
                    ("cflags", json::string(&cflags)),
                    ("cxxflags", json::string(&cxxflags)),
                    ("ldflags", json::string(&ldflags)),
                ];
                let _ = writeln!(out, "{}", json::object(&f));
                continue;
            }
            let _ = writeln!(out, "\n   * {full}");
            match at {
                Some(t) => {
                    let _ = writeln!(out, "   Install date: {}", stamp(t, o.gmt));
                }
                None => {
                    let _ = writeln!(out, "   Install date: unknown");
                }
            }
            let _ = write!(out, "   USE=\"{}", used.join(" "));
            for u in &unused {
                let _ = write!(out, " -{u}");
            }
            let _ = writeln!(out, "\"");
            let _ = writeln!(
                out,
                "   CFLAGS=\"{cflags}\"   CXXFLAGS=\"{cxxflags}\"   LDFLAGS=\"{ldflags}\""
            );
        }
    }
    shown
}

/// The USE split and flag files of one installed package: the IUSE flags from
/// its ebuild against the enabled ones from USE, then CFLAGS/CXXFLAGS/LDFLAGS.
fn installed_flags(
    dir: &std::path::Path,
    pf: &str,
) -> (Vec<String>, Vec<String>, String, String, String) {
    let ebuild = std::fs::read_to_string(dir.join(format!("{pf}.ebuild"))).unwrap_or_default();
    let mut potential: Vec<&str> = Vec::new();
    for line in ebuild.lines() {
        if let Some(rest) = line.strip_prefix("IUSE=\"")
            && let Some(rest) = rest.strip_suffix('"')
        {
            let rest = rest.strip_prefix("${IUSE} ").unwrap_or(rest);
            potential = rest.split_whitespace().collect();
        }
    }
    let use_text = std::fs::read_to_string(dir.join("USE")).unwrap_or_default();
    let enabled: Vec<&str> = use_text.split_whitespace().collect();
    let (mut used, mut unused) = (Vec::new(), Vec::new());
    for u in potential {
        if enabled.contains(&u) {
            used.push(u.to_string());
        } else {
            unused.push(u.to_string());
        }
    }
    let flag = |name: &str| {
        std::fs::read_to_string(dir.join(name))
            .map(|t| t.lines().collect::<Vec<_>>().join(""))
            .unwrap_or_default()
    };
    (
        used,
        unused,
        flag("CFLAGS"),
        flag("CXXFLAGS"),
        flag("LDFLAGS"),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn s(v: &[&str]) -> Vec<String> {
        v.iter().map(|x| x.to_string()).collect()
    }

    #[test]
    fn spans_are_worded_like_genlop() {
        assert_eq!(span(40), "40 seconds.");
        assert_eq!(span(100), "1 minute and 40 seconds.");
        assert_eq!(span(86400 + 7200 + 5), "1 day, 2 hours and 5 seconds.");
        assert_eq!(span(8 * 86400), "8 days.");
        assert_eq!(span(3660), "1 hour and 1 minute.");
    }

    #[test]
    fn date_words_are_taken_greedily() {
        let now = Local.with_ymd_and_hms(2024, 5, 20, 12, 0, 0).unwrap();
        let (rest, range) = split_dates(&s(&["--date", "3", "days", "ago", "sed"]), now).unwrap();
        assert_eq!(rest, s(&["sed"]));
        let (a, b) = range.unwrap();
        assert_eq!(b, now.timestamp());
        assert_eq!(a, now.timestamp() - 3 * 86400);
    }

    #[test]
    fn two_dates_are_put_in_order_and_future_is_refused() {
        let now = Local.with_ymd_and_hms(2024, 5, 20, 12, 0, 0).unwrap();
        let (_, r) = split_dates(&s(&["--date=2024-02-01", "--date", "2024-01-01"]), now).unwrap();
        let (a, b) = r.unwrap();
        assert!(a < b);
        assert!(split_dates(&s(&["--date", "2030-01-01"]), now).is_err());
        assert!(split_dates(&s(&["--date", "nonsense"]), now).is_err());
    }

    #[test]
    fn day_formats() {
        let now = Local.with_ymd_and_hms(2024, 5, 20, 12, 0, 0).unwrap();
        let a = parse_date(&["2023-11-15"], now);
        assert_eq!(a, parse_date(&["11/15/2023"], now));
        assert_eq!(a, parse_date(&["20231115"], now));
        assert_eq!(a, parse_date(&["Nov", "15,", "2023"], now));
        assert_eq!(a, parse_date(&["15", "nov", "2023"], now));
        assert_eq!(
            a.map(|t| t + 3661),
            parse_date(&["2023-11-15", "01:01:01"], now)
        );
    }

    #[test]
    fn matchers_follow_the_argument_shape() {
        let o = |search| Opts {
            gmt: true,
            list: false,
            unmerge: false,
            time: false,
            search,
            sensitive: false,
            json: false,
            info: false,
            rows: true,
            range: None,
        };
        let m = Matcher::new("sed", &o(false)).unwrap();
        assert_eq!(m.merge_head("sys-apps/sed-4.9"), Some("sys-apps/sed"));
        assert!(m.merge_head("sys-apps/sed-utils-1").is_none());
        let m = Matcher::new("dev-libs/gtk+", &o(false)).unwrap();
        assert!(m.merge_head("dev-libs/gtk+-3.2").is_some());
        let m = Matcher::new("app-misc/foo-1.0", &o(false)).unwrap();
        assert!(m.merge_head("app-misc/foo-1.0").is_some());
        assert!(m.merge_head("app-misc/foo-1.0-r1").is_none());
        assert!(m.unmerge.is_match("app-misc/foo-1.0-r1"));
        let m = Matcher::new("o+", &o(true)).unwrap();
        assert!(m.merge_head("app-misc/foo-1").is_some());
    }
}
