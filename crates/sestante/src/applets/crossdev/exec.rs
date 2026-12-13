//! Running the plan: the configuration under the root, then one `portuale
//! emerge` per step, verified before the next one starts.

use std::fs;
use std::io::Write;
use std::os::unix::fs::symlink;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use super::abi;
use super::overlay::{inside, write_new};
use super::plan::Step;
use super::tuple::{Libc, Target, parse_tuple};

/// Where the steps write and which `portuale` runs them, plus what `--clean`
/// needs: the plan's emerge steps, the overlay and the output form.
pub(super) struct ExecEnv {
    pub(super) root: PathBuf,
    pub(super) portuale: PathBuf,
    /// The plan's emerge steps as `(step name, atom)`, in build order.
    pub(super) emerge: Vec<(String, String)>,
    /// The overlay directory, in-system.
    pub(super) overlay: String,
    /// `--json`.
    pub(super) json: bool,
}

/// The step that stopped the run; `status` is the child's exit code, if it ran.
pub(super) struct StepFailure {
    pub(super) step: String,
    pub(super) status: Option<i32>,
    /// Why a step failed without an exit code, as a verify or config message.
    pub(super) detail: String,
}

/// Writes `metadata/md5-cache` for the overlay's packages, so the steps do not
/// each pay one `depend` phase per ebuild version. A failure only costs that
/// time, so it is reported and the run goes on.
fn write_md5_cache(env: &ExecEnv) {
    let status = Command::new(&env.portuale)
        .args(["emerge", "--regen"])
        .env("ROOT", &env.root)
        .env("PORTAGE_CONFIGROOT", &env.root)
        .stdout(Stdio::null())
        .stderr(Stdio::inherit())
        .status();
    match status {
        Ok(status) if status.success() => {}
        Ok(status) => eprintln!(
            "crossdev: emerge --regen failed ({status}); the steps will run the depend phase instead"
        ),
        Err(e) => eprintln!(
            "crossdev: {}: {e}; the steps will run the depend phase instead",
            env.portuale.display()
        ),
    }
}

/// Writes the configuration, then merges every emerge step up to `upto`,
/// verifying each one and recording the finished ones in a progress marker.
///
/// Before the first merge it writes the overlay's `metadata/md5-cache` through
/// `portuale emerge --regen`.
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
    let Some(target) = target_of(steps) else {
        return Err(failure(
            "plan",
            "the plan names no target tuple".to_string(),
        ));
    };
    write_config(&env.root, &env.overlay, steps, &target).map_err(|e| failure("config", e))?;
    let live = super::is_live_root(&env.root);
    let cat = target.category();
    let done = read_marker(&env.root, &target.tuple).map_err(|e| failure("progress marker", e))?;
    let pending =
        |s: &&Step| s.kind == "emerge" && s.stage <= upto && !done.iter().any(|d| d == s.name);
    if steps.iter().any(|s| pending(&s)) {
        write_md5_cache(env);
    }
    for step in steps
        .iter()
        .filter(|s| s.kind == "emerge" && s.stage <= upto)
    {
        if done.iter().any(|d| d == step.name) {
            continue;
        }
        set_use(
            &env.root,
            &cat,
            package_of(&step.path),
            step.use_line.as_deref(),
        )
        .map_err(|e| failure(step.name, e))?;
        let mut cmd = Command::new(&env.portuale);
        cmd.arg("emerge").arg("--oneshot");
        // A disposable root's VDB is empty, so without `--nodeps` the child
        // resolves and merges the host's build-dependency tree there.
        if !live && !step.eopts.iter().any(|o| o == "--nodeps") {
            cmd.arg("--nodeps");
        }
        cmd.args(&step.eopts);
        cmd.arg(&step.path);
        // The target's binutils sit in the root, not on the host: gcc's
        // configure looks them up on `PATH`.
        if !live {
            let path = std::env::var_os("PATH").unwrap_or_default();
            let mut dirs = vec![env.root.join("usr/bin")];
            dirs.extend(std::env::split_paths(&path));
            if let Ok(joined) = std::env::join_paths(dirs) {
                cmd.env("PATH", joined);
            }
            if let Some(libs) = binutils_library_path(&env.root, &target.tuple) {
                cmd.env("LD_LIBRARY_PATH", libs);
            }
        }
        cmd.env("ROOT", &env.root)
            .env("PORTAGE_CONFIGROOT", &env.root)
            .stdout(Stdio::inherit())
            .stderr(Stdio::inherit());
        let status = cmd
            .status()
            .map_err(|e| failure(step.name, format!("{}: {e}", env.portuale.display())))?;
        if !status.success() {
            return Err(StepFailure {
                step: step.name.to_string(),
                status: status.code(),
                detail: String::new(),
            });
        }
        verify(step, &env.root, &target).map_err(|e| failure(step.name, e))?;
        if !live {
            relink_absolute_tools(&env.root, &target.tuple).map_err(|e| failure(step.name, e))?;
            link_tools_into_target_bin(&env.root, &target.tuple)
                .map_err(|e| failure(step.name, e))?;
        }
        if step.name == "libc" {
            osdir_links(&env.root, &target).map_err(|e| failure(step.name, e))?;
        }
        mark_done(&env.root, &target.tuple, step.name).map_err(|e| failure(step.name, e))?;
    }
    Ok(())
}

