//! `equery keywords`: the keyword table of `eshowkw`.

use std::io::Write;

use super::Eq;

/// Runs `equery keywords`.
pub fn run(eq: &Eq, argv: &[String], out: &mut dyn Write, err: &mut dyn Write) -> u8 {
    crate::applets::eshowkw::run_as("equery keywords", eq.common, argv, out, err)
}
