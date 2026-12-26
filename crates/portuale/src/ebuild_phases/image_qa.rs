//! Post-`install` checks and fixups on the image (`.la`, `.desktop`, symlinks).

use crate::ebuild_phases::*;
use regex::Regex;
use std::io::Write as _;
use std::os::unix::fs::MetadataExt as _;
use std::os::unix::fs::{PermissionsExt as _, lchown};
use std::path::PathBuf;
use std::process::Command;
use std::sync::LazyLock;

static TRIVIAL_WARNING: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r" looks (?:the same as that of key|redundant with value) ")
        .expect("static regex is valid")
});

const NOT_SHOW_IN: &str = r#"for key "NotShowIn" in group "Desktop Entry""#;
const ONLY_SHOW_IN: &str = r#"for key "OnlyShowIn" in group "Desktop Entry""#;
const PANTHEON_EXEMPTION: &str = r#"contains an unregistered value "Pantheon""#;
const IGNORED_DESKTOP_ERRORS: [&str; 2] = [
    r#"error: (will be fatal in the future): value "TextEditor" in key "Categories" in group "Desktop Entry" requires another category to be present among the following categories: Utility"#,
    r#"warning: key "Encoding" in group "Desktop Entry" is deprecated"#,
];

/// Arguments of [`run_post_install_image_checks`].
pub(crate) struct PostInstallImageChecksArgs<'a> {
    pub(crate) env: &'a Environment,
    pub(crate) build_env: &'a [(String, String)],
    pub(crate) root: &'a Path,
}

/// Runs the image work Portage does right after `src_install`, before the
/// metadata `SIZE` is measured: rewrites `.la` files under
/// `FEATURES=fixlafiles`, validates `.desktop` files with
/// `desktop-file-validate`, and shortens absolute symlinks into `${D}`.
/// Portage: doebuild.py, _post_src_install_uid_fix; vartree.py, mergeme
pub(crate) fn run_post_install_image_checks(
    args: PostInstallImageChecksArgs<'_>,
) -> Result<(), String> {
    let PostInstallImageChecksArgs {
        env,
        build_env,
        root,
    } = args;
    let d = env.d();
    let features = features_string(build_env);
    if feature_token_present(&features, "fixlafiles") {
        rewrite_lafiles(&d)?;
    }
    validate_desktop_files(&d, env, build_env)?;
    shorten_image_symlinks(&d, root, &env.eapi)
}

/// Visits every non-directory entry under `dir`.
fn visit_image(
    dir: &Path,
    f: &mut impl FnMut(&Path, &std::fs::Metadata) -> Result<(), String>,
) -> Result<(), String> {
    let entries =
        portage_util::read_dir_entries(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    for entry in entries {
        let path = entry.path();
        let meta =
            std::fs::symlink_metadata(&path).map_err(|e| format!("{}: {e}", path.display()))?;
        if meta.file_type().is_dir() {
            visit_image(&path, f)?;
        } else {
            f(&path, &meta)?;
        }
    }
    Ok(())
}

/// Rewrites every regular `.la` file in `d` (`Fixing .la files` once).
/// Portage: doebuild.py, _post_src_install_uid_fix
fn rewrite_lafiles(d: &Path) -> Result<(), String> {
    let mut announced = false;
    visit_image(d, &mut |path, meta| {
        if !meta.file_type().is_file() || path.extension().and_then(|e| e.to_str()) != Some("la") {
            return Ok(());
        }
        let contents = std::fs::read(path).map_err(|e| format!("{}: {e}", path.display()))?;
        let relative = path.strip_prefix(d).unwrap_or(path).display().to_string();
        let header = b".la - a libtool library file";
        let has_header = contents
            .split(|b| *b == b'\n')
            .next()
            .is_some_and(|line| line.windows(header.len()).any(|w| w == header));
        match crate::ebuild_phases::lafile::rewrite_lafile(&contents) {
            Ok(Some(new_contents)) => {
                if !announced {
                    announced = true;
                    println!("Fixing .la files");
                }
                println!("   {relative}");
                replace_file_bytes(path, &new_contents, meta)?;
            }
            Ok(None) => {}
            Err(e) => {
                if has_header {
                    if !announced {
                        announced = true;
                        println!("Fixing .la files");
                    }
                    println!("   {relative} is not a valid libtool archive, skipping");
                    eprintln!("QA Notice: invalid .la file found: {relative}, {e}");
                }
            }
        }
        Ok(())
    })
}

/// Writes `bytes` to `path` through a temporary sibling, preserving the mode.
fn replace_file_bytes(
    path: &Path,
    bytes: &[u8],
    original: &std::fs::Metadata,
) -> Result<(), String> {
    let Some(parent) = path.parent() else {
        return Err(format!("{}: has no parent directory", path.display()));
    };
    let name = path
        .file_name()
        .map(|n| n.to_string_lossy().to_string())
        .unwrap_or_default();
    for attempt in 0u64..100 {
        let tmp = parent.join(format!(
            ".{name}.portuale-tmp-{}-{attempt}",
            std::process::id()
        ));
        let mut file = match std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&tmp)
        {
            Ok(f) => f,
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(format!("{}: {e}", tmp.display())),
        };
        let result = (|| -> Result<(), String> {
            file.write_all(bytes)
                .map_err(|e| format!("{}: {e}", tmp.display()))?;
            file.set_permissions(std::fs::Permissions::from_mode(
                original.permissions().mode(),
            ))
            .map_err(|e| format!("{}: {e}", tmp.display()))?;
            std::fs::rename(&tmp, path)
                .map_err(|e| format!("{} -> {}: {e}", tmp.display(), path.display()))
        })();
        if result.is_err() {
            let _ = std::fs::remove_file(&tmp);
        }
        return result;
    }
    Err(format!(
        "{}: could not create a temporary file",
        path.display()
    ))
}

