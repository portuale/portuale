//! The options every applet shares, taken off the command line before the
//! applet sees it. An applet never defines a flag with one of these names.

use std::cell::RefCell;
use std::path::PathBuf;

/// How results are written.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Output {
    /// The original tool's text.
    Text,
    /// One JSON object per result line.
    Json,
}

/// Which installed-package database to read.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum VdbSpec {
    /// `<root>/var/db/pkg`.
    Files,
    /// A SQLite database file.
    Sqlite(PathBuf),
    /// A redb database file.
    Redb(PathBuf),
}

/// The shared options.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Common {
    /// `--vdb=files|sqlite:PATH|redb:PATH`.
    pub vdb: VdbSpec,
    /// `--host=NAME`: run on a remote host.
    pub host: Option<String>,
    /// `--json`.
    pub output: Output,
    /// `--root=PATH`, or `$ROOT`, or `/`.
    pub root: PathBuf,
}

thread_local! {
    /// The root `split` returned and whether it came from `ROOT`.
    static SPLIT_ROOT: RefCell<Option<(PathBuf, bool)>> = const { RefCell::new(None) };
}

/// A directory from the settings that applets share.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ConfiguredDir {
    /// `PKGDIR`, default `/var/cache/binpkgs`.
    Pkg,
    /// `DISTDIR`, default `/var/cache/distfiles`.
    Dist,
}

impl Common {
    /// Whether the root came from `ROOT` in the environment rather than
    /// from `--root` or the default `/`.
    pub fn root_from_env(&self) -> bool {
        SPLIT_ROOT.with(|root| {
            root.borrow()
                .as_ref()
                .is_some_and(|(path, from_env)| *from_env && *path == self.root)
        })
    }
}

/// The root whose `etc/portage` holds the settings: `PORTAGE_CONFIGROOT`
/// when set, else `--root`/`/`. A `ROOT` from the environment names only the
/// target, as for `emerge`: the settings are the host's.
pub fn config_root(common: &Common) -> PathBuf {
    if let Some(v) = std::env::var_os("PORTAGE_CONFIGROOT").filter(|v| !v.is_empty()) {
        return PathBuf::from(v);
    }
    if common.root_from_env() {
        PathBuf::from("/")
    } else {
        common.root.clone()
    }
}

/// `PKGDIR` or `DISTDIR` from the settings below the config root.
///
/// An explicit `--root` joins the configured path below the root; a root
/// taken from `ROOT` in the environment leaves it a host path, as `emerge`
/// does.
///
/// # Errors
/// The settings cannot be read.
pub fn configured_dir(common: &Common, which: ConfiguredDir) -> Result<PathBuf, String> {
    let cfg = crate::applets::useflags::settings_config(&config_root(common), &common.root)?;
    let configured = match which {
        ConfiguredDir::Pkg if cfg.pkgdir.is_empty() => PathBuf::from("/var/cache/binpkgs"),
        ConfiguredDir::Pkg => PathBuf::from(&cfg.pkgdir),
        ConfiguredDir::Dist => portage_repo::distdir_from_config(&cfg),
    };
    Ok(resolve_configured(
        &configured,
        &common.root,
        common.root_from_env(),
    ))
}

fn resolve_configured(configured: &std::path::Path, root: &std::path::Path, host: bool) -> PathBuf {
    if host {
        configured.to_path_buf()
    } else {
        let rel = configured.to_string_lossy();
        root.join(rel.trim_start_matches('/'))
    }
}

/// Splits `args` into the shared options and what is left for the applet.
///
/// # Errors
/// A shared option with no value, or a `--vdb` value that is not
/// `files`, `sqlite:PATH` or `redb:PATH`.
pub fn split(args: &[String]) -> Result<(Common, Vec<String>), String> {
    let mut vdb = VdbSpec::Files;
    let mut host = None;
    let mut output = Output::Text;
    let mut root = None;
    let mut rest = Vec::new();
    let mut it = args.iter();
    while let Some(a) = it.next() {
        if a == "--" {
            rest.push(a.clone());
            rest.extend(it.by_ref().cloned());
            break;
        }
        let (name, inline) = match a.split_once('=') {
            Some((n, v)) if n.starts_with("--") => (n, Some(v.to_string())),
            _ => (a.as_str(), None),
        };
        let mut value = |flag: &str| match inline.clone().or_else(|| it.next().cloned()) {
            Some(v) => Ok(v),
            None => Err(format!("{flag} needs a value")),
        };
        match name {
            "--json" => output = Output::Json,
            "--host" => host = Some(value("--host")?),
            "--root" => root = Some(PathBuf::from(value("--root")?)),
            "--vdb" => vdb = parse_vdb(&value("--vdb")?)?,
            _ => rest.push(a.clone()),
        }
    }
    let (root, from_env) = match root {
        Some(root) => (root, false),
        None => match std::env::var_os("ROOT") {
            Some(root) => (PathBuf::from(root), true),
            None => (PathBuf::from("/"), false),
        },
    };
    SPLIT_ROOT.with(|r| *r.borrow_mut() = Some((root.clone(), from_env)));
    Ok((
        Common {
            vdb,
            host,
            output,
            root,
        },
        rest,
    ))
}

fn parse_vdb(v: &str) -> Result<VdbSpec, String> {
    match v.split_once(':') {
        None if v == "files" => Ok(VdbSpec::Files),
        Some(("sqlite", p)) if !p.is_empty() => Ok(VdbSpec::Sqlite(p.into())),
        Some(("redb", p)) if !p.is_empty() => Ok(VdbSpec::Redb(p.into())),
        _ => Err(format!(
            "--vdb {v:?}: expected files, sqlite:PATH or redb:PATH"
        )),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn s(v: &[&str]) -> Vec<String> {
        v.iter().map(|x| x.to_string()).collect()
    }

    #[test]
    fn shared_options_are_removed_and_the_rest_kept_in_order() {
        let (c, rest) = split(&s(&[
            "-Iv",
            "--json",
            "--root=/r",
            "--vdb",
            "sqlite:/x.db",
            "sed",
        ]))
        .unwrap();
        assert_eq!(c.output, Output::Json);
        assert_eq!(c.root, PathBuf::from("/r"));
        assert_eq!(c.vdb, VdbSpec::Sqlite("/x.db".into()));
        assert_eq!(rest, s(&["-Iv", "sed"]));
    }

    #[test]
    fn after_double_dash_nothing_is_taken() {
        let (c, rest) = split(&s(&["--", "--json"])).unwrap();
        assert_eq!(c.output, Output::Text);
        assert_eq!(rest, s(&["--", "--json"]));
    }

    #[test]
    fn bad_values_are_refused() {
        assert!(split(&s(&["--vdb=nope"])).is_err());
        assert!(split(&s(&["--vdb=sqlite:"])).is_err());
        assert!(split(&s(&["--host"])).is_err());
    }

    #[test]
    fn explicit_root_is_not_marked_as_from_the_environment() {
        let (c, _) = split(&s(&["--root=/r"])).unwrap();
        assert!(!c.root_from_env());
    }

    #[test]
    fn configured_dir_joins_an_explicit_root_and_keeps_a_host_path() {
        let root = std::path::Path::new("/image");
        let configured = std::path::Path::new("/var/cache/binpkgs");
        assert_eq!(
            resolve_configured(configured, root, false),
            std::path::PathBuf::from("/image/var/cache/binpkgs")
        );
        assert_eq!(
            resolve_configured(configured, root, true),
            std::path::PathBuf::from("/var/cache/binpkgs")
        );
    }
}
