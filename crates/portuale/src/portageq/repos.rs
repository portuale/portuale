//! The repository commands: `get_repos`, `get_repo_path`,
//! `master_repositories`, `repositories_configuration`, the eclass and
//! license lookups, and the deprecated `portdir` / `portdir_overlay`.
//!
//! One reader serves them all: `portage_repo::find_repos_quiet`.

use std::path::{Path, PathBuf};

use portage_repo::RepoConfig;

/// Print Portage's usage error for a command with too few arguments.
fn insufficient(code: u8, on_stdout: bool) -> u8 {
    if on_stdout {
        println!("ERROR: insufficient parameters!");
    } else {
        eprintln!("ERROR: insufficient parameters!");
    }
    code
}

/// The PMS repository-name grammar: letters, digits, `_` and `-`, not
/// starting with a hyphen.
fn valid_repo_name(name: &str) -> bool {
    let mut chars = name.chars();
    matches!(chars.next(), Some(c) if c.is_ascii_alphanumeric() || c == '_')
        && chars.all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
}

fn load_repos(config_root: &Path) -> Result<Vec<RepoConfig>, u8> {
    portage_repo::find_repos_quiet(config_root).map_err(|e| {
        eprintln!("portageq: {e}");
        1
    })
}

/// Highest priority first, the order `get_repos` prints.
fn by_priority_desc(mut repos: Vec<RepoConfig>) -> Vec<RepoConfig> {
    repos.reverse();
    repos
}

/// A repo by resolved name or by alias.
fn find_repo<'a>(repos: &'a [RepoConfig], name: &str) -> Option<&'a RepoConfig> {
    repos
        .iter()
        .find(|r| r.name == name || r.aliases.iter().any(|a| a == name))
}

fn name_of_location<'a>(repos: &'a [RepoConfig], loc: &Path) -> Option<&'a str> {
    repos
        .iter()
        .find(|r| r.location == loc)
        .map(|r| r.name.as_str())
}

pub(super) fn get_repos(args: &[String]) -> u8 {
    let Some(eroot) = args.first() else {
        return insufficient(2, true);
    };
    match load_repos(Path::new(eroot)) {
        Ok(repos) => {
            let names: Vec<String> = by_priority_desc(repos)
                .into_iter()
                .map(|r| r.name)
                .collect();
            println!("{}", names.join(" "));
            0
        }
        Err(code) => code,
    }
}

/// `<eroot> <repo>+`: call `one(repos, repo_name)` per name, stopping at
/// an invalid name (2); an unknown repo prints an empty line and ends
/// with 1. `config_root` is where the repos are read from.
fn per_repo_names(
    config_root: &Path,
    names: &[String],
    mut one: impl FnMut(&[RepoConfig], &str) -> Option<String>,
) -> u8 {
    let repos = match load_repos(config_root) {
        Ok(r) => r,
        Err(code) => return code,
    };
    for name in names {
        if !valid_repo_name(name) {
            eprintln!("ERROR: invalid repository: {name}");
            return 2;
        }
        match one(&repos, name) {
            Some(line) => println!("{line}"),
            None => {
                println!();
                return 1;
            }
        }
    }
    0
}

pub(super) fn get_repo_path(args: &[String]) -> u8 {
    if args.len() < 2 {
        return insufficient(3, false);
    }
    // The path map has resolved names only, no aliases.
    per_repo_names(Path::new(&args[0]), &args[1..], |repos, name| {
        repos
            .iter()
            .find(|r| r.name == name)
            .map(|r| r.location.display().to_string())
    })
}

pub(super) fn master_repositories(args: &[String]) -> u8 {
    if args.len() < 2 {
        return insufficient(3, false);
    }
    per_repo_names(Path::new(&args[0]), &args[1..], |repos, name| {
        find_repo(repos, name).map(|r| {
            r.masters
                .iter()
                .filter_map(|m| name_of_location(repos, m))
                .collect::<Vec<_>>()
                .join(" ")
        })
    })
}

/// `repos.conf`-style text of the repos portuale resolved, ascending
/// priority. It shows the keys portuale parsed, not Portage's
/// `config_string()` byte for byte.
fn render_repos_conf(repos: &[RepoConfig]) -> String {
    let mut out = String::new();
    if let Some(main) = repos.iter().find(|r| r.is_main) {
        out.push_str(&format!("[DEFAULT]\nmain-repo = {}\n\n", main.name));
    }
    for r in repos {
        out.push_str(&format!("[{}]\n", r.name));
        out.push_str(&format!("location = {}\n", r.location.display()));
        let masters: Vec<&str> = r
            .masters
            .iter()
            .filter_map(|m| name_of_location(repos, m))
            .collect();
        if !masters.is_empty() {
            out.push_str(&format!("masters = {}\n", masters.join(" ")));
        }
        out.push_str(&format!("priority = {}\n", r.priority));
        if !r.aliases.is_empty() {
            out.push_str(&format!("aliases = {}\n", r.aliases.join(" ")));
        }
        if let Some(t) = &r.sync_type {
            out.push_str(&format!("sync-type = {t}\n"));
        }
        if let Some(u) = &r.sync_uri {
            out.push_str(&format!(
                "sync-uri = {}\n",
                crate::emerge_getbinpkg::hide_binhost_passwd(u)
            ));
        }
        out.push('\n');
    }
    out
}

