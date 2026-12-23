//! `profile {show,list,set}`: the `make.profile` symlink, after eselect's
//! `profile` module. Only `set` writes, and only that one link.

use std::fs;
use std::io::Write;
use std::os::unix::fs::symlink;
use std::path::{Component, Path, PathBuf};

use super::eixprofile;
use crate::common::{Common, Output};
use crate::json;

const USAGE: &str = "usage: profile show [--brief]\n       profile list [--brief]\n       profile set [--force] <number|[repo:]name>";
const DEFAULT_REPO: &str = "gentoo";

/// A repository: its name and directory.
type Repo = (String, PathBuf);

/// Where the configuration and the repositories are.
struct Places {
    /// `ROOT`.
    root: PathBuf,
    /// `PORTAGE_CONFIGROOT`, else `ROOT`.
    config_root: PathBuf,
}

/// One line of a `profiles.desc` for the current architecture.
struct Target {
    repo: String,
    location: PathBuf,
    profile: String,
    status: String,
}

impl Target {
    fn label(&self) -> String {
        label(&self.repo, &self.profile)
    }

    fn dir(&self) -> PathBuf {
        self.location.join("profiles").join(&self.profile)
    }
}

/// `name`, or `repo:name` outside the main repository.
fn label(repo: &str, profile: &str) -> String {
    if repo == DEFAULT_REPO {
        profile.to_string()
    } else {
        format!("{repo}:{profile}")
    }
}

/// Runs the applet; 0 when done, 2 on any error.
pub fn run(common: &Common, argv: &[String], out: &mut dyn Write, err: &mut dyn Write) -> u8 {
    let brief = argv.iter().any(|a| a == "--brief");
    let words: Vec<&str> = argv
        .iter()
        .map(String::as_str)
        .filter(|a| *a != "--brief")
        .collect();
    if words.iter().any(|w| matches!(*w, "-h" | "--help")) {
        let _ = writeln!(out, "{USAGE}");
        return 0;
    }
    let config_root = std::env::var_os("PORTAGE_CONFIGROOT")
        .filter(|v| !v.is_empty())
        .map_or_else(|| common.root.clone(), PathBuf::from);
    let places = Places {
        root: common.root.clone(),
        config_root,
    };
    let output = (common.output == Output::Json, brief);
    let done = match words.as_slice() {
        ["show"] => show(&places, output, out, err),
        ["list"] => list(&places, output, out, err),
        ["set", "--force", target] => set(&places, target, true, err),
        ["set", target] if !target.starts_with('-') => set(&places, target, false, err),
        _ => Err(USAGE.to_string()),
    };
    match done {
        Ok(()) => 0,
        Err(e) => {
            let _ = writeln!(err, "profile: {e}");
            crate::EXIT_ERROR
        }
    }
}

fn warn(err: &mut dyn Write, message: &str) {
    let _ = writeln!(err, "profile: warning: {message}");
}

impl Places {
    /// The `make.profile` in use: the old `etc/make.profile` only when the
    /// one in `etc/portage` does not exist.
    fn link(&self, err: &mut dyn Write) -> PathBuf {
        let old = self.config_root.join("etc/make.profile");
        let new = self.config_root.join("etc/portage/make.profile");
        if !old.exists() {
            return new;
        }
        if new.exists() {
            warn(
                err,
                &format!("Both {} and {} exist.", old.display(), new.display()),
            );
            warn(err, &format!("Using {}.", new.display()));
            return new;
        }
        warn(err, &format!("Deprecated location {}.", old.display()));
        warn(
            err,
            &format!("The profile symlink should be at {}.", new.display()),
        );
        old
    }

    /// The configured repositories that exist, `gentoo` first, then by name.
    /// Absolute locations are below `ROOT`.
    fn repos(&self) -> Result<Vec<Repo>, String> {
        let configured =
            portage_repo::configured_repos(&self.config_root).map_err(|e| e.to_string())?;
        let mut repos: Vec<Repo> = Vec::new();
        for (section, location) in configured {
            let Some(location) = location else {
                continue;
            };
            let location = if location.is_relative() {
                self.config_root.join(location)
            } else {
                self.root
                    .join(location.strip_prefix("/").unwrap_or(&location))
            };
            if !location.is_dir() {
                continue;
            }
            let name = eixprofile::lines(&location.join("profiles/repo_name"))
                .into_iter()
                .next()
                .unwrap_or(section);
            if !repos.iter().any(|(n, _)| *n == name) {
                repos.push((name, location));
            }
        }
        repos.sort_by(|a, b| (a.0 != DEFAULT_REPO, &a.0).cmp(&(b.0 != DEFAULT_REPO, &b.0)));
        if repos.is_empty() {
            return Err("cannot get a list of repositories".into());
        }
        Ok(repos)
    }