fn failure(step: &str, detail: String) -> StepFailure {
    StepFailure {
        step: step.to_string(),
        status: None,
        detail,
    }
}

/// Writes the `config` steps, the overlay's `profiles/categories` and the
/// target's per-package environment under `root`, refusing any path that
/// resolves outside it.
fn write_config(root: &Path, overlay: &str, steps: &[Step], target: &Target) -> Result<(), String> {
    let mut files: Vec<(PathBuf, String)> = Vec::new();
    let mut plain: Vec<PathBuf> = Vec::new();
    if let Some(cat) = plan_category(steps) {
        let mut path = None;
        for step in steps
            .iter()
            .filter(|s| s.kind == "overlay-file" && s.path.ends_with("/profiles/categories"))
        {
            path = Some(root.join(step.path.trim_start_matches('/')));
        }
        if let Some(path) = path {
            // Read only under a parent that stays inside the root; the
            // preflight below refuses the write when it does not.
            let old = match inside(root, path.parent().unwrap_or(root)) {
                Ok(()) => fs::read_to_string(&path).unwrap_or_default(),
                Err(_) => String::new(),
            };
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
        let mut line = step.text.trim_end().to_string();
        // A repo `location` is a host-absolute path, not config-root relative
        // (`config_root.join` of an absolute path keeps it), and the overlay
        // lives under the root here.
        if step.path.ends_with("/repos.conf/crossdev.conf") {
            line = rewrite_location(&line, &overlay_location(root, overlay)).unwrap_or(line);
        }
        let line = line.as_str();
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
    let env_error = package_env(root, steps, target, &mut files, &mut plain).err();
    let mut problems: Vec<String> = Vec::new();
    for path in &plain {
        if fs::symlink_metadata(path).is_ok_and(|m| m.file_type().is_symlink()) {
            problems.push(format!("{}: is a symlink", path.display()));
        }
    }
    for (path, _) in &files {
        let dir = path.parent().unwrap_or(root);
        if let Err(e) = inside(root, dir) {
            problems.push(e);
        }
        if fs::metadata(dir).is_ok_and(|m| !m.is_dir()) {
            problems.push(format!("{}: is not a directory", dir.display()));
        }
        if std::fs::symlink_metadata(path).is_ok_and(|m| m.is_dir()) {
            problems.push(format!("{}: is a directory", path.display()));
        }
    }
    problems.extend(env_error);
    if !problems.is_empty() {
        return Err(problems.join("; "));
    }
    for (path, text) in &files {
        write_new(path, text)?;
    }
    Ok(())
}

/// Adds the target's env files and its `package.env` mapping to `files`.
/// The mapping file keeps lines of other packages and replaces this target's
/// own, so a resumed run does not duplicate them; it goes into `plain` for the
/// no-symlink check.
fn package_env(
    root: &Path,
    steps: &[Step],
    target: &Target,
    files: &mut Vec<(PathBuf, String)>,
    plain: &mut Vec<PathBuf>,
) -> Result<(), String> {
    let cat = target.category();
    let mut pns: Vec<String> = Vec::new();
    for step in steps.iter().filter(|s| s.kind == "overlay-link") {
        if let Some(pn) = Path::new(&step.path).file_name() {
            pns.push(pn.to_string_lossy().into_owned());
        }
    }
    let host = super::host_chost(root)
        .ok_or_else(|| "cannot read the host CHOST under --root".to_string())?;
    let esysroot = (!super::is_live_root(root)).then_some(root);
    let portage = root.join("etc/portage");
    for (pn, text) in abi::env_files(target, &host, &pns, esysroot)? {
        files.push((
            portage.join("env").join(&cat).join(format!("{pn}.conf")),
            text,
        ));
    }
    let path = portage.join("package.env").join(&cat);
    let old = match inside(root, path.parent().unwrap_or(root)) {
        Ok(()) => fs::read_to_string(&path).unwrap_or_default(),
        Err(_) => String::new(),
    };
    let ours = |line: &str| {
        line.split_whitespace()
            .next()
            .and_then(|k| k.strip_prefix(cat.as_str()))
            .and_then(|k| k.strip_prefix('/'))
            .is_some_and(|pn| pns.iter().any(|p| p == pn))
    };
    let mut text: String = old
        .lines()
        .filter(|l| !ours(l))
        .map(|l| format!("{l}\n"))
        .collect();
    for pn in &pns {
        text.push_str(&format!("{cat}/{pn} {cat}/{pn}.conf\n"));
    }
    plain.push(path.clone());
    files.push((path, text));
    Ok(())
}

/// Rewrites the target's `package.use` file for one step: its line replaces
/// any earlier one, and every other package's line is kept.
fn set_use(root: &Path, cat: &str, pn: &str, use_line: Option<&str>) -> Result<(), String> {
    let path = root.join("etc/portage/package.use").join(cat);
    if let Some(dir) = path.parent() {
        inside(root, dir)?;
    }
    if fs::symlink_metadata(&path).is_ok_and(|m| m.file_type().is_symlink()) {
        return Err(format!("{}: is a symlink", path.display()));
    }
    if fs::symlink_metadata(&path).is_ok_and(|m| m.is_dir()) {
        return Err(format!("{}: is a directory", path.display()));
    }
    let key = format!("{cat}/{pn}");
    let mut text = String::new();
    for line in fs::read_to_string(&path).unwrap_or_default().lines() {
        if line.split_whitespace().next() == Some(key.as_str()) {
            continue;
        }
        text.push_str(line);
        text.push('\n');
    }
    if let Some(u) = use_line {
        text.push_str(&key);
        text.push(' ');
        text.push_str(u);
        text.push('\n');
    }
    write_new(&path, &text)
}

/// The overlay directory as the child must name it: host-absolute, under the
/// root.
pub(super) fn overlay_location(root: &Path, overlay: &str) -> PathBuf {
    root.join(overlay.trim_start_matches('/'))
}

/// Rewrites a `location = ...` line's value; `None` when the text has no such
/// line (the caller keeps it unchanged).
fn rewrite_location(text: &str, location: &Path) -> Option<String> {
    let mut out = String::with_capacity(text.len());
    let mut found = false;
    for line in text.lines() {
        if let Some(rest) = line.strip_prefix("location")
            && let Some((_, _value)) = rest.split_once('=')
        {
            out.push_str(&format!("location = {}", location.display()));
            found = true;
        } else {
            out.push_str(line);
        }
        out.push('\n');
    }
    found.then_some(out)
}

/// The category the plan targets, from its first emerge or overlay link.
fn plan_category(steps: &[Step]) -> Option<String> {
    if let Some(step) = steps.iter().find(|s| s.kind == "emerge") {
        // A pinned atom starts with `=`, which is not part of the category.
        let atom = step.path.strip_prefix('=').unwrap_or(&step.path);
        return atom.split('/').next().map(str::to_string);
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

/// The progress marker of a target: one finished step name per line.
pub(super) fn marker(root: &Path, tuple: &str) -> PathBuf {
    root.join("var/lib/sestante/crossdev")
        .join(format!("{tuple}.done"))
}

/// The step names the marker already lists; a missing marker is empty.
pub(super) fn read_marker(root: &Path, tuple: &str) -> Result<Vec<String>, String> {
    let path = marker(root, tuple);
    match fs::read_to_string(&path) {
        Ok(text) => Ok(text
            .lines()
            .map(str::trim)
            .filter(|l| !l.is_empty())
            .map(str::to_string)
            .collect()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Vec::new()),
        Err(e) => Err(format!("{}: {e}", path.display())),
    }
}

/// Adds a finished step to the marker in one rename.
fn mark_done(root: &Path, tuple: &str, name: &str) -> Result<(), String> {
    let path = marker(root, tuple);
    if let Some(dir) = path.parent() {
        inside(root, dir)?;
    }
    if fs::symlink_metadata(&path).is_ok_and(|m| m.is_dir()) {
        return Err(format!("{}: is a directory", path.display()));
    }
    let mut names = read_marker(root, tuple)?;
    if !names.iter().any(|n| n == name) {
        names.push(name.to_string());
    }
    let mut text = names.join("\n");
    text.push('\n');
    write_new(&path, &text)
}

/// Creates the osdir compatibility links the original's sysroot layout has
/// (`crossdev:1763-1783`); only the riscv targets need one.
fn osdir_links(root: &Path, t: &Target) -> Result<(), String> {
    let (dir, abi, to) = match (t.linux, t.arch.as_str()) {
        (true, "riscv64") => ("lib64", "lp64d", "."),
        (true, "riscv32") => ("lib32", "ilp32d", "../lib"),
        _ => return Ok(()),
    };
    let sysroot = root.join("usr").join(&t.tuple);
    let mut problems = Vec::new();
    for base in [sysroot.clone(), sysroot.join("usr")] {
        let parent = base.join(dir);
        let path = parent.join(abi);
        if let Err(e) = inside(root, &parent) {
            problems.push(e);
            continue;
        }
        match fs::symlink_metadata(&path) {
            Ok(m) if m.file_type().is_symlink() => {
                if fs::read_link(&path).is_ok_and(|p| p == Path::new(to)) {
                    continue;
                }
                problems.push(format!(
                    "{}: a link to another target, want {to}",
                    path.display()
                ));
                continue;
            }
            Ok(m) if m.is_dir() => {
                if let Err(e) = fs::remove_dir(&path) {
                    problems.push(format!("{}: {e}", path.display()));
                    continue;
                }
            }
            Ok(_) => {
                problems.push(format!("{}: exists and is not a link", path.display()));
                continue;
            }
            Err(_) => {}
        }
        if let Err(e) = fs::create_dir_all(&parent).and_then(|()| symlink(to, &path)) {
            problems.push(format!("{}: {e}", path.display()));
        }
    }
    if problems.is_empty() {
        Ok(())
    } else {
        Err(problems.join("; "))
    }
}

/// `LD_LIBRARY_PATH` for the target's binutils in a scratch root. Their
/// `RUNPATH` names `/usr/lib64/binutils/<tuple>/<version>` on the host, where
/// the libraries are not, so the loader is pointed at the root's copy.
fn binutils_library_path(root: &Path, tuple: &str) -> Option<std::ffi::OsString> {
    let mut dirs = Vec::new();
    for lib in ["lib64", "lib"] {
        let Ok(versions) = fs::read_dir(root.join("usr").join(lib).join("binutils").join(tuple))
        else {
            continue;
        };
        dirs.extend(versions.flatten().map(|v| v.path()).filter(|p| p.is_dir()));
    }
    if let Some(old) = std::env::var_os("LD_LIBRARY_PATH") {
        dirs.extend(std::env::split_paths(&old));
    }
    if dirs.is_empty() {
        return None;
    }
    std::env::join_paths(dirs).ok()
}

/// Links each tool of `<root>/usr/libexec/gcc/<tuple>/` as
/// `<root>/usr/<tuple>/bin/<tool>`. The installed compiler looks for `as` and
/// `ld` there, relative to its own location, and not in the libexec directory
/// where `binutils-config` puts them for a cross target.
fn link_tools_into_target_bin(root: &Path, tuple: &str) -> Result<(), String> {
    let from = root.join("usr/libexec/gcc").join(tuple);
    let Ok(dir) = fs::read_dir(&from) else {
        return Ok(());
    };
    let bin = root.join("usr").join(tuple).join("bin");
    inside(root, &bin)?;
    for entry in dir.flatten() {
        let path = entry.path();
        if !fs::symlink_metadata(&path).is_ok_and(|m| m.file_type().is_symlink()) {
            continue;
        }
        fs::create_dir_all(&bin).map_err(|e| e.to_string())?;
        let link = bin.join(entry.file_name());
        let relative = relative_path(&bin, &path);
        let _ = fs::remove_file(&link);
        symlink(&relative, &link).map_err(|e| format!("{}: {e}", link.display()))?;
    }
    Ok(())
}

/// Rewrites the root-absolute links of the target's tools under `<root>/usr/bin`
/// as relative ones inside `root`. eselect-style links such as
/// `/usr/libexec/gcc/<tuple>/as` name a path of the running system, so a
/// configure script run outside a chroot follows them to the host, where they
/// dangle. A link whose in-root target does not exist yet is left alone.
fn relink_absolute_tools(root: &Path, tuple: &str) -> Result<(), String> {
    let bin = root.join("usr/bin");
    let Ok(dir) = fs::read_dir(&bin) else {
        return Ok(());
    };
    inside(root, &bin)?;
    let prefix = format!("{tuple}-");
    for entry in dir.flatten() {
        if !entry.file_name().to_string_lossy().starts_with(&prefix) {
            continue;
        }
        relink_chain(root, &entry.path(), 0)
            .map_err(|e| format!("{}: {e}", entry.path().display()))?;
    }
    Ok(())
}

/// Makes `link` and every absolute link it leads to relative inside `root`.
fn relink_chain(root: &Path, link: &Path, depth: u8) -> Result<(), String> {
    if depth > 8 {
        return Ok(());
    }
    let Ok(meta) = fs::symlink_metadata(link) else {
        return Ok(());
    };
    if !meta.file_type().is_symlink() {
        return Ok(());
    }
    let target = fs::read_link(link).map_err(|e| e.to_string())?;
    if !target.is_absolute() {
        let next = lexically_under(root, link.parent().unwrap_or(root), &target);
        return relink_chain(root, &next, depth + 1);
    }
    let inside = lexically_under(root, root, &target);
    if fs::symlink_metadata(&inside).is_err() {
        return Ok(());
    }
    let relative = relative_path(link.parent().unwrap_or(root), &inside);
    let tmp = link.with_extension("relink");
    let _ = fs::remove_file(&tmp);
    symlink(&relative, &tmp).map_err(|e| e.to_string())?;
    fs::rename(&tmp, link).map_err(|e| e.to_string())?;
    relink_chain(root, &inside, depth + 1)
}

/// The relative path from the directory `from` to `to`, both absolute.
fn relative_path(from: &Path, to: &Path) -> PathBuf {
    let from: Vec<_> = from.components().collect();
    let to: Vec<_> = to.components().collect();
    let common = from.iter().zip(&to).take_while(|(a, b)| a == b).count();
    let mut out = PathBuf::new();
    for _ in common..from.len() {
        out.push("..");
    }
    for c in &to[common..] {
        out.push(c.as_os_str());
    }
    out
}

/// Checks the files the step should have left under `root`.
fn verify(step: &Step, root: &Path, t: &Target) -> Result<(), String> {
    let tuple = &t.tuple;
    let need = |rel: String| -> Result<(), String> {
        match inside_root_path(root, &rel) {
            Some(path) if path.is_file() => Ok(()),
            Some(path) => Err(format!("{}: missing after {}", path.display(), step.path)),
            None => Err(format!("{rel}: unresolved link after {}", step.path)),
        }
    };
    match step.name {
        "binutils" => need(format!("usr/bin/{tuple}-ld")),
        "linux-headers" | "linux-headers-stage1" => {
            need(format!("usr/{tuple}/usr/include/linux/version.h"))
        }
        "libc-headers" => need(format!("usr/{tuple}/usr/include/stdio.h")),
        "gcc-stage1" | "gcc-stage2" | "gcc-extra" => need(format!("usr/bin/{tuple}-gcc")),
        "gdb" => need(format!("usr/bin/{tuple}-gdb")),
        "libc" => {
            need(format!("usr/{tuple}/usr/include/stdio.h"))?;
            if t.libc != Libc::Glibc {
                return Ok(());
            }
            let libs = ["lib", "lib64"]
                .into_iter()
                .filter_map(|d| inside_root_path(root, &format!("usr/{tuple}/{d}/libc.so.6")));
            if libs.into_iter().any(|p| p.is_file()) {
                Ok(())
            } else {
                Err(format!(
                    "usr/{tuple}/{{lib,lib64}}/libc.so.6: missing after {}",
                    step.path
                ))
            }
        }
        _ => Ok(()),
    }
}

/// The path a check reads for `rel` under `root`. A root-absolute symlink
/// (eselect writes `/usr/libexec/...`) is resolved inside the root, not on the
/// host, where it would dangle. `None` when a chain does not settle in eight
/// hops.
pub(super) fn inside_root_path(root: &Path, rel: &str) -> Option<PathBuf> {
    let mut path = lexically_under(root, root, Path::new(rel.trim_start_matches('/')));
    for _ in 0..8 {
        let meta = fs::symlink_metadata(&path).ok()?;
        if !meta.file_type().is_symlink() {
            return Some(path);
        }
        let target = fs::read_link(&path).ok()?;
        let base = if target.is_absolute() {
            root.to_path_buf()
        } else {
            path.parent()?.to_path_buf()
        };
        path = lexically_under(root, &base, &target);
    }
    // Eight traversals are enough; the final path may itself be settled.
    fs::symlink_metadata(&path)
        .ok()
        .filter(|meta| !meta.file_type().is_symlink())
        .map(|_| path)
}

/// Joins `target` onto `base` with chroot semantics: `..` at the root stops
/// there, so a link can never name a host file outside `--root`.
fn lexically_under(root: &Path, base: &Path, target: &Path) -> PathBuf {
    let mut out = base.to_path_buf();
    for component in target.components() {
        match component {
            std::path::Component::Prefix(_) | std::path::Component::RootDir => {
                out = root.to_path_buf();
            }
            std::path::Component::CurDir => {}
            std::path::Component::ParentDir => {
                if out != root {
                    out.pop();
                }
            }
            std::path::Component::Normal(name) => out.push(name),
        }
    }
    out
}

/// The package name of an atom, with any `=` and version selector removed.
pub(super) fn package_of(atom: &str) -> &str {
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

    #[test]
    fn osdir_links_follow_the_riscv_layout() {
        let root = std::env::temp_dir().join(format!("sestante-osdir-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(&root).unwrap();
        let t = |tuple: &str| parse_tuple(tuple).unwrap();

        osdir_links(&root, &t("riscv32-unknown-linux-gnu")).unwrap();
        let base = root.join("usr/riscv32-unknown-linux-gnu");
        for p in ["lib32/ilp32d", "usr/lib32/ilp32d"] {
            assert_eq!(
                fs::read_link(base.join(p)).unwrap(),
                Path::new("../lib"),
                "{p}"
            );
        }

        let base = root.join("usr/riscv64-unknown-linux-gnu");
        fs::create_dir_all(base.join("lib64/lp64d")).unwrap();
        osdir_links(&root, &t("riscv64-unknown-linux-gnu")).unwrap();
        for p in ["lib64/lp64d", "usr/lib64/lp64d"] {
            assert_eq!(fs::read_link(base.join(p)).unwrap(), Path::new("."), "{p}");
        }

        osdir_links(&root, &t("x86_64-pc-linux-gnu")).unwrap();
        assert!(!root.join("usr/x86_64-pc-linux-gnu").exists());
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn the_binutils_libraries_of_a_scratch_root_are_on_the_library_path() {
        let tmp = portage_util::TempDir::new("crossdev-ldpath");
        fs::create_dir_all(tmp.join("usr/lib64/binutils/x-y-z/2.47")).unwrap();
        let path = binutils_library_path(&tmp, "x-y-z").unwrap();
        let dirs: Vec<_> = std::env::split_paths(&path).collect();
        assert_eq!(dirs[0], tmp.join("usr/lib64/binutils/x-y-z/2.47"));
        let _ = fs::remove_dir_all(&tmp);
    }

    #[test]
    fn libexec_tools_are_linked_into_the_target_bin() {
        let tmp = portage_util::TempDir::new("crossdev-targetbin");
        fs::create_dir_all(tmp.join("usr/libexec/gcc/x-y-z")).unwrap();
        fs::create_dir_all(tmp.join("usr/x86/binutils-bin/2.47")).unwrap();
        fs::write(tmp.join("usr/x86/binutils-bin/2.47/as"), "").unwrap();
        symlink(
            "../../../x86/binutils-bin/2.47/as",
            tmp.join("usr/libexec/gcc/x-y-z/as"),
        )
        .unwrap();
        // The compiler's own directory is not a tool link.
        fs::create_dir_all(tmp.join("usr/libexec/gcc/x-y-z/16")).unwrap();
        link_tools_into_target_bin(&tmp, "x-y-z").unwrap();
        assert!(
            tmp.join("usr/x-y-z/bin/as").is_file(),
            "resolves to the tool"
        );
        assert!(!tmp.join("usr/x-y-z/bin/16").exists());
        let _ = fs::remove_dir_all(&tmp);
    }

    #[test]
    fn tool_links_are_refused_when_usr_leaves_the_root() {
        let outside = portage_util::TempDir::new("crossdev-outside");
        fs::create_dir_all(outside.join("bin")).unwrap();
        fs::create_dir_all(outside.join("libexec/gcc/x-y-z")).unwrap();
        symlink("/nowhere", outside.join("libexec/gcc/x-y-z/as")).unwrap();
        symlink("/nowhere", outside.join("bin/x-y-z-as")).unwrap();
        let tmp = portage_util::TempDir::new("crossdev-escape");
        symlink(&*outside, tmp.join("usr")).unwrap();
        assert!(link_tools_into_target_bin(&tmp, "x-y-z").is_err());
        assert!(relink_absolute_tools(&tmp, "x-y-z").is_err());
        assert!(!outside.join("x-y-z").exists());
        assert_eq!(
            fs::read_link(outside.join("bin/x-y-z-as")).unwrap(),
            Path::new("/nowhere")
        );
    }

    #[test]
    fn absolute_tool_links_become_relative_inside_the_root() {
        let tmp = portage_util::TempDir::new("crossdev-relink");
        fs::create_dir_all(tmp.join("usr/bin")).unwrap();
        fs::create_dir_all(tmp.join("usr/libexec/gcc/x-y-z")).unwrap();
        fs::create_dir_all(tmp.join("usr/x86/binutils-bin/2.47")).unwrap();
        fs::write(tmp.join("usr/x86/binutils-bin/2.47/as"), "").unwrap();
        symlink(
            "/usr/x86/binutils-bin/2.47/as",
            tmp.join("usr/libexec/gcc/x-y-z/as"),
        )
        .unwrap();
        symlink("/usr/libexec/gcc/x-y-z/as", tmp.join("usr/bin/x-y-z-as")).unwrap();
        // A link whose in-root target is missing is left as it is.
        symlink("/usr/missing", tmp.join("usr/bin/x-y-z-gone")).unwrap();
        // Another tuple's tool is not ours to rewrite.
        symlink("/usr/libexec/gcc/x-y-z/as", tmp.join("usr/bin/other-as")).unwrap();

        relink_absolute_tools(&tmp, "x-y-z").unwrap();

        let bin_as = fs::read_link(tmp.join("usr/bin/x-y-z-as")).unwrap();
        assert_eq!(bin_as, Path::new("../libexec/gcc/x-y-z/as"));
        let inner = fs::read_link(tmp.join("usr/libexec/gcc/x-y-z/as")).unwrap();
        assert_eq!(inner, Path::new("../../../x86/binutils-bin/2.47/as"));
        assert!(
            tmp.join("usr/bin/x-y-z-as").is_file(),
            "resolves on the host"
        );
        assert_eq!(
            fs::read_link(tmp.join("usr/bin/x-y-z-gone")).unwrap(),
            Path::new("/usr/missing")
        );
        assert!(
            fs::read_link(tmp.join("usr/bin/other-as"))
                .unwrap()
                .is_absolute()
        );
        let _ = fs::remove_dir_all(&tmp);
    }

    #[test]
    fn a_link_chain_and_a_dotdot_escape_stay_inside_the_root() {
        let tmp = portage_util::TempDir::new("crossdev-inside-root");
        fs::create_dir_all(tmp.join("usr/bin")).unwrap();
        fs::create_dir_all(tmp.join("usr/libexec")).unwrap();
        fs::write(tmp.join("usr/libexec/ld"), "").unwrap();
        std::os::unix::fs::symlink("/usr/libexec/ld", tmp.join("usr/bin/x-ld")).unwrap();
        assert!(inside_root_path(&tmp, "usr/bin/x-ld").is_some_and(|p| p.is_file()));

        std::os::unix::fs::symlink("../../usr/libexec/ld", tmp.join("usr/bin/y-ld")).unwrap();
        assert!(inside_root_path(&tmp, "usr/bin/y-ld").is_some_and(|p| p.is_file()));

        // `..` stops at the root: the host's /etc/passwd is never proof.
        fs::create_dir_all(tmp.join("etc")).unwrap();
        fs::write(tmp.join("etc/passwd"), "").unwrap();
        std::os::unix::fs::symlink("../../../../etc/passwd", tmp.join("usr/bin/escape")).unwrap();
        assert_eq!(
            inside_root_path(&tmp, "usr/bin/escape"),
            Some(tmp.join("etc/passwd"))
        );
        // With no in-root target the host's /etc/passwd is still not proof.
        fs::remove_file(tmp.join("etc/passwd")).unwrap();
        assert!(!inside_root_path(&tmp, "usr/bin/escape").is_some_and(|p| p.is_file()));
        assert!(inside_root_path(&tmp, "usr/bin/missing").is_none());
        let _ = fs::remove_dir_all(&tmp);
    }
}
