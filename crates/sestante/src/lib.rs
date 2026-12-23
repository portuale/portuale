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
    let mut out = std::io::stdout().lock();
    let mut err = std::io::stderr().lock();
    ExitCode::from(run_with(&argv, &mut out, &mut err))
}

/// [`run`] with the output streams given, so tests can capture them.
pub fn run_with(
    argv: &[OsString],
    out: &mut dyn std::io::Write,
    err: &mut dyn std::io::Write,
) -> u8 {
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
    let name = if applets::find(&called_as).is_some() {
        called_as
    } else if args.is_empty() {
        let _ = writeln!(err, "{}", applets::usage());
        return EXIT_ERROR;
    } else {
        args.remove(0)
    };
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
