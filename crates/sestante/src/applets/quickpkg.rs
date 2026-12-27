//! `quickpkg`: Portage's `bin/quickpkg` command line over the shared build in
//! [`super::qpkg::build`]. The build is Portage-faithful (D7): it writes the
//! `Packages` index, honours `CONFIG_PROTECT` and `BINPKG_FORMAT`, and takes
//! `$PKGDIR` from the config chain -- no `-P`.

use std::collections::HashSet;
use std::io::Write;
use std::path::Path;

use portage_world::{SetError, SetResolver};

use super::args::{self, Parsed};
use super::qpkg::{BuildOpts, build};
use super::useflags;
use crate::binpkgs;
use crate::common::Common;

const USAGE: &str = "usage: quickpkg [--include-config=y|n] [--include-unmodified-config=y|n] \
                     [--umask=MODE] [--ignore-default-opts] <atom>...";
const KNOWN: &[&str] = &[
    "h",
    "help",
    "V",
    "version",
    "umask",
    "ignore-default-opts",
    "include-config",
    "include-unmodified-config",
];

/// Runs `quickpkg`; 0 when the selected packages were built, 1 when nothing
/// matched or a package failed, 2 on a usage or database error.
pub fn run(common: &Common, argv: &[String], out: &mut dyn Write, err: &mut dyn Write) -> u8 {
    // `QUICKPKG_DEFAULT_OPTS` is prepended (so the command line wins) unless
    // `--ignore-default-opts` is on the command line.
    let mut merged: Vec<String> = Vec::new();
    if !argv.iter().any(|a| a == "--ignore-default-opts") {
        merged.extend(shlex(&default_opts(&common.root)));
    }
    merged.extend(argv.iter().cloned());
    let p = match args::parse(
        &merged,
        &["umask", "include-config", "include-unmodified-config"],
    ) {
        Ok(p) => p,
        Err(e) => return fail(err, &e),
    };
    if p.has(&["h", "help"]) {
        let _ = writeln!(out, "{USAGE}");
        return 0;
    }
    if let Some(rc) = args::write_version(&p, "quickpkg", out) {
        return rc;
    }
    if let Some(bad) = p.unknown(KNOWN) {
        return fail(err, &format!("{bad} is not an option of quickpkg"));
    }
    let include_config = match yes_no(&p, &["include-config"]) {
        Ok(v) => v,
        Err(e) => return fail(err, &e),
    };
    let include_unmodified_config = match yes_no(&p, &["include-unmodified-config"]) {
        Ok(v) => v,
        Err(e) => return fail(err, &e),
    };
    let umask = match p.value(&["umask"]) {
        Some(v) => match u32::from_str_radix(v, 8) {
            Ok(m) => Some(m),
            Err(_) => return fail(err, &format!("invalid umask: {v}")),
        },
        None => Some(0o077),
    };
    if p.pos.is_empty() {
        return fail(err, "no packages atoms given");
    }
    let pkgdir = match binpkgs::pkgdir(common, None) {
        Ok(dir) => dir,
        Err(e) => return fail(err, &e),
    };
    let o = BuildOpts {
        pkgdir,
        include_config,
        include_unmodified_config,
        umask,
        pretend: false,
    };
    let atoms = match expand_sets(common, &p.pos) {
        Ok(atoms) => atoms,
        Err(e) => return fail(err, &e.to_string()),
    };
    build(common, &atoms, &o, out, err)
}

fn fail(err: &mut dyn Write, msg: &str) -> u8 {
    let _ = writeln!(err, "quickpkg: {msg}");
    crate::EXIT_ERROR
}

/// Replaces each `@set` argument with its member atoms; an empty set stays as
/// typed, so `build` reports it unmatched.
// Portage: bin/quickpkg, quickpkg_set; _sets/__init__.py
fn expand_sets(common: &Common, atoms: &[String]) -> Result<Vec<String>, SetError> {
    if !atoms.iter().any(|a| a.starts_with('@')) {
        return Ok(atoms.to_vec());
    }
    let root = &common.root;
    let config = useflags::profile_config(root);
    let repos = portage_repo::find_repos(root).unwrap_or_default();
    let sets = SetResolver::new(root, root, &repos, &config);
    let mut out = Vec::new();
    for arg in atoms {
        let mut members = match arg.strip_prefix('@') {
            Some(name) => sets.expand_set(name)?.atoms,
            None => Vec::new(),
        };
        let mut seen = HashSet::new();
        members.retain(|a| seen.insert(a.clone()));
        if members.is_empty() {
            members.push(arg.clone());
        }
        out.extend(members);
    }
    Ok(out)
}

