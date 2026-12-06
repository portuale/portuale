//! The option table, the environment defaults and the up-front validations
//! of `emirrordist`.

use std::fs;
use std::path::{Path, PathBuf};

use crate::applets::args;

pub(super) const USAGE: &str = "usage: emirrordist --mirror --distfiles DIR [--repo NAME] [--dry-run] \
     [--delete] [--recycle-dir DIR] [--layout-conf FILE] [--whitelist-from FILE] \
     [--success-log F] [--failure-log F] [--deletion-log F]";
pub(super) const WITH_VALUE: &[&str] = &[
    "repo",
    "distfiles",
    "layout-conf",
    "config-root",
    "repositories-configuration",
    "strict-manifests",
    "recycle-dir",
    "whitelist-from",
    "success-log",
    "failure-log",
    "deletion-log",
    "changed-log",
    "scheduled-deletion-log",
    "j",
    "jobs",
    "l",
    "load-average",
    "tries",
    "temp-dir",
    "mirror-overrides",
    "mirror-skip",
    "restrict-mirror-exemptions",
    "fetch-log-dir",
    "distfiles-local",
    "distfiles-db",
    "content-db",
    "deletion-db",
    "deletion-delay",
    "recycle-db",
    "recycle-deletion-delay",
    "now",
    "seed",
];
pub(super) const FLAGS: &[&str] = &[
    "dry-run",
    "delete",
    "h",
    "help",
    "V",
    "version",
    "v",
    "verbose",
    "mirror",
    "ignore-default-opts",
    "ignore-use",
    "verify-existing-digest",
    "symlinks",
];

/// The parsed and validated command line.
pub(super) struct Opts {
    pub distfiles: PathBuf,
    pub help: bool,
    pub version: bool,
    pub dry_run: bool,
    pub delete: bool,
    /// The only action; without it the run is a usage error.
    pub mirror: bool,
    pub verbose: u8,
    pub jobs: usize,
    pub load_average: Option<f64>,
    pub tries: i64,
    pub config_root: Option<PathBuf>,
    pub repositories_configuration: Option<String>,
    pub strict_manifests: Option<bool>,
    pub repo: Option<String>,
    pub repo_name: String,
    pub repo_location: PathBuf,
    pub success_log: Option<PathBuf>,
    pub failure_log: Option<PathBuf>,
    pub deletion_log: Option<PathBuf>,
    pub scheduled_deletion_log: Option<PathBuf>,
    pub deletion_db: Option<PathBuf>,
    pub deletion_delay: Option<i64>,
    pub temp_dir: Option<PathBuf>,
    pub mirror_overrides: Option<PathBuf>,
    pub mirror_skip: Vec<String>,
    pub restrict_mirror_exemptions: Vec<String>,
    pub distfiles_local: Option<PathBuf>,
    pub distfiles_db: Option<PathBuf>,
    pub content_db: Option<PathBuf>,
    pub recycle_dir: Option<PathBuf>,
    pub recycle_db: Option<PathBuf>,
    pub recycle_deletion_delay: i64,
    pub fetch_log_dir: Option<PathBuf>,
    pub whitelist_from: Vec<PathBuf>,
    pub symlinks: bool,
    pub layout_conf: Option<PathBuf>,
    pub now: i64,
    pub seed: Option<u64>,
}