/// Validates every `.desktop` file under an XDG applications directory with
/// `desktop-file-validate`, printing the sorted errors as one QA notice.
/// Portage: doebuild.py, _post_src_install_uid_fix
fn validate_desktop_files(
    d: &Path,
    env: &Environment,
    build_env: &[(String, String)],
) -> Result<(), String> {
    let Some(validator) = find_binary_in_path("desktop-file-validate") else {
        return Ok(());
    };
    let xdg_prefixes = xdg_application_prefixes(build_env);
    let qa_filter = qa_desktop_file_filter(env)?;
    let mut errors: Vec<String> = Vec::new();
    visit_image(d, &mut |path, meta| {
        if !meta.file_type().is_file()
            || path.extension().and_then(|e| e.to_str()) != Some("desktop")
        {
            return Ok(());
        }
        let relative = path
            .strip_prefix(d)
            .map(|p| format!("/{}", p.display()))
            .unwrap_or_default();
        if !xdg_prefixes.iter().any(|p| relative.starts_with(p)) {
            return Ok(());
        }
        if qa_filter
            .as_ref()
            .is_some_and(|re| re.is_match(relative.trim_start_matches('/')))
        {
            return Ok(());
        }
        let output = Command::new(&validator)
            .arg(path)
            .output()
            .map_err(|e| format!("{}: {e}", validator.display()))?;
        let text = String::from_utf8_lossy(&output.stdout);
        errors.extend(filter_desktop_output(&text, &path.display().to_string()));
        Ok(())
    })?;
    if errors.is_empty() {
        return Ok(());
    }
    errors.sort();
    let ed_prefix = format!("{}/", d.to_string_lossy().trim_end_matches('/'));
    eprintln!(
        "QA Notice: This package installs one or more .desktop files that do not pass validation."
    );
    eprintln!();
    for line in errors {
        eprintln!("\t{}", line.replace(&ed_prefix, "/"));
    }
    eprintln!();
    Ok(())
}

fn xdg_application_prefixes(build_env: &[(String, String)]) -> Vec<String> {
    let dirs = build_env
        .iter()
        .rev()
        .find(|(k, _)| k == "XDG_DATA_DIRS")
        .map(|(_, v)| v.clone())
        .or_else(|| std::env::var("XDG_DATA_DIRS").ok())
        .filter(|v| !v.is_empty())
        .unwrap_or_else(|| "/usr/share".to_string());
    dirs.split(':')
        .filter(|d| !d.is_empty())
        .map(|d| format!("{}/applications/", d.trim_end_matches('/')))
        .collect()
}

