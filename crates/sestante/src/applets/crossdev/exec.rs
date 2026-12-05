//! Running the plan: the configuration under the root, then one `portuale
//! emerge` per step, verified before the next one starts.

use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use super::overlay::{inside, write_new};
use super::plan::Step;
use super::tuple::{Libc, Target, parse_tuple};

/// Where the steps write and which `portuale` runs them.
pub(super) struct ExecEnv {
    pub(super) root: PathBuf,
    pub(super) portuale: PathBuf,
}

/// The step that stopped the run; `status` is the child's exit code, if it ran.
pub(super) struct StepFailure {
    pub(super) step: String,
    pub(super) status: Option<i32>,
}

/// Writes the configuration, then merges every emerge step up to `upto`,
/// verifying each one.
///
/// # Errors
/// A configuration file cannot be written, `portuale` cannot run, a step exits
/// non-zero, or a step does not leave the files it should.
pub(super) fn run_steps(
    env: &ExecEnv,
    steps: &[Step],
    upto: u8,
    _out: &mut dyn Write,
) -> Result<(), StepFailure> {
    write_config(&env.root, steps).map_err(|e| StepFailure {
        step: format!("config: {e}"),
        status: None,
    })?;
    let Some(target) = target_of(steps) else {
        return Ok(());
    };
    for step in steps
        .iter()
        .filter(|s| s.kind == "emerge" && s.stage <= upto)
    {
        let mut cmd = Command::new(&env.portuale);
        cmd.arg("emerge").arg("--oneshot").args(&step.eopts);
        cmd.arg(&step.path);
        cmd.env("ROOT", &env.root)
            .env("PORTAGE_CONFIGROOT", &env.root)
            .stdout(Stdio::inherit())
            .stderr(Stdio::inherit());
        let status = cmd.status().map_err(|e| StepFailure {
            step: format!("{}: {e}", step.path),
            status: None,
        })?;
        if !status.success() {
            return Err(StepFailure {
                step: step.path.clone(),
                status: status.code(),
            });
        }
        verify(step, &env.root, &target).map_err(|e| StepFailure {
            step: e,
            status: None,
        })?;
    }
    Ok(())
}

/// Writes the `config` steps and the overlay's `profiles/categories` under
/// `root`, refusing any path that resolves outside it.
fn write_config(root: &Path, steps: &[Step]) -> Result<(), String> {
    let mut files: Vec<(PathBuf, String)> = Vec::new();
    if let Some(cat) = plan_category(steps) {
        let mut path = None;
        for step in steps
            .iter()
            .filter(|s| s.kind == "overlay-file" && s.path.ends_with("/profiles/categories"))
        {
            path = Some(root.join(step.path.trim_start_matches('/')));
        }
        if let Some(path) = path {
            let old = std::fs::read_to_string(&path).unwrap_or_default();
            let mut text = old.clone();
            if !old.lines().any(|l| l.trim() == cat) {
                if !text.is_empty() && !text.ends_with('\n') {
                    text.push('\n');
                }
                text.push_str(&cat);
                text.push('\n');
            }
            files.push((path, text));
        }
    }
    for step in steps.iter().filter(|s| s.kind == "config") {
        let path = root.join(step.path.trim_start_matches('/'));
        let line = step.text.trim_end();
        match files.iter_mut().find(|(p, _)| *p == path) {
            Some((_, text)) => {
                if !text.ends_with('\n') {
                    text.push('\n');
                }
                text.push_str(line);
                text.push('\n');
            }
            None => files.push((path, format!("{line}\n"))),
        }
    }
    let mut problems = Vec::new();
    for (path, _) in &files {
        let dir = path.parent().unwrap_or(root);
        if let Err(e) = inside(root, dir) {
            problems.push(e);
        }
        if std::fs::symlink_metadata(path).is_ok_and(|m| m.is_dir()) {
            problems.push(format!("{}: is a directory", path.display()));
        }
    }
    if !problems.is_empty() {
        return Err(problems.join("; "));
    }
    for (path, text) in &files {
        write_new(path, text)?;
    }
    Ok(())
}

/// The category the plan targets, from its first emerge or overlay link.
fn plan_category(steps: &[Step]) -> Option<String> {
    if let Some(cat) = steps
        .iter()
        .find(|s| s.kind == "emerge")
        .and_then(|s| s.path.split('/').next())
    {
        return Some(cat.to_string());
    }
    steps
        .iter()
        .find(|s| s.kind == "overlay-link")
        .and_then(|s| Path::new(&s.path).parent()?.file_name())
        .map(|n| n.to_string_lossy().into_owned())
}

/// The parsed target of the plan, read back from an emerge atom.
fn target_of(steps: &[Step]) -> Option<Target> {
    let cat = plan_category(steps)?;
    let tuple = cat.strip_prefix("cross-")?;
    parse_tuple(tuple).ok()
}

/// Checks the files the step should have left under `root`.
fn verify(step: &Step, root: &Path, t: &Target) -> Result<(), String> {
    let pn = package_of(&step.path);
    let tuple = &t.tuple;
    let need = |path: PathBuf| -> Result<(), String> {
        if path.is_file() {
            Ok(())
        } else {
            Err(format!("{}: missing after {}", path.display(), step.path))
        }
    };
    match pn {
        "binutils" => need(root.join(format!("usr/bin/{tuple}-ld"))),
        "linux-headers" => need(root.join(format!("usr/{tuple}/usr/include/linux/version.h"))),
        "gcc" => need(root.join(format!("usr/bin/{tuple}-gcc"))),
        "gdb" => need(root.join(format!("usr/bin/{tuple}-gdb"))),
        pn if pn == t.libc.package().1 => {
            need(root.join(format!("usr/{tuple}/usr/include/stdio.h")))?;
            let headers = step.eopts.iter().any(|o| o == "--nodeps");
            if headers || t.libc != Libc::Glibc {
                return Ok(());
            }
            let libs = ["lib", "lib64"].map(|d| root.join(format!("usr/{tuple}/{d}/libc.so.6")));
            if libs.iter().any(|p| p.is_file()) {
                Ok(())
            } else {
                Err(format!(
                    "{}: missing after {}",
                    libs[1].display(),
                    step.path
                ))
            }
        }
        _ => Ok(()),
    }
}

/// The package name of an atom, with any `=` and version selector removed.
fn package_of(atom: &str) -> &str {
    let atom = atom.strip_prefix('=').unwrap_or(atom);
    let Some((_, rest)) = atom.split_once('/') else {
        return atom;
    };
    let mut cut = rest.len();
    for (i, _) in rest.match_indices('-') {
        if rest[i + 1..].starts_with(|c: char| c.is_ascii_digit()) {
            cut = i;
            break;
        }
    }
    &rest[..cut]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn package_names_survive_a_version_selector() {
        assert_eq!(package_of("cross-x/binutils"), "binutils");
        assert_eq!(package_of("cross-x/linux-headers"), "linux-headers");
        assert_eq!(package_of("=cross-x/gcc-13.2.0*"), "gcc");
        assert_eq!(package_of("=cross-x/uclibc-ng-1.0*"), "uclibc-ng");
    }
}
