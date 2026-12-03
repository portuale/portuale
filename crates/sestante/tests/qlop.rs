//! `qlop` over a hand-written `emerge.log`.
//!
//! Expected behaviour comes from portage-utils 0.97.1 `qlop.c`, probed on a
//! 300k-line log (2026-11-29); `--json` is sestante's own (plan §2), and each
//! test names the file and function it reads.

mod support;

use std::fs;
use support::{on, scratch};

const LOG: &str = "\
1000:  *** emerge --ask --verbose app-misc/x
1001:  >>> emerge (1 of 2) sys-apps/sed-4.9 to /
1031:  ::: completed emerge (1 of 2) sys-apps/sed-4.9 to /
1100:  *** emerge --oneshot sys-apps/sed
1101:  >>> emerge (1 of 3) sys-apps/sed-4.10 to /
1131:  === Unmerging... (sys-apps/sed-4.9)
1132:  >>> unmerge success: sys-apps/sed-4.9
1161:  ::: completed emerge (1 of 3) sys-apps/sed-4.10 to /
1162:  >>> emerge (2 of 3) app-misc/x-1 to /
1262:  ::: completed emerge (2 of 3) app-misc/x-1 to /
1263:  >>> emerge (3 of 3) app-misc/never-1 to /
1300: === Unmerging... (app-misc/old-3)
1301:  >>> unmerge success: app-misc/old-3
1400:  *** emerge --pretend app-misc/y
1500:  *** emerge --oneshot sys-apps/sed
1501:  >>> emerge (1 of 1) sys-apps/sed-4.10-r1 to /
1581:  ::: completed emerge (1 of 1) sys-apps/sed-4.10-r1 to /
1600:  === sync
1650: === Sync completed for gentoo
";

fn run(name: &str, args: &[&str]) -> (u8, String, String) {
    let r = scratch(name);
    let log = r.join("emerge.log");
    fs::write(&log, LOG).unwrap();
    let mut a = vec!["qlop", "-f", log.to_str().unwrap()];
    a.extend(args);
    on(&r, &a)
}

fn lines(args: &[&str]) -> Vec<String> {
    let name: String = args
        .iter()
        .flat_map(|a| a.chars().filter(char::is_ascii_alphanumeric))
        .collect();
    let (_, out, _) = run(&format!("qlop-t-{name}"), args);
    out.lines().map(str::to_string).collect()
}

/// `-t`/`-M`/`-m` print each merge's elapsed time as machine seconds
/// (portage-utils 0.97.1 `qlop.c:1598-1614` for the flags, `do_emerge_log` at
/// `:409-1366` for the times; the host probe is in
/// `LLM/code-notes/sestante/applets/qlop.md`).
#[test]
fn machine_times_and_elapsed() {
    assert_eq!(
        lines(&["-tM", "-m", "sed"]),
        [
            "1001 >>> sys-apps/sed: 30",
            "1101 >>> sys-apps/sed: 60",
            "1501 >>> sys-apps/sed: 80"
        ]
    );
}

/// With no operation flag the default is `-slumt`: merges, unmerges, time and
/// sync for the last run (portage-utils 0.97.1 `qlop.c:1671-1692`).
#[test]
fn default_is_the_last_run_with_sync_and_unfinished_merges_absent() {
    // The last run that did something starts at 1500; the sync is shown too.
    let l = lines(&["-M"]);
    assert_eq!(l, ["1501 >>> sys-apps/sed: 80", "1600 *** gentoo: 50"]);
}

/// `-tH` is human time, `-q` drops the label and `-u`/`-U` select explicit and
/// autoclean unmerges (portage-utils 0.97.1 `qlop.c:1598-1614`, with the
/// unmerge rows produced in `do_emerge_log` at `:409-1366`).
#[test]
fn human_end_time_quiet_and_unmerges() {
    assert_eq!(
        lines(&["-tHqe", "-m", "sed-4.9"]),
        ["sys-apps/sed: 30 seconds"]
    );
    assert_eq!(lines(&["-tMu"]), ["1300 <<< app-misc/old: 1"]);
    assert_eq!(lines(&["-tMU"]), ["1131 <<< sys-apps/sed: 1"]);
}