/// `QA_DESKTOP_FILE`'s whitespace-separated `^...$` patterns, if present.
fn qa_desktop_file_filter(env: &Environment) -> Result<Option<Regex>, String> {
    let path = env.build_info().join("QA_DESKTOP_FILE");
    let Ok(text) = std::fs::read_to_string(&path) else {
        return Ok(None);
    };
    let patterns: Vec<&str> = text.split_whitespace().collect();
    if patterns.is_empty() {
        return Ok(None);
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
    Regex::new(&pattern)
        .map(Some)
        .map_err(|e| format!("{}: {e}", path.display()))
}

/// Applies Portage's ignored-message, ShowIn exemption and trivial-warning filters.
fn filter_desktop_output(output: &str, path: &str) -> Vec<String> {
    output
        .lines()
        .filter(|line| {
            let msg = line.get(path.len() + 2..).unwrap_or(line);
            if msg.starts_with("hint: ") || IGNORED_DESKTOP_ERRORS.contains(&msg) {
                return false;
            }
            if (line.contains(NOT_SHOW_IN) || line.contains(ONLY_SHOW_IN))
                && line.contains(PANTHEON_EXEMPTION)
            {
                return false;
            }
            !TRIVIAL_WARNING.is_match(line)
        })
        .map(String::from)
        .collect()
}

fn find_binary_in_path(name: &str) -> Option<PathBuf> {
    let path = std::env::var_os("PATH")?;
    std::env::split_paths(&path)
        .map(|dir| dir.join(name))
        .find(|candidate| {
            candidate.is_file()
                && std::fs::metadata(candidate)
                    .map(|m| m.permissions().mode() & 0o111 != 0)
                    .unwrap_or(false)
        })
}

/// Shortens absolute symlinks whose target starts with `${D}`, so the
/// installed link points at the `${ROOT}` path with a QA notice.
/// Portage: vartree.py, mergeme; util/movefile.py, movefile
fn shorten_image_symlinks(d: &Path, root: &Path, eapi: &str) -> Result<(), String> {
    let attrs = portage_dep::eapi::eapi_attrs(Some(eapi))
        .or_else(|_| portage_dep::eapi::eapi_attrs(None))
        .expect("None always yields the permissive set");
    if !attrs.symlink_rewrite {
        return Ok(());
    }
    visit_image(d, &mut |path, meta| {
        if !meta.file_type().is_symlink() {
            return Ok(());
        }
        let target = std::fs::read_link(path).map_err(|e| format!("{}: {e}", path.display()))?;
        if !target.is_absolute() {
            return Ok(());
        }
        let Ok(rest) = target.strip_prefix(d) else {
            return Ok(());
        };
        if rest.as_os_str().is_empty() {
            return Ok(());
        }
        let new_target = Path::new("/").join(rest);
        let relative = path.strip_prefix(d).unwrap_or(path);
        let dest = root.join(relative);
        eprintln!(
            "QA Notice: Absolute symlink {} points to {} inside the image directory.",
            dest.display(),
            target.display()
        );
        eprintln!("Removing the leading {} from its path.", d.display());
        replace_symlink(path, &new_target, meta)
    })
}

fn replace_symlink(path: &Path, target: &Path, original: &std::fs::Metadata) -> Result<(), String> {
    let Some(parent) = path.parent() else {
        return Err(format!("{}: has no parent directory", path.display()));
    };
    let name = path
        .file_name()
        .map(|n| n.to_string_lossy().to_string())
        .unwrap_or_default();
    for attempt in 0u64..100 {
        let tmp = parent.join(format!(
            ".{name}.portuale-tmp-{}-{attempt}",
            std::process::id()
        ));
        match std::os::unix::fs::symlink(target, &tmp) {
            Ok(()) => {
                let replaced = lchown(&tmp, Some(original.uid()), Some(original.gid()))
                    .map_err(|e| format!("{}: {e}", tmp.display()))
                    .and_then(|()| {
                        std::fs::rename(&tmp, path)
                            .map_err(|e| format!("{} -> {}: {e}", tmp.display(), path.display()))
                    });
                if replaced.is_err() {
                    let _ = std::fs::remove_file(&tmp);
                }
                return replaced;
            }
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(format!("{}: {e}", tmp.display())),
        }
    }
    Err(format!(
        "{}: could not create a temporary symlink",
        path.display()
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use portage_util::TempDir;

    #[test]
    fn desktop_output_filters_ignored_lines_and_pantheon_show_in() {
        let path = "/tmp/img/usr/share/applications/a.desktop";
        let output = format!(
            "{path}: error: value \"Nonsense\" for key \"Type\" is wrong\n\
             {path}: hint: something\n\
             {path}: warning: key \"Encoding\" in group \"Desktop Entry\" is deprecated\n\
             {path}: error: value \"Pantheon\" for key \"OnlyShowIn\" in group \"Desktop Entry\" contains an unregistered value \"Pantheon\"\n\
             {path}: warning: value looks redundant with value of key X\n"
        );
        let kept = filter_desktop_output(&output, path);
        assert_eq!(kept.len(), 1);
        assert!(kept[0].contains("Type"));
    }

    #[test]
    fn symlink_target_under_d_is_rewritten_and_others_kept() {
        let tmp = TempDir::new("portuale-image-qa");
        let d = tmp.join("image");
        let root = tmp.join("root");
        std::fs::create_dir_all(d.join("usr/share")).unwrap();
        std::fs::write(d.join("usr/share/t"), "1\n").unwrap();
        let into = d.join("usr/share/l");
        std::os::unix::fs::symlink(d.join("usr/share/t"), &into).unwrap();
        let outside = d.join("usr/share/l2");
        std::os::unix::fs::symlink("/usr/share/t", &outside).unwrap();
        shorten_image_symlinks(&d, &root, "7").unwrap();
        assert_eq!(
            std::fs::read_link(&into).unwrap(),
            PathBuf::from("/usr/share/t")
        );
        assert_eq!(
            std::fs::read_link(&outside).unwrap(),
            PathBuf::from("/usr/share/t")
        );
        let _ = std::fs::remove_dir_all(&tmp);
    }
}
