//! `genlop`: the merge, unmerge and sync history from `emerge.log`.

use std::io::Write;

use chrono::{DateTime, Duration, Local, Months, NaiveDate, NaiveTime, TimeZone, Utc};
use regex::{Regex, RegexBuilder, escape};

use super::args;
use super::emergelog::{self, Kind, Op};
use crate::common::{Common, Output};
use crate::json;

const USAGE: &str = "usage: genlop [-e] [-f LOGFILE]... [-g] [-l] [-r] [-s|-S] [-t] [-u] [-n] [--date DATE [--date DATE]] [category/package]...";
const KNOWN: &[&str] = &[
    "h", "?", "help", "t", "time", "u", "unmerge", "n", "nocolor", "l", "list", "s", "search", "S",
    "g", "gmt", "e", "r", "rsync", "f", "v", "version",
];
const LATER: &[&str] = &["c", "current", "i", "info", "p", "pretend", "q"];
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
        let name = bad.trim_start_matches('-');
        let why = if LATER.contains(&name) {
            "is not implemented yet"
        } else {
            "is not an option of genlop"
        };
        return Err(Stop::Fail(format!("{bad} {why}")));
    }
    let o = Opts {
        gmt: p.has(&["g", "gmt"]),
        list: p.has(&["l", "list"]),
        unmerge: p.has(&["u", "unmerge"]),
        time: p.has(&["t", "time"]),
        search: p.has(&["s", "search"]),
        sensitive: p.has(&["S"]),
        json: common.output == Output::Json,
        range,
    };
    let rsync = p.has(&["r", "rsync"]);
    if p.pos.is_empty() && !o.list && !o.unmerge && !rsync {
        return Err(Stop::Fail(USAGE.to_string()));
    }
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
/// search and gives the header. Returns whether anything was shown.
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
    let mut shown = false;
    for e in items {
        if (e.merge && !want_merge) || (!e.merge && !want_unmerge) || !matches(ms, e) {
            continue;
        }
        if !shown && !o.json {
            let head = match arg {
                Some(a) if !o.search && !a.ends_with('/') => {
                    ms[0].merge_head(&e.op.name).unwrap_or(a).to_string()
                }
                Some(a) if !o.search => a.clone(),
                _ => format!("{}:", header(o)),
            };
            let _ = write!(out, " * {head}\n\n");
        }
        shown = true;
        write_event(e, o, out);
    }
    shown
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

/// `1 day, 2 hours, 3 minutes and 4 seconds.`
fn span(secs: i64) -> String {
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
    s.push('.');
    s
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