/// Parses and validates `argv`; `env` reads the environment.
///
/// # Errors
/// An unknown option, a missing value, or a value the original refuses.
pub(super) fn parse(argv: &[String], env: &dyn Fn(&str) -> Option<String>) -> Result<Opts, String> {
    let first = args::parse(argv, WITH_VALUE)?;
    let p = if first.has(&["ignore-default-opts"]) {
        first
    } else {
        match env("EMIRRORDIST_DEFAULT_OPTS") {
            Some(s) if !s.trim().is_empty() => {
                let mut combined: Vec<String> = s.split_whitespace().map(str::to_string).collect();
                combined.extend(argv.iter().cloned());
                args::parse(&combined, WITH_VALUE)?
            }
            _ => first,
        }
    };
    let known: Vec<&str> = WITH_VALUE.iter().chain(FLAGS).copied().collect();
    if let Some(bad) = p.unknown(&known) {
        return Err(format!("{bad} is not an option of emirrordist"));
    }
    if !p.pos.is_empty() {
        return Err(format!("no arguments are taken\n{USAGE}"));
    }
    let help = p.has(&["h", "help"]);
    let version = p.version_requested();
    let config_root = p.value(&["config-root"]).map(PathBuf::from);
    let repositories_configuration = p.value(&["repositories-configuration"]).map(str::to_string);
    let strict_manifests = match p.value(&["strict-manifests"]) {
        None => None,
        Some("y") => Some(true),
        Some("n") => Some(false),
        Some(s) => {
            return Err(format!("--strict-manifests {s:?} is not one of 'y' or 'n'"));
        }
    };
    if help || version {
        return Ok(Opts {
            distfiles: PathBuf::new(),
            help,
            version,
            dry_run: false,
            delete: false,
            mirror: false,
            verbose: 0,
            jobs: 1,
            load_average: None,
            tries: 10,
            config_root,
            repositories_configuration,
            strict_manifests,
            repo: p.value(&["repo"]).map(str::to_string),
            repo_name: String::new(),
            repo_location: PathBuf::new(),
            success_log: None,
            failure_log: None,
            deletion_log: None,
            scheduled_deletion_log: None,
            deletion_db: None,
            deletion_delay: None,
            temp_dir: None,
            mirror_overrides: None,
            mirror_skip: Vec::new(),
            restrict_mirror_exemptions: Vec::new(),
            distfiles_local: None,
            distfiles_db: None,
            content_db: None,
            recycle_dir: None,
            recycle_db: None,
            recycle_deletion_delay: 5_184_000,
            fetch_log_dir: None,
            whitelist_from: Vec::new(),
            symlinks: false,
            layout_conf: None,
            now: args::now(&p),
            seed: None,
        });
    }

    let distfiles = match p.value(&["distfiles"]) {
        Some(s) if writable_dir(s) => PathBuf::from(s),
        Some(s) => return Err(format!("--distfiles '{s}' is not a writable directory")),
        None => return Err(format!("--distfiles is needed\n{USAGE}")),
    };
    for opt in [
        "temp-dir",
        "fetch-log-dir",
        "distfiles-local",
        "recycle-dir",
    ] {
        if let Some(s) = p.value(&[opt])
            && !writable_dir(s)
        {
            return Err(format!("--{opt} '{s}' is not a writable directory"));
        }
    }
    if let Some(s) = p.value(&["mirror-overrides"])
        && !fs::metadata(s).is_ok_and(|m| m.is_file())
    {
        return Err(format!("--mirror-overrides '{s}' is not a readable file"));
    }
    let jobs = match p.value(&["j", "jobs"]) {
        None => 1,
        Some(s) => match s.parse::<usize>() {
            Ok(n) if n >= 1 => n,
            _ => return Err(format!("--jobs {s:?} is not a positive integer")),
        },
    };
    let tries = match p.value(&["tries"]) {
        None => 10,
        Some(s) => match s.parse::<i64>() {
            Ok(n) if n >= 0 => n,
            _ => return Err(format!("--tries {s:?} is not an integer")),
        },
    };
    let load_average = match p.value(&["l", "load-average"]) {
        None => None,
        Some(s) => match s.parse::<f64>() {
            Ok(f) if f.is_finite() => Some(f),
            _ => return Err(format!("--load-average {s:?} is not a number")),
        },
    };
    let recycle_deletion_delay =
        parse_int(&p, &["recycle-deletion-delay"], "--recycle-deletion-delay")?
            .unwrap_or(5_184_000);
    let now = args::now(&p);
    let seed = p.value(&["seed"]).and_then(|s| s.parse::<u64>().ok());
    let whitelist_from = whitelist_paths(&p)?;
    let deletion_db = p.value(&["deletion-db"]).map(PathBuf::from);
    let deletion_delay = parse_int(&p, &["deletion-delay"], "--deletion-delay")?;
    if deletion_delay.is_some() && deletion_db.is_none() {
        return Err("--deletion-delay requires --deletion-db".to_string());
    }
    if deletion_db.is_some() && deletion_delay.is_none() {
        return Err("--deletion-db requires --deletion-delay".to_string());
    }
    if p.value(&["scheduled-deletion-log"]).is_some() && deletion_db.is_none() {
        return Err("--scheduled-deletion-log requires --deletion-db".to_string());
    }
    if p.value(&["recycle-db"]).is_some() && p.value(&["recycle-dir"]).is_none() {
        return Err("--recycle-db requires --recycle-dir to be specified".to_string());
    }

    Ok(Opts {
        distfiles,
        help,
        version,
        dry_run: p.has(&["dry-run"]),
        delete: p.has(&["delete"]),
        mirror: p.has(&["mirror"]),
        verbose: p.count(&["v", "verbose"]).min(2) as u8,
        jobs,
        load_average,
        tries,
        config_root,
        repositories_configuration,
        strict_manifests,
        repo: p.value(&["repo"]).map(str::to_string),
        repo_name: String::new(),
        repo_location: PathBuf::new(),
        success_log: p.value(&["success-log"]).map(PathBuf::from),
        failure_log: p.value(&["failure-log"]).map(PathBuf::from),
        deletion_log: p.value(&["deletion-log"]).map(PathBuf::from),
        scheduled_deletion_log: p.value(&["scheduled-deletion-log"]).map(PathBuf::from),
        deletion_db,
        deletion_delay,
        temp_dir: p.value(&["temp-dir"]).map(PathBuf::from),
        mirror_overrides: p.value(&["mirror-overrides"]).map(PathBuf::from),
        mirror_skip: comma_list(p.value(&["mirror-skip"])),
        restrict_mirror_exemptions: comma_list(p.value(&["restrict-mirror-exemptions"])),
        distfiles_local: p.value(&["distfiles-local"]).map(PathBuf::from),
        distfiles_db: p.value(&["distfiles-db"]).map(PathBuf::from),
        content_db: p.value(&["content-db"]).map(PathBuf::from),
        recycle_dir: p.value(&["recycle-dir"]).map(PathBuf::from),
        recycle_db: p.value(&["recycle-db"]).map(PathBuf::from),
        recycle_deletion_delay,
        fetch_log_dir: p.value(&["fetch-log-dir"]).map(PathBuf::from),
        whitelist_from,
        symlinks: p.has(&["symlinks"]),
        layout_conf: p.value(&["layout-conf"]).map(PathBuf::from),
        now,
        seed,
    })
}

