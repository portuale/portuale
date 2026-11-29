//! Reads `emerge.log` into the merge, unmerge and sync operations it records,
//! for the log applets (`qlop`, `genlop`).

use chrono::{Local, TimeZone};

/// What an operation was.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Merge,
    /// An unmerge the user asked for.
    Unmerge,
    /// An unmerge done to make room for a replacement.
    Autoclean,
    Sync,
}

/// One operation: when it started, when it ended (`None` if the log has no end).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Op {
    pub kind: Kind,
    pub start: i64,
    pub end: Option<i64>,
    /// `category/pf` (merge, unmerge) or the repository (sync).
    pub name: String,
    /// The `(X of Y)` counter of a merge, `""` otherwise.
    pub counter: String,
}

impl Op {
    /// Seconds from start to end.
    pub fn elapsed(&self) -> Option<i64> {
        self.end.map(|e| e - self.start)
    }
}

/// One `emerge` invocation line and the time it was logged.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Invocation {
    pub ts: i64,
    pub args: String,
}

/// Everything the log says, in file order.
#[derive(Debug, Default)]
pub struct Log {
    pub ops: Vec<Op>,
    pub invocations: Vec<Invocation>,
}

/// Parses the text of an `emerge.log`. A line it does not know is skipped.
pub fn parse(text: &str) -> Log {
    let mut log = Log::default();
    // Open operations by the id that ends them.
    let mut merges: Vec<(String, usize)> = Vec::new();
    let mut unmerges: Vec<(String, usize)> = Vec::new();
    let mut sync: Option<usize> = None;
    for line in text.lines() {
        let Some((ts, rest)) = line.split_once(':') else {
            continue;
        };
        let Ok(ts) = ts.trim().parse::<i64>() else {
            continue;
        };
        let push = |log: &mut Log, kind, name: &str, counter: &str| {
            log.ops.push(Op {
                kind,
                start: ts,
                end: None,
                name: name.to_string(),
                counter: counter.to_string(),
            });
            log.ops.len() - 1
        };
        if let Some(t) = rest.strip_prefix("  >>> emerge (") {
            // `X of Y) CAT/PF to ROOT`
            if let Some((counter, tail)) = t.split_once(") ") {
                let cpv = tail.split(' ').next().unwrap_or("");
                let i = push(&mut log, Kind::Merge, cpv, &format!("({counter})"));
                merges.push((format!("({counter}) {tail}"), i));
            }
        } else if let Some(t) = rest.strip_prefix("  ::: completed emerge (") {
            let id = format!("({t}");
            if let Some(p) = merges.iter().rposition(|(k, _)| *k == id) {
                let (_, i) = merges.remove(p);
                log.ops[i].end = Some(ts);
            }
        } else if let Some(t) = rest
            .strip_prefix(" === Unmerging... (")
            .map(|t| (Kind::Unmerge, t))
            .or_else(|| {
                rest.strip_prefix("  === Unmerging... (")
                    .map(|t| (Kind::Autoclean, t))
            })
        {
            let cpv = t.1.trim_end_matches(')');
            let i = push(&mut log, t.0, cpv, "");
            unmerges.push((cpv.to_string(), i));
        } else if let Some(t) = rest.strip_prefix("  >>> unmerge success: ") {
            let cpv = t.trim();
            if let Some(p) = unmerges.iter().rposition(|(k, _)| k == cpv) {
                let (_, i) = unmerges.remove(p);
                log.ops[i].end = Some(ts);
            }
        } else if rest == "  === sync" {
            sync = Some(push(&mut log, Kind::Sync, "", ""));
        } else if let Some(t) = rest.strip_prefix(" === Sync completed ") {
            let repo = t
                .strip_prefix("for ")
                .or_else(|| t.strip_prefix("with "))
                .unwrap_or(t)
                .trim();
            if let Some(i) = sync.take() {
                log.ops[i].end = Some(ts);
                log.ops[i].name = repo.to_string();
            }
        } else if let Some(t) = rest.strip_prefix("  *** emerge ") {
            log.invocations.push(Invocation {
                ts,
                args: t.to_string(),
            });
        }
    }
    log
}

/// `%Y-%m-%dT%H:%M:%S` in the local time zone.
pub fn local_stamp(ts: i64) -> String {
    Local.timestamp_opt(ts, 0).single().map_or_else(
        || ts.to_string(),
        |d| d.format("%Y-%m-%dT%H:%M:%S").to_string(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    const LOG: &str = "\
100:  >>> emerge (1 of 2) sys-apps/sed-4.10 to /
130:  ::: completed emerge (1 of 2) sys-apps/sed-4.10 to /
140:  === Unmerging... (sys-apps/sed-4.9)
141:  >>> unmerge success: sys-apps/sed-4.9
150:  >>> emerge (2 of 2) app-misc/x-1 to /
";

    #[test]
    fn pairs_starts_with_their_ends() {
        let l = parse(LOG);
        assert_eq!(l.ops.len(), 3);
        assert_eq!(l.ops[0].elapsed(), Some(30));
        assert_eq!(l.ops[1].kind, Kind::Autoclean);
        assert_eq!(l.ops[1].elapsed(), Some(1));
        assert_eq!(l.ops[2].end, None);
    }
}