    /// `ARCH` of the selected profile; on the running system without one, the
    /// architecture this program was built for.
    fn arch(&self, link: &Path, repos: &[Repo]) -> Result<String, String> {
        let chain = eixprofile::chain_from(link, repos, &aliases(repos));
        if let Ok(chain) = &chain
            && let Some(arch) = eixprofile::variable(chain, "ARCH").filter(|a| !a.is_empty())
        {
            return Ok(arch);
        }
        if self.root == Path::new("/")
            && let Some(arch) = build_arch()
        {
            return Ok(arch.to_string());
        }
        let why = chain.err().map(|e| format!(" ({e})")).unwrap_or_default();
        Err(format!(
            "cannot determine the architecture; is the make.profile symlink valid?{why}"
        ))
    }

    /// Every profile of the current architecture, in `list` order.
    fn targets(&self, link: &Path) -> Result<Vec<Target>, String> {
        let repos = self.repos()?;
        let arch = self.arch(link, &repos)?;
        let mut targets = Vec::new();
        for (repo, location) in repos {
            for (desc_arch, profile, status) in profiles_desc(&location) {
                if desc_arch == arch {
                    targets.push(Target {
                        repo: repo.clone(),
                        location: location.clone(),
                        profile,
                        status,
                    });
                }
            }
        }
        if targets.is_empty() {
            return Err("failed to get a list of valid profiles".into());
        }
        Ok(targets)
    }
}

/// The `layout.conf` aliases of `repos`, at their locations.
fn aliases(repos: &[Repo]) -> Vec<Repo> {
    repos
        .iter()
        .flat_map(|(_, location)| {
            portage_repo::layout_aliases(location)
                .into_iter()
                .map(|alias| (alias, location.clone()))
        })
        .collect()
}

/// Gentoo's name for the architecture of this build.
fn build_arch() -> Option<&'static str> {
    Some(match std::env::consts::ARCH {
        "x86_64" => "amd64",
        "x86" => "x86",
        "aarch64" => "arm64",
        "arm" => "arm",
        "loongarch64" => "loong",
        "powerpc64" => "ppc64",
        "powerpc" => "ppc",
        "riscv64" => "riscv",
        "s390x" => "s390",
        "sparc64" => "sparc",
        "m68k" => "m68k",
        "mips" | "mips64" => "mips",
        _ => return None,
    })
}

/// The `(arch, profile, status)` lines of a repository's `profiles.desc`.
fn profiles_desc(location: &Path) -> Vec<(String, String, String)> {
    let text = fs::read_to_string(location.join("profiles/profiles.desc")).unwrap_or_default();
    text.lines()
        .filter(|l| !l.starts_with(|c: char| c == '#' || c.is_whitespace()))
        .filter_map(|l| {
            let mut words = l.split_whitespace().map(str::to_string);
            Some((words.next()?, words.next()?, words.next()?))
        })
        .collect()
}

fn show(
    places: &Places,
    (as_json, brief): (bool, bool),
    out: &mut dyn Write,
    err: &mut dyn Write,
) -> Result<(), String> {
    let link = places.link(err);
    let mut shown = "(unset)".to_string();
    if link.is_symlink() {
        let real = fs::canonicalize(&link)
            .or_else(|_| fs::read_link(&link))
            .map_err(|e| format!("{}: {e}", link.display()))?;
        shown = real.display().to_string();
        for (repo, location) in places.repos()? {
            let Ok(profiles) = fs::canonicalize(location.join("profiles")) else {
                continue;
            };
            if let Ok(profile) = real.strip_prefix(profiles) {
                shown = label(&repo, &profile.to_string_lossy());
                break;
            }
        }
    }
    if as_json {
        let _ = writeln!(
            out,
            "{}",
            json::object(&[("profile", json::string(&shown))])
        );
        return Ok(());
    }
    if !brief {
        let _ = writeln!(out, "Current {} symlink:", link.display());
    }
    let _ = writeln!(out, "  {shown}");
    Ok(())
}

fn list(
    places: &Places,
    (as_json, brief): (bool, bool),
    out: &mut dyn Write,
    err: &mut dyn Write,
) -> Result<(), String> {
    let link = places.link(err);
    let targets = places.targets(&link)?;
    let active = fs::canonicalize(&link).ok();
    if !as_json && !brief {
        let _ = writeln!(out, "Available profile symlink targets:");
    }
    for (number, t) in (1..).zip(&targets) {
        let is_active = active.is_some() && fs::canonicalize(t.dir()).ok() == active;
        let line = if as_json {
            json::object(&[
                ("number", number.to_string()),
                ("profile", json::string(&t.label())),
                ("status", json::string(&t.status)),
                ("active", is_active.to_string()),
            ])
        } else if brief {
            t.label()
        } else {
            let pad = 4usize.saturating_sub(number.to_string().len());
            let mark = if is_active { " *" } else { "" };
            format!("  [{number}]{:pad$}{} ({}){mark}", "", t.label(), t.status)
        };
        let _ = writeln!(out, "{line}");
    }
    Ok(())
}