fn parse_int(p: &args::Parsed, names: &[&str], shown: &str) -> Result<Option<i64>, String> {
    match p.value(names) {
        None => Ok(None),
        Some(s) => match s.parse::<i64>() {
            Ok(n) => Ok(Some(n)),
            Err(_) => Err(format!("{shown} {s:?} is not an integer")),
        },
    }
}

fn comma_list(value: Option<&str>) -> Vec<String> {
    value
        .map(|v| {
            v.split(',')
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_string)
                .collect()
        })
        .unwrap_or_default()
}

/// The whitelist files named by `--whitelist-from`: a file as itself, a
/// directory walked like Portage's `_recursive_file_list`.
fn whitelist_paths(p: &args::Parsed) -> Result<Vec<PathBuf>, String> {
    let mut out = Vec::new();
    let values: Vec<&str> = p
        .opts
        .iter()
        .filter(|(n, _)| n == "whitelist-from")
        .filter_map(|(_, v)| v.as_deref())
        .collect();
    for x in values {
        let path = Path::new(x);
        if fs::metadata(path).is_err() {
            return Err(format!("--whitelist-from '{x}' is not readable"));
        }
        if path.is_file() {
            out.push(path.to_path_buf());
        } else if path.is_dir() {
            let files = recursive_files(path);
            for file in files {
                out.push(file);
            }
        } else {
            return Err(format!(
                "--whitelist-from '{x}' is not a regular file or a directory"
            ));
        }
    }
    Ok(out)
}

/// Reads every file below `dir` depth-first, one ascending sort per
/// directory, skipping dot files, `~` backups and VCS directories, like
/// Portage's `_recursive_file_list`.
fn recursive_files(dir: &Path) -> Vec<PathBuf> {
    fn walk(dir: &Path, out: &mut Vec<PathBuf>) {
        let Ok(entries) = fs::read_dir(dir) else {
            return;
        };
        let mut entries: Vec<_> = entries.flatten().collect();
        entries.sort_by_key(|e| e.file_name());
        for e in entries {
            let name = e.file_name().to_string_lossy().into_owned();
            if name.starts_with('.') || name.ends_with('~') {
                continue;
            }
            let path = e.path();
            if path.is_dir() {
                walk(&path, out);
            } else if path.is_file() {
                out.push(path);
            }
        }
    }
    let mut out = Vec::new();
    walk(dir, &mut out);
    out
}

