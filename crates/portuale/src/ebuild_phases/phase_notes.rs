//! Messages portuale itself adds to a phase, as the ebuild's own would be.

use crate::ebuild_phases::*;
use std::io::Write as _;

/// Where the messages of one phase go: the terminal or the build log, and
/// `${T}/logging/<phase>`, which the elog modules read when the package ends.
// Portage: elog/messages.py, _elog_base
#[derive(Clone, Copy)]
pub(crate) struct PhaseNotes<'a> {
    pub(crate) t_dir: &'a Path,
    pub(crate) phase: &'a str,
    pub(crate) log: PhaseLog<'a>,
}

impl PhaseNotes<'_> {
    /// Like `eqawarn`: something for the ebuild's author.
    pub(crate) fn qa<S: AsRef<str>>(&self, lines: &[S]) {
        self.write("QA", "QAWARN", lines);
    }

    /// Like `eerror`.
    pub(crate) fn error<S: AsRef<str>>(&self, lines: &[S]) {
        self.write("ERROR", "ERR", lines);
    }

    fn write<S: AsRef<str>>(&self, level: &str, style: &str, lines: &[S]) {
        let star = crate::color::Colorizer::new(crate::color::wanted_by_env()).c(style, " * ");
        for line in lines {
            emit_phase_line(&format!("{star}{}", line.as_ref()), self.log);
        }
        if let Err(e) = self.keep(level, lines) {
            eprintln!("emerge: {}: {e}", self.t_dir.join("logging").display());
        }
    }

    fn keep<S: AsRef<str>>(&self, level: &str, lines: &[S]) -> std::io::Result<()> {
        let logging = self.t_dir.join("logging");
        std::fs::create_dir_all(&logging)?;
        let mut file = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(logging.join(self.phase))?;
        for line in lines {
            writeln!(file, "{level} {}", line.as_ref())?;
        }
        Ok(())
    }
}
