//! The elog files under the log directory, shared by `eread` and `elogv`.
//! Read-only.

use std::fs;
use std::path::PathBuf;

use crate::common::Common;

const DEFAULT_LOGDIR: &str = "var/log/portuale";
/// The message classes an elog file can hold.
pub(crate) const CLASSES: [&str; 5] = ["INFO", "WARN", "ERROR", "LOG", "QA"];

/// One elog file.
pub(crate) struct Elog {
    pub path: PathBuf,
    /// `category/pf`, empty for `summary.log`.
    pub cpv: String,
    /// The timestamp in the file name, empty for `summary.log`.
    pub stamp: String,
}

impl Elog {
    /// The name shown for the file.
    pub fn label(&self) -> String {
        if self.cpv.is_empty() {
            "summary.log".to_string()
        } else {
            self.cpv.clone()
        }
    }

    /// The timestamp as `YYYY-MM-DD HH:MM:SS`, or as written when it has another shape.
    pub fn date(&self) -> String {
        let s = self.stamp.as_bytes();
        let ok = s.len() == 15
            && s[8] == b'-'
            && s.iter()
                .enumerate()
                .all(|(i, c)| i == 8 || c.is_ascii_digit());
        if ok {
            let t = &self.stamp;
            format!(
                "{}-{}-{} {}:{}:{}",
                &t[0..4],
                &t[4..6],
                &t[6..8],
                &t[9..11],
                &t[11..13],
                &t[13..15]
            )
        } else {
            self.stamp.clone()
        }
    }
}

/// `<log directory>/elog` below `--root`; the directory is `PORTUALE_LOGDIR`, else
/// `PORTAGE_LOGDIR`, else `var/log/portuale`.
pub(crate) fn elog_dir(common: &Common) -> PathBuf {
    let cfg = super::useflags::profile_config(&common.root);
    let dir = match cfg.logdir.as_deref() {
        Some(d) if !d.is_empty() => d.trim_start_matches('/'),
        _ => DEFAULT_LOGDIR,
    };
    common.root.join(dir).join("elog")
}

/// `category:pf:stamp.log` split into its three parts.
fn split_name(name: &str) -> Option<(&str, &str, &str)> {
    let stem = name.strip_suffix(".log")?;
    let (rest, stamp) = stem.rsplit_once(':')?;
    let (cat, pf) = rest.split_once(':')?;
    (!cat.is_empty() && !pf.is_empty() && !stamp.is_empty()).then_some((cat, pf, stamp))
}

/// Every elog file, newest first; `summary.log` comes last. Files in a
/// per-category subdirectory (`split-elog`) are found too. A missing
/// directory is an empty list.
///
/// # Errors
/// The directory exists but cannot be read.
pub(crate) fn list(common: &Common) -> Result<Vec<Elog>, String> {
    let dir = elog_dir(common);
    let mut found = Vec::new();
    let mut summary = None;
    let entries = match fs::read_dir(&dir) {
        Ok(e) => e,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(found),
        Err(e) => return Err(format!("{}: {e}", dir.display())),
    };
    for e in entries.flatten() {
        let path = e.path();
        let name = e.file_name().to_string_lossy().into_owned();
        let Ok(meta) = fs::symlink_metadata(&path) else {
            continue;
        };
        if meta.is_dir() {
            let cat = name;
            for f in fs::read_dir(&path)
                .map_err(|e| format!("{}: {e}", path.display()))?
                .flatten()
            {
                let fname = f.file_name().to_string_lossy().into_owned();
                if let Some((pf, stamp)) =
                    fname.strip_suffix(".log").and_then(|s| s.rsplit_once(':'))
                {
                    found.push(Elog {
                        path: f.path(),
                        cpv: format!("{cat}/{pf}"),
                        stamp: stamp.to_string(),
                    });
                }
            }
        } else if meta.is_file() && name == "summary.log" {
            summary = Some(Elog {
                path,
                cpv: String::new(),
                stamp: String::new(),
            });
        } else if meta.is_file()
            && let Some((cat, pf, stamp)) = split_name(&name)
        {
            found.push(Elog {
                path,
                cpv: format!("{cat}/{pf}"),
                stamp: stamp.to_string(),
            });
        }
    }
    found.sort_by(|a, b| b.stamp.cmp(&a.stamp).then_with(|| a.cpv.cmp(&b.cpv)));
    found.extend(summary);
    Ok(found)
}

/// How many `CLASS: phase` header lines of each class the text has, in
/// the order of [`CLASSES`].
pub(crate) fn class_counts(text: &str) -> [usize; 5] {
    let mut n = [0; 5];
    for line in text.lines() {
        if let Some((class, phase)) = line.split_once(": ")
            && !phase.is_empty()
            && !phase.contains(' ')
            && let Some(i) = CLASSES.iter().position(|c| *c == class)
        {
            n[i] += 1;
        }
    }
    n
}