/// The repository and profile `word` names: a number of `list`, or a name
/// that `profiles.desc` gives to this architecture (`force` skips that).
fn choose(
    places: &Places,
    link: &Path,
    word: &str,
    force: bool,
    err: &mut dyn Write,
) -> Result<(PathBuf, String), String> {
    if !word.is_empty() && word.bytes().all(|b| b.is_ascii_digit()) {
        let mut targets = places.targets(link)?;
        let index = word
            .parse::<usize>()
            .ok()
            .filter(|n| (1..=targets.len()).contains(n))
            .ok_or_else(|| format!("number out of range: {word}"))?;
        let t = targets.swap_remove(index - 1);
        if t.status == "exp" {
            warn(err, &format!("Profile {} is experimental", t.profile));
        }
        return Ok((t.location, t.profile));
    }
    let (repo, profile) = word.split_once(':').unwrap_or((DEFAULT_REPO, word));
    let repo = if repo.is_empty() { DEFAULT_REPO } else { repo };
    let repos = places.repos()?;
    let location = repos
        .iter()
        .find(|(name, _)| name == repo)
        .map(|(_, location)| location.clone())
        .ok_or_else(|| format!("no repository named {repo}"))?;
    if !force {
        let arch = places.arch(link, &repos)?;
        if !profiles_desc(&location)
            .iter()
            .any(|(a, p, _)| *a == arch && p == profile)
        {
            return Err(format!("{profile} is not a valid profile for {arch}"));
        }
    }
    Ok((location, profile.to_string()))
}

fn set(places: &Places, word: &str, force: bool, err: &mut dyn Write) -> Result<(), String> {
    let link = places.link(err);
    if link.exists() && !link.is_symlink() {
        return Err(format!("{} exists but is not a symlink", link.display()));
    }
    let (location, profile) = choose(places, &link, word, force, err)?;
    let below = Path::new(&profile)
        .components()
        .all(|c| matches!(c, Component::Normal(_)));
    if profile.is_empty() || !below {
        return Err(format!("target {word:?} doesn't appear to be valid"));
    }
    let dir = location.join("profiles").join(&profile);
    if !dir.is_dir() {
        return Err(format!("no profile directory for target {profile:?}"));
    }
    if let Ok(text) = fs::read_to_string(dir.join("deprecated")) {
        warn(err, &format!("Profile {profile} is deprecated"));
        if let Some(upgrade) = text.lines().next().filter(|l| !l.is_empty()) {
            warn(err, &format!("Recommending upgrade to {upgrade}"));
        }
    }
    replace_link(&link, &location, &profile)?;
    let inside = match (fs::canonicalize(&link), fs::canonicalize(&places.root)) {
        (Ok(real), Ok(root)) => real.starts_with(root),
        _ => false,
    };
    if !inside && !force {
        warn(
            err,
            &format!("Strange path. Check {} symlink", link.display()),
        );
    }
    Ok(())
}

/// Points `link` at the profile with a relative target. A new link is renamed
/// over the old one, so there is a `make.profile` at every moment.
fn replace_link(link: &Path, location: &Path, profile: &str) -> Result<(), String> {
    let fail = |p: &Path, e: std::io::Error| format!("{}: {e}", p.display());
    let parent = link.parent().unwrap_or(Path::new("/"));
    let from = fs::canonicalize(parent).map_err(|e| fail(parent, e))?;
    let to = fs::canonicalize(location).map_err(|e| fail(location, e))?;
    let target = relative(&from, &to).join("profiles").join(profile);
    let new = parent.join(format!(".make.profile.{}", std::process::id()));
    symlink(target, &new).map_err(|e| fail(&new, e))?;
    fs::rename(&new, link).map_err(|e| {
        let _ = fs::remove_file(&new);
        format!("couldn't set a new {} symlink: {e}", link.display())
    })
}

/// The path from the directory `from` to `to`; both are canonical.
fn relative(from: &Path, to: &Path) -> PathBuf {
    let shared = from
        .components()
        .zip(to.components())
        .take_while(|(a, b)| a == b)
        .count();
    let mut path: PathBuf = from.components().skip(shared).map(|_| "..").collect();
    path.extend(to.components().skip(shared));
    path
}