/// Reads `--repositories-configuration` text: `[name]` sections with a
/// `location`, like `repos.conf`.
fn parse_repositories_text(text: &str) -> Vec<(String, PathBuf)> {
    let mut repos = Vec::new();
    let mut current: Option<String> = None;
    let mut location: Option<PathBuf> = None;
    let mut finish = |current: &mut Option<String>, location: &mut Option<PathBuf>| {
        if let (Some(name), Some(loc)) = (current.take(), location.take()) {
            repos.push((name, loc));
        }
    };
    for raw in text.lines() {
        let line = raw.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        if let Some(sec) = line.strip_prefix('[').and_then(|l| l.strip_suffix(']')) {
            finish(&mut current, &mut location);
            current = Some(sec.trim().to_string());
            continue;
        }
        if let Some((key, value)) = line.split_once('=')
            && key.trim() == "location"
        {
            location = Some(PathBuf::from(value.trim()));
        }
    }
    finish(&mut current, &mut location);
    repos
}

/// The single repository the run operates on, following the original's
/// default rule: an explicit `--repo`, else the only repository there is.
pub(super) fn resolve_repo(
    name: Option<&str>,
    config_root: &Path,
    text: Option<&str>,
) -> Result<(String, PathBuf), String> {
    let repos: Vec<(String, PathBuf)> = match text {
        Some(text) => parse_repositories_text(text),
        None => portage_repo::find_repos(config_root)
            .map_err(|e| e.to_string())?
            .into_iter()
            .map(|r| (r.name, r.location))
            .collect(),
    };
    match name {
        Some(name) => repos
            .into_iter()
            .find(|(n, _)| n == name)
            .ok_or_else(|| format!("Unable to locate repository named '{name}'")),
        None if repos.len() == 1 => Ok(repos.into_iter().next().unwrap()),
        None => Err("--repo option is required".to_string()),
    }
}

/// Whether `path` is a directory we may write to.
pub(super) fn writable_dir(path: &str) -> bool {
    let p = Path::new(path);
    p.is_dir() && fs::metadata(p).is_ok_and(|m| !m.permissions().readonly())
}

/// Whether the one-minute load at the start of `loadavg` is over `limit`.
fn over_limit(loadavg: &str, limit: f64) -> bool {
    loadavg
        .split_whitespace()
        .next()
        .and_then(|l| l.parse::<f64>().ok())
        .is_some_and(|l| l > limit)
}

/// Whether the one-minute load in `/proc/loadavg` is over `limit`; unreadable
/// means no.
pub(super) fn over_load(limit: Option<f64>) -> bool {
    let Some(limit) = limit else {
        return false;
    };
    fs::read_to_string("/proc/loadavg").is_ok_and(|t| over_limit(&t, limit))
}

#[cfg(test)]
pub(super) fn test_opts(repo_location: &Path) -> Opts {
    Opts {
        distfiles: PathBuf::new(),
        help: false,
        version: false,
        dry_run: false,
        delete: false,
        mirror: false,
        verbose: 0,
        jobs: 1,
        load_average: None,
        tries: 10,
        config_root: None,
        repositories_configuration: None,
        strict_manifests: None,
        repo: Some("gentoo".to_string()),
        repo_name: "gentoo".to_string(),
        repo_location: repo_location.to_path_buf(),
        success_log: None,
        failure_log: None,
        deletion_log: None,
        scheduled_deletion_log: None,
        deletion_db: None,
        deletion_delay: None,
        temp_dir: None,
        mirror_overrides: None,
        mirror_skip: Vec::new(),
        restrict_mirror_exemptions: Vec::new(),
        distfiles_local: None,
        distfiles_db: None,
        content_db: None,
        recycle_dir: None,
        recycle_db: None,
        recycle_deletion_delay: 5_184_000,
        fetch_log_dir: None,
        whitelist_from: Vec::new(),
        symlinks: false,
        layout_conf: None,
        now: 0,
        seed: None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn load_limit_is_strictly_over() {
        assert!(over_limit("12.5 1.0 0.5 1/100 4242\n", 10.0));
        assert!(!over_limit("10.0 1.0 0.5 1/100 4242\n", 10.0));
        assert!(!over_limit("not-a-load 1.0 0.5\n", 10.0));
    }

    #[test]
    fn repositories_text_is_read() {
        let repos =
            parse_repositories_text("[DEFAULT]\nmain-repo = gentoo\n\n[gentoo]\nlocation = /r/g\n");
        assert_eq!(repos, vec![("gentoo".to_string(), PathBuf::from("/r/g"))]);
    }
}
