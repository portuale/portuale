//! The `sestante` binary: a thin shell around [`sestante::run`].

use std::process::ExitCode;

fn main() -> ExitCode {
    sestante::run(std::env::args_os().collect())
}
