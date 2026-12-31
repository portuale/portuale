//! sestante: the small Gentoo tools as applets of one multicall binary.
//!
//! The applet is named by the first argument (`sestante qlist ...`) or, when
//! the binary is called through a symlink, by the name it was called as.
//! [`common`] strips the options every applet shares before the applet runs.

mod applets;
pub mod binpkgs;
pub mod common;
pub mod ctx;
#[doc(hidden)]
pub mod elog_viewer;
mod events;
mod gzip;
mod host;
mod json;
pub mod running;
pub mod tree;

use std::ffi::OsString;
use std::path::Path;
use std::process::ExitCode;

/// Exit status when the command line is wrong or the database cannot be read.
pub const EXIT_ERROR: u8 = 2;

/// Runs the applet named by `argv`; `argv[0]` is the program name.
pub fn run(argv: Vec<OsString>) -> ExitCode {
    // First statement: take the event descriptor before any thread exists,
    // strip the variable from the environment and keep the sink for the run.
    events::install(portage_util::EventSink::from_env());
    // `qpkg` keeps the caller's umask, as portage-utils' does: a strict one
    // keeps the packages it makes private. No thread exists yet.
    if applet_name(&argv).is_none_or(|(name, _)| name != "qpkg") {
        // SAFETY: `umask(2)` cannot fail.
        unsafe { libc::umask(0o022) };
    }
    let mut out = std::io::stdout().lock();
    let mut err = std::io::stderr().lock();
    ExitCode::from(run_with(&argv, &mut out, &mut err))
}

/// The applet `argv` names and the arguments left for it: the name the binary
/// was called as when that is an applet, else the first argument.
fn applet_name(argv: &[OsString]) -> Option<(String, Vec<String>)> {
    let called_as = argv
        .first()
        .and_then(|a| Path::new(a).file_name())
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    let mut args: Vec<String> = argv
        .iter()
        .skip(1)
        .map(|a| a.to_string_lossy().into_owned())
        .collect();
    if applets::find(&called_as).is_some() {
        return Some((called_as, args));
    }
    (!args.is_empty()).then(|| (args.remove(0), args))
}

/// [`run`] with the output streams given, so tests can capture them.
pub fn run_with(
    argv: &[OsString],
    out: &mut dyn std::io::Write,
    err: &mut dyn std::io::Write,
) -> u8 {
    let Some((name, args)) = applet_name(argv) else {
        let _ = writeln!(err, "{}", applets::usage());
        return EXIT_ERROR;
    };
    if name == "--version" {
        let _ = writeln!(out, "{}", portage_util::version_line("sestante"));
        return 0;
    }
    let Some(applet) = applets::find(&name) else {
        let _ = writeln!(
            err,
            "sestante: unknown applet {name:?}\n{}",
            applets::usage()
        );
        return EXIT_ERROR;
    };
    let (host, args) = host::strip(&args);
    if let Some(host) = host {
        return host::run(&host, &name, &args, out, err);
    }
    let (common, rest) = match common::split(&args) {
        Ok(v) => v,
        Err(e) => {
            let _ = writeln!(err, "{name}: {e}");
            return EXIT_ERROR;
        }
    };
    // Drop what an earlier run on this thread left behind.
    tree::take_unread();
    let code = applet.run(&common, &rest, out, err);
    for unread in tree::take_unread() {
        let _ = writeln!(
            err,
            "{name}: warning: cannot read {unread}; the answer may be incomplete"
        );
    }
    code
}