/// `-a` prints the average, `-c` the summary that implies it, and `-p` the
/// prediction (portage-utils 0.97.1 `qlop.c:1610-1612`; `-a`/`-p` drop `-t`
/// at `:1704-1708`, which the warning asserts).
#[test]
fn average_summary_and_prediction() {
    assert_eq!(
        lines(&["-aM", "sed"]),
        ["sys-apps/sed: 56 average for 3 merges"]
    );
    let (rc, out, err) = run("qlop-ta", &["-taM", "-m", "x"]);
    assert_eq!(rc, 0);
    assert_eq!(out, "app-misc/x: 100 average for 1 merge\n");
    assert!(err.contains("dropping -t"));
    assert_eq!(
        lines(&["-cM", "-m", "-u", "-U", "x"]).last().unwrap(),
        "total: 100 for 1 merge"
    );
    assert_eq!(
        lines(&["-cM", "-m", "-u", "-U"]).last().unwrap(),
        "total: 272 for 4 merges, 2 unmerges"
    );
    assert_eq!(lines(&["-pM", "sed"]), ["sed: prediction 100"]);
    assert_eq!(lines(&["-pM", "sed-4.9"]), ["sed: prediction 30"]);
    assert_eq!(lines(&["-pM", "=sed-4.10"]), ["sed: prediction 60"]);
    assert!(lines(&["-p", "nosuch"]).is_empty());
}

/// `-d` bounds the start and end of an operation, and the option clashes
/// follow the original (portage-utils 0.97.1 `qlop.c:1618-1627` for the two
/// dates, `:1717-1740` for `-H`/`-M`, `-s` and `-p`).
#[test]
fn date_window_and_options_that_clash() {
    // -d bounds the start of an operation; the second -d bounds its end.
    assert_eq!(
        lines(&["-tM", "-m", "-d", "1100", "-d", "1300"]),
        ["1101 >>> sys-apps/sed: 60", "1162 >>> app-misc/x: 100"]
    );
    let (rc, _, err) = run("qlop-bad", &["-d", "bogus"]);
    assert_eq!((rc, err.as_str()), (1, "qlop: invalid date: bogus\n"));
    let (rc, _, err) = run("qlop-3d", &["-d", "1", "-d", "2", "-d", "3"]);
    assert_eq!((rc, err.as_str()), (1, "qlop: too many -d options\n"));
    let (rc, _, err) = run("qlop-p", &["-p"]);
    assert_eq!(
        (rc, err.as_str()),
        (1, "qlop: -p requires at least one atom\n")
    );
    let (rc, out, err) = run("qlop-hm", &["-tHM", "-m", "x"]);
    assert_eq!(rc, 0);
    assert!(out.ends_with(" >>> app-misc/x: 1 minute, 40 seconds\n"));
    assert!(err.contains("dropping -M"));
    let (_, out, _) = run("qlop-s", &["-s", "-tM"]);
    assert_eq!(out, "1600 *** gentoo: 50\n");
}

/// `-E` shows the emerge view with `N`/`U`/`D` status (portage-utils 0.97.1
/// `qlop.c:1603-1607` sets the flags; the status mapping is
/// `LLM/code-notes/sestante/applets/qlop.md` `fn merge_status`).
#[test]
fn emerge_view_shows_new_upgrade_and_removal() {
    let r = scratch("qlop-e");
    let log = r.join("emerge.log");
    fs::write(&log, LOG.split("1400:").next().unwrap()).unwrap();
    let a = ["qlop", "-f", log.to_str().unwrap(), "-E", "-v"];
    let (rc, out, _) = on(&r, &a);
    assert_eq!(rc, 0);
    assert_eq!(
        out,
        "emerge -1 sys-apps/sed\n  U  sys-apps/sed-4.10 [4.9]\nN    app-misc/x-1\nD    app-misc/old-3\n"
    );
}

/// `-r` needs `/proc` and the clock, so it stays a stub here; a missing log is
/// exit 2 instead of the original's message and 0 (both deliberate, in
/// `LLM/code-notes/sestante/applets/qlop.md` `fn run`).
#[test]
fn refuses_running_and_reports_a_missing_log() {
    let (rc, _, err) = run("qlop-r", &["-r"]);
    assert_eq!(rc, 2);
    assert!(err.contains("not implemented"));
    let r = scratch("qlop-miss");
    let (rc, _, err) = on(&r, &["qlop", "-f", "/nonexistent/emerge.log"]);
    assert_eq!(rc, 2);
    assert!(err.contains("Could not open logfile"));
}

/// `--json` is sestante's own output mode, not an original option (plan §2).
#[test]
fn json_lines() {
    let (_, out, _) = run("qlop-json", &["--json", "-t", "-m", "x"]);
    assert_eq!(
        out,
        "{\"kind\":\"merge\",\"time\":1162,\"name\":\"app-misc/x\",\"elapsed\":100}\n"
    );
}
