//! Build-log warnings reported as QA notices after `install`.

use crate::ebuild_phases::PhaseNotes;
use std::io::Read as _;
use std::path::Path;
use std::sync::LazyLock;

static CONFIGURE_OPTS_RE: LazyLock<regex::Regex> = LazyLock::new(|| {
    regex::Regex::new(r"^configure: WARNING: [Uu]nrecognized options: (.*)")
        .expect("static regex is valid")
});
static JOBSERVER_RE: LazyLock<regex::Regex> = LazyLock::new(|| {
    regex::Regex::new(r"^g?make\[\d+\]: warning: jobserver unavailable:")
        .expect("static regex is valid")
});

/// What [`scan_build_log`] finds; the two Portage notices this module emits.
#[derive(Debug, Default, PartialEq, Eq)]
struct BuildLogQa {
    configure_options: Vec<String>,
    jobserver: Vec<String>,
}

/// Arguments of [`report_build_log_qa`].
pub(crate) struct ReportBuildLogQaArgs<'a> {
    pub(crate) log_path: Option<&'a Path>,
    pub(crate) build_info: &'a Path,
    pub(crate) notes: PhaseNotes<'a>,
}

/// Scans the build log after a successful `install` for the two warnings
/// Portage turns into QA notices.
/// Portage: doebuild.py, _check_build_log
pub(crate) fn report_build_log_qa(args: ReportBuildLogQaArgs<'_>) -> Result<(), String> {
    let ReportBuildLogQaArgs {
        log_path,
        build_info,
        notes,
    } = args;
    let Some(log_path) = log_path else {
        return Ok(());
    };
    let Ok(raw) = std::fs::read(log_path) else {
        return Ok(());
    };
    let bytes = if log_path.extension().and_then(|e| e.to_str()) == Some("gz") {
        let mut out = Vec::new();
        if flate2::read::MultiGzDecoder::new(&raw[..])
            .read_to_end(&mut out)
            .is_err()
        {
            eprintln!(
                "portage encountered a zlib error while reading the log file: '{}'",
                log_path.display()
            );
            return Ok(());
        }
        out
    } else {
        raw
    };
    let filter = qa_pattern_filter(&build_info.join("QA_CONFIGURE_OPTIONS"));
    let found = scan_build_log(&String::from_utf8_lossy(&bytes), filter.as_ref());
    let sections = [
        ("Unrecognized configure options", &found.configure_options),
        ("make jobserver unavailable", &found.jobserver),
    ];
    for (title, lines) in sections {
        if !lines.is_empty() {
            let mut text = vec![format!("QA Notice: {title}:"), String::new()];
            text.extend(lines.iter().map(|line| format!("\t{line}")));
            notes.qa(&text);
        }
    }
    Ok(())
}

/// Compiles the whitespace-separated `^...$` patterns of one QA filter file.
/// A missing or empty file yields `None`; a pattern Rust's regex refuses
/// (Python look-ahead is legal there) warns and is ignored, never failing
/// the build.
pub(crate) fn qa_pattern_filter(path: &Path) -> Option<regex::Regex> {
    let Ok(text) = std::fs::read_to_string(path) else {
        return None;
    };
    let patterns: Vec<&str> = text.split_whitespace().collect();
    if patterns.is_empty() {
        return None;
    }
    let pattern = if patterns.len() > 1 {
        let joined = patterns
            .iter()
            .map(|p| format!("({p})"))
            .collect::<Vec<_>>()
            .join("|");
        format!("^({joined})$")
    } else {
        format!("^{}$", patterns[0])
    };
    match regex::Regex::new(&pattern) {
        Ok(re) => Some(re),
        Err(e) => {
            eprintln!(
                "warning: invalid pattern in {}: {e}; ignoring the filter",
                path.display()
            );
            None
        }
    }
}

/// Splits a log into the two notice lists, dropping filtered configure options.
fn scan_build_log(text: &str, configure_filter: Option<&regex::Regex>) -> BuildLogQa {
    let mut found = BuildLogQa::default();
    for line in text.lines() {
        if let Some(caps) = CONFIGURE_OPTS_RE.captures(line) {
            for option in caps[1].split(", ") {
                if !configure_filter.is_some_and(|re| re.is_match(option)) {
                    found.configure_options.push(option.to_string());
                }
            }
        }
        if JOBSERVER_RE.is_match(line) {
            found.jobserver.push(line.to_string());
        }
    }
    found
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recognises_both_notice_patterns() {
        let log = "configure: WARNING: unrecognized options: --disable-zzz, --with-foo\n\
                   gmake[2]: warning: jobserver unavailable: using -j1.\n\
                   configure: WARNING: Unrecognized options: --bar\n";
        let found = scan_build_log(log, None);
        assert_eq!(
            found.configure_options,
            ["--disable-zzz", "--with-foo", "--bar"]
        );
        assert_eq!(
            found.jobserver,
            ["gmake[2]: warning: jobserver unavailable: using -j1."]
        );
    }

    #[test]
    fn qa_configure_options_filters_listed_options() {
        let filter = regex::Regex::new(r"^(--disable-zzz)$").unwrap();
        let found = scan_build_log(
            "configure: WARNING: unrecognized options: --disable-zzz, --keep-me\n",
            Some(&filter),
        );
        assert_eq!(found.configure_options, ["--keep-me"]);
    }

    #[test]
    fn unrelated_lines_are_ignored() {
        let found = scan_build_log("configure: WARNING: something else\nmake[1]: note\n", None);
        assert_eq!(found, BuildLogQa::default());
    }
}
