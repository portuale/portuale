//! The options every applet shares, taken off the command line before the
//! applet sees it. An applet never defines a flag with one of these names.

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
    let root = root
        .or_else(|| std::env::var_os("ROOT").map(PathBuf::from))
        .unwrap_or_else(|| PathBuf::from("/"));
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
}