/// The `y`/`n` value of one Portage option (`choices=["y","n"]`, default
/// `n`).
fn yes_no(p: &Parsed, names: &[&str]) -> Result<bool, String> {
    match p.value(names) {
        None | Some("n") => Ok(false),
        Some("y") => Ok(true),
        Some(other) => Err(format!("--{}: expected y or n, got {other:?}", names[0])),
    }
}

/// `QUICKPKG_DEFAULT_OPTS` from Portage's settings stack: the calling
/// environment over `make.conf` (Portage's `bin/quickpkg` reads it through
/// `settings.get`).
fn default_opts(root: &Path) -> String {
    if let Ok(v) = std::env::var("QUICKPKG_DEFAULT_OPTS") {
        return v;
    }
    super::useflags::profile_config(root)
        .other_vars
        .get("QUICKPKG_DEFAULT_OPTS")
        .cloned()
        .unwrap_or_default()
}

/// Python `shlex.split` for the default-options string: whitespace separates
/// words and single or double quotes group them. Backslash escapes are left
/// alone (the strings in practice are option lists, not shell code).
fn shlex(text: &str) -> Vec<String> {
    let mut words = Vec::new();
    let mut word = String::new();
    let mut started = false;
    let mut quote = None;
    for c in text.chars() {
        match quote {
            Some(q) if c == q => quote = None,
            Some(_) => word.push(c),
            None if c == '\'' || c == '"' => {
                quote = Some(c);
                started = true;
            }
            None if c.is_whitespace() => {
                if started {
                    words.push(std::mem::take(&mut word));
                    started = false;
                }
            }
            None => {
                word.push(c);
                started = true;
            }
        }
    }
    if started {
        words.push(word);
    }
    words
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::common::{Output, VdbSpec};

    #[test]
    fn sets_expand_world_installed_and_a_custom_set_file() {
        let root = portage_util::TempDir::new("quickpkg-sets");
        let root_path = root.path();
        std::fs::create_dir_all(root_path.join("var/lib/portage")).unwrap();
        std::fs::write(root_path.join("var/lib/portage/world"), "dev-libs/a\n").unwrap();
        std::fs::write(root_path.join("var/lib/portage/world_sets"), "@myset\n").unwrap();
        let sets = root_path.join("etc/portage/sets");
        std::fs::create_dir_all(&sets).unwrap();
        std::fs::write(sets.join("myset"), "dev-libs/b\n@nested\n").unwrap();
        std::fs::write(sets.join("nested"), "dev-libs/c\n").unwrap();
        let entry = root_path.join("var/db/pkg/dev-libs/d-1");
        std::fs::create_dir_all(&entry).unwrap();
        std::fs::write(entry.join("SLOT"), "0\n").unwrap();
        let common = Common {
            vdb: VdbSpec::Files,
            host: None,
            output: Output::Text,
            root: root_path.to_path_buf(),
        };
        assert_eq!(
            expand_sets(&common, &["@world".to_string()]).unwrap(),
            ["dev-libs/a", "dev-libs/b", "dev-libs/c"]
        );
        assert_eq!(
            expand_sets(&common, &["@installed".to_string()]).unwrap(),
            ["dev-libs/d:0"]
        );
        assert_eq!(
            expand_sets(&common, &["dev-libs/a".to_string(), "@unknown".to_string()]),
            Err(SetError::Missing("unknown".to_string()))
        );
    }

    #[test]
    fn default_options_split_like_shlex() {
        assert_eq!(
            shlex("--include-config=y --umask='0 77' \"--include-unmodified-config=y\""),
            [
                "--include-config=y",
                "--umask=0 77",
                "--include-unmodified-config=y"
            ]
        );
        assert!(shlex("   ").is_empty());
    }
}