pub(super) fn repositories_configuration(args: &[String]) -> u8 {
    let Some(eroot) = args.first() else {
        return insufficient(3, false);
    };
    match load_repos(Path::new(eroot)) {
        Ok(repos) => {
            print!("{}", render_repos_conf(&repos));
            0
        }
        Err(code) => code,
    }
}

/// Where the eclass and license commands read their repos: the process
/// config root, not the `<eroot>` argument.
fn env_repos() -> Result<Vec<RepoConfig>, u8> {
    load_repos(&portage_repo::config_root_from_env())
}

pub(super) fn available_eclasses(args: &[String]) -> u8 {
    if args.len() < 2 {
        return insufficient(3, false);
    }
    let repos = match env_repos() {
        Ok(r) => r,
        Err(code) => return code,
    };
    for name in &args[1..] {
        if !valid_repo_name(name) {
            eprintln!("ERROR: invalid repository: {name}");
            return 2;
        }
        let Some(repo) = find_repo(&repos, name) else {
            println!();
            return 1;
        };
        let mut names: Vec<String> = Vec::new();
        for dir in portage_repo::repo_eclass_chain(repo) {
            let Ok(rd) = std::fs::read_dir(dir.join("eclass")) else {
                continue;
            };
            for e in rd.flatten() {
                if let Some(stem) = e
                    .file_name()
                    .to_str()
                    .and_then(|n| n.strip_suffix(".eclass"))
                    && !names.iter().any(|n| n == stem)
                {
                    names.push(stem.to_string());
                }
            }
        }
        names.sort();
        println!("{}", names.join(" "));
    }
    0
}

/// `<eroot> <repo> <file>+` over a lookup chain: for each file the path
/// in the last tree that has it, else an empty line and rc 1. The eclass
/// command passes the override chain, the license command the plain
/// masters-plus-repo chain (licenses never consult `eclass-overrides`).
fn chain_file_paths(
    args: &[String],
    chain_of: fn(&RepoConfig) -> Vec<&Path>,
    file_of: impl Fn(&Path, &str) -> PathBuf,
) -> u8 {
    if args.len() < 3 {
        return insufficient(3, false);
    }
    if !valid_repo_name(&args[1]) {
        eprintln!("ERROR: invalid repository: {}", args[1]);
        return 2;
    }
    let repos = match env_repos() {
        Ok(r) => r,
        Err(code) => return code,
    };
    let Some(repo) = find_repo(&repos, &args[1]) else {
        println!();
        return 1;
    };
    let chain = chain_of(repo);
    let mut rc = 0;
    for file in &args[2..] {
        match chain
            .iter()
            .rev()
            .map(|dir| file_of(dir, file))
            .find(|p| p.exists())
        {
            Some(p) => println!("{}", p.display()),
            None => {
                println!();
                rc = 1;
            }
        }
    }
    rc
}

pub(super) fn eclass_path(args: &[String]) -> u8 {
    chain_file_paths(args, portage_repo::repo_eclass_chain, |dir, name| {
        dir.join("eclass").join(format!("{name}.eclass"))
    })
}

pub(super) fn license_path(args: &[String]) -> u8 {
    chain_file_paths(args, portage_repo::repo_tree_chain, |dir, name| {
        dir.join("licenses").join(name)
    })
}

pub(super) fn portdir(_args: &[String]) -> u8 {
    eprintln!(
        "WARNING: 'portageq portdir' is deprecated. Use the get_repo_path command instead. eg: \
         'portageq get_repo_path / gentoo' instead."
    );
    match env_repos() {
        Ok(repos) => {
            let main = repos.iter().find(|r| r.is_main);
            println!(
                "{}",
                main.map(|r| r.location.display().to_string())
                    .unwrap_or_default()
            );
            0
        }
        Err(code) => code,
    }
}

pub(super) fn portdir_overlay(_args: &[String]) -> u8 {
    eprintln!(
        "WARNING: 'portageq portdir_overlay' is deprecated. Use the get_repos and get_repo_path \
         commands or the repos_config command instead. eg: 'portageq repos_config /'"
    );
    match env_repos() {
        Ok(repos) => {
            let others: Vec<String> = repos
                .iter()
                .filter(|r| !r.is_main)
                .map(|r| r.location.display().to_string())
                .collect();
            println!("{}", others.join(" "));
            0
        }
        Err(code) => code,
    }
}
