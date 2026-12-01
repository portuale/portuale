//! The config queries: `envvar`, the single-value commands, `colormap`,
//! `vdb_path` and the CONFIG_PROTECT pair `is_protected` /
//! `filter_protected`.

use std::io::BufRead;
use std::path::{Path, PathBuf};

use portage_profile::Config;

/// The resolved config of the process roots, or the error printed.
fn load() -> Result<Config, u8> {
    let config_root = portage_repo::config_root_from_env();
    let root = portage_repo::root_from_env();
    crate::pretend::load_config_quiet(&config_root, &root).map_err(|e| {
        eprintln!("portageq: {e}");
        1
    })
}

/// The incremental variables take their fold, everything else the
/// process environment first and then the files (the `emerge --info`
/// layer order).
fn lookup(config: &Config, key: &str) -> Option<String> {
    if matches!(
        key,
        "CONFIG_PROTECT" | "CONFIG_PROTECT_MASK" | "ENV_UNSET" | "FEATURES"
    ) && let Some(v) = config.resolved_incremental(key)
    {
        return Some(v.join(" "));
    }
    std::env::var(key)
        .ok()
        .or_else(|| config.other_vars.get(key).cloned())
        .or_else(|| (key == "PKGDIR").then(|| config.pkgdir.clone()))
}

/// Python's `shlex.quote`.
fn shlex_quote(s: &str) -> String {
    let safe = |c: char| c.is_ascii_alphanumeric() || "@%+=:,./-_".contains(c);
    if !s.is_empty() && s.chars().all(safe) {
        s.to_string()
    } else {
        format!("'{}'", s.replace('\'', "'\"'\"'"))
    }
}

pub(super) fn envvar(args: &[String]) -> u8 {
    let verbose = args.iter().any(|a| a == "-v");
    let names: Vec<&String> = args.iter().filter(|a| *a != "-v").collect();
    if names.is_empty() {
        println!("ERROR: insufficient parameters!");
        return 2;
    }
    let config = match load() {
        Ok(c) => c,
        Err(code) => return code,
    };
    let mut rc = 0;
    for arg in names {
        if matches!(arg.as_str(), "PORTDIR" | "PORTDIR_OVERLAY" | "SYNC") {
            eprintln!(
                "WARNING: 'portageq envvar {arg}' is deprecated. Use any of \
                 'get_repos, get_repo_path, repos_config' instead."
            );
        }
        let keys: Vec<String> = match arg.strip_suffix('*') {
            Some(prefix) => {
                let mut keys: Vec<String> = config
                    .other_vars
                    .keys()
                    .cloned()
                    .chain(std::env::vars().map(|(k, _)| k))
                    .filter(|k| k.starts_with(prefix))
                    .collect();
                keys.sort();
                keys.dedup();
                keys
            }
            None => vec![arg.clone()],
        };
        for key in keys {
            let value = lookup(&config, &key).unwrap_or_else(|| {
                rc = 1;
                String::new()
            });
            if verbose {
                println!("{key}={}", shlex_quote(&value));
            } else {
                println!("{value}");
            }
        }
    }
    rc
}

fn print_var(key: &str) -> u8 {
    match load() {
        Ok(config) => {
            println!("{}", lookup(&config, key).unwrap_or_default());
            0
        }
        Err(code) => code,
    }
}

pub(super) fn pkgdir(_args: &[String]) -> u8 {
    print_var("PKGDIR")
}
pub(super) fn distdir(_args: &[String]) -> u8 {
    print_var("DISTDIR")
}
pub(super) fn gentoo_mirrors(_args: &[String]) -> u8 {
    print_var("GENTOO_MIRRORS")
}
pub(super) fn config_protect(_args: &[String]) -> u8 {
    print_var("CONFIG_PROTECT")
}
pub(super) fn config_protect_mask(_args: &[String]) -> u8 {
    print_var("CONFIG_PROTECT_MASK")
}

pub(super) fn colormap(_args: &[String]) -> u8 {
    println!("{}", crate::color::phase_colormap_export());
    0
}

/// The installed-package database, as a directory path: always the files
/// layout's `<eroot>/var/db/pkg`, so a script that walks it keeps working
/// on a database-backed root.
pub(super) fn vdb_path(_args: &[String]) -> u8 {
    let eroot = portage_repo::root_from_env();
    use portage_vdb::InstalledDb;
    let dir = portage_vdb::FilesDb::new(&eroot).vdb_dir();
    println!("{}", dir.unwrap_or_default().display());
    0
}

/// `ConfigProtect` over the resolved lists, for the `<eroot>` argument.
struct Protect {
    eroot: String,
    protect: String,
    mask: String,
    cwd: Option<PathBuf>,
}

impl Protect {
    fn new(eroot: &str) -> Result<Self, u8> {
        let config = load()?;
        Ok(Self {
            eroot: eroot.to_string(),
            protect: lookup(&config, "CONFIG_PROTECT").unwrap_or_default(),
            mask: lookup(&config, "CONFIG_PROTECT_MASK").unwrap_or_default(),
            cwd: std::env::current_dir().ok(),
        })
    }

    /// `Ok(protected)`, or the error line to print.
    fn check(&self, file: &str) -> Result<bool, &'static str> {
        let mut f = crate::info_files::normalize_path(file);
        if !f.starts_with('/') {
            let cwd = self.cwd.as_ref().ok_or("ERROR: cwd does not exist!")?;
            f = crate::info_files::normalize_path(&format!("{}/{f}", cwd.display()));
        }
        if !f.starts_with(&self.eroot) {
            return Err("ERROR: file paths must begin with <eroot>!");
        }
        Ok(crate::ebuild_merge::is_protected(
            Path::new(&self.eroot),
            &self.protect,
            &self.mask,
            Path::new(&f),
        ))
    }
}

pub(super) fn is_protected(args: &[String]) -> u8 {
    if args.len() != 2 {
        eprintln!("ERROR: expected 2 parameters, got {}!", args.len());
        return 2;
    }
    let p = match Protect::new(&args[0]) {
        Ok(p) => p,
        Err(code) => return code,
    };
    match p.check(&args[1]) {
        Ok(true) => 0,
        Ok(false) => 1,
        Err(msg) => {
            eprintln!("{msg}");
            2
        }
    }
}

pub(super) fn filter_protected(args: &[String]) -> u8 {
    if args.len() != 1 {
        eprintln!("ERROR: expected 1 parameter, got {}!", args.len());
        return 2;
    }
    let p = match Protect::new(&args[0]) {
        Ok(p) => p,
        Err(code) => return code,
    };
    let mut errors = 0;
    for line in std::io::stdin().lock().lines().map_while(Result::ok) {
        match p.check(&line) {
            Ok(true) => println!("{line}"),
            Ok(false) => {}
            Err(msg) => {
                eprintln!("{msg}");
                errors += 1;
            }
        }
    }
    if errors > 0 { 2 } else { 0 }
}
