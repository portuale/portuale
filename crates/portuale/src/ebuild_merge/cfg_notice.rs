//! The pending `._cfgNNNN_` update notice after a merge.
// Portage: lib/_emerge/chk_updated_cfg_files.py, chk_updated_cfg_files;
// lib/portage/util/__init__.py, find_updated_config_files

use std::ffi::OsStr;
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};

use crate::color::Colorizer;

/// One protected path with pending `._cfgNNNN_` updates: a directory with the
/// files found below it, or a protected file entry with `files` set to `None`.
struct PendingGroup {
    protected: PathBuf,
    files: Option<Vec<PathBuf>>,
}

/// Print the `IMPORTANT: config file ... needs updating.` notice and the
/// man-page pointer when `config_protect` paths carry `._cfgNNNN_*` files.
/// `config_protect` entries are absolute as configured (for example `/etc`).
// Portage: chk_updated_cfg_files; find_updated_config_files
pub(crate) fn show_updated_cfg_files_notice(
    root: &Path,
    config_protect: &[String],
    color: &Colorizer,
) {
    let found = find_updated_config_files(root, config_protect);
    if found.is_empty() {
        return;
    }
    for group in &found {
        println!();
        println!(" {} {}", color.c("WARN", "* IMPORTANT:"), group.summary());
    }
    println!(
        " {} See the {} and {}",
        color.c("WARN", "*"),
        color.c("INFORM", "CONFIGURATION FILES"),
        color.c("INFORM", "CONFIGURATION FILES UPDATE TOOLS")
    );
    println!(
        " {} sections of the {} man page to learn how to update config files.",
        color.c("WARN", "*"),
        color.c("bold", "emerge")
    );
}

impl PendingGroup {
    /// The one-line message under ` * IMPORTANT:` for this group.
    fn summary(&self) -> String {
        match &self.files {
            None => format!("config file '{}' needs updating.", self.protected.display()),
            Some(files) if files.len() == 1 => {
                let name = files[0]
                    .file_name()
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or_default();
                let tail: String = name.chars().skip(10).collect();
                let fpath = files[0]
                    .parent()
                    .map(|p| p.join(&tail))
                    .unwrap_or_else(|| PathBuf::from(&tail));
                format!("config file '{}' needs updating.", fpath.display())
            }
            Some(files) => format!(
                "{} config files in '{}' need updating.",
                files.len(),
                self.protected.display()
            ),
        }
    }
}

fn find_updated_config_files(root: &Path, config_protect: &[String]) -> Vec<PendingGroup> {
    let mut found = Vec::new();
    for entry in config_protect {
        let x = root.join(entry.trim_start_matches('/'));
        if !crate::privileges::path_writable(&x) {
            continue;
        }
        let Ok(meta) = std::fs::symlink_metadata(&x) else {
            continue;
        };
        let is_dir = meta.is_dir()
            || (meta.file_type().is_symlink() && std::fs::metadata(&x).is_ok_and(|m| m.is_dir()));
        if is_dir {
            let mut files = Vec::new();
            if !x.file_name().is_some_and(starts_with_dot) {
                collect_cfg_updates(&x, &mut files);
            }
            if !files.is_empty() {
                found.push(PendingGroup {
                    protected: x,
                    files: Some(files),
                });
            }
        } else if let Some(parent) = x.parent()
            && let Some(name) = x.file_name()
            && has_matching_cfg_in_dir(parent, name)
        {
            found.push(PendingGroup {
                protected: x,
                files: None,
            });
        }
    }
    found
}

fn starts_with_dot(name: &OsStr) -> bool {
    name.as_bytes().first() == Some(&b'.')
}

/// `find -name '._cfg????_*'`: `._cfg`, four characters, `_`, then anything.
fn is_cfg_update_name(name: &OsStr) -> bool {
    let bytes = name.as_bytes();
    bytes.len() >= 10 && bytes.starts_with(b"._cfg") && bytes[9] == b'_'
}

/// `find ! -name '.*~' ! -iname '.*.bak'`.
fn is_cfg_excluded(name: &OsStr) -> bool {
    let bytes = name.as_bytes();
    let tilde = starts_with_dot(name) && bytes.last() == Some(&b'~');
    let bak = starts_with_dot(name)
        && bytes.len() >= 5
        && bytes[bytes.len() - 4..].eq_ignore_ascii_case(b".bak");
    tilde || bak
}

/// `find <dir> -name '.*' -type d -prune -o -name '._cfg????_*' -print`.
fn collect_cfg_updates(dir: &Path, files: &mut Vec<PathBuf>) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let Ok(file_type) = entry.file_type() else {
            continue;
        };
        let name = entry.file_name();
        if file_type.is_dir() && starts_with_dot(&name) {
            continue;
        }
        if is_cfg_update_name(&name) && !is_cfg_excluded(&name) {
            files.push(entry.path());
        }
        if file_type.is_dir() {
            collect_cfg_updates(&entry.path(), files);
        }
    }
}

fn is_cfg_for(name: &OsStr, target: &OsStr) -> bool {
    let bytes = name.as_bytes();
    let target = target.as_bytes();
    bytes.len() == 10 + target.len()
        && bytes.starts_with(b"._cfg")
        && bytes[9] == b'_'
        && &bytes[10..] == target
}

/// `find <parent> -maxdepth 1 -name '._cfg????_<target>'`.
fn has_matching_cfg_in_dir(dir: &Path, target: &OsStr) -> bool {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return false;
    };
    entries.flatten().any(|entry| {
        let name = entry.file_name();
        is_cfg_for(&name, target) && !is_cfg_excluded(&name)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cfg_name_filters_match_find_patterns() {
        assert!(is_cfg_update_name(OsStr::new("._cfg0000_a.conf")));
        assert!(is_cfg_update_name(OsStr::new("._cfgabcd_x")));
        assert!(is_cfg_update_name(OsStr::new("._cfg0000_")));
        assert!(!is_cfg_update_name(OsStr::new("._cfg000_a.conf")));
        assert!(!is_cfg_update_name(OsStr::new("a._cfg0000_a")));
        assert!(is_cfg_for(
            OsStr::new("._cfg0000_a.conf"),
            OsStr::new("a.conf")
        ));
        assert!(!is_cfg_for(
            OsStr::new("._cfg0000_ba.conf"),
            OsStr::new("a.conf")
        ));
        assert!(is_cfg_excluded(OsStr::new("._cfg0000_a~")));
        assert!(is_cfg_excluded(OsStr::new("._cfg0000_a.BAK")));
        assert!(!is_cfg_excluded(OsStr::new("._cfg0000_a.conf")));
        assert!(!is_cfg_excluded(OsStr::new(".bak")));
    }

    #[test]
    fn find_groups_directory_and_single_protected_file_updates() {
        let tmp = portage_util::TempDir::new("portuale-cfg-notice-test");
        let root = tmp.join("root");
        std::fs::create_dir_all(root.join("etc/dir")).unwrap();
        std::fs::create_dir_all(root.join("opt")).unwrap();
        std::fs::write(root.join("etc/._cfg0000_a.conf"), b"new").unwrap();
        std::fs::write(root.join("etc/._cfg0001_a.conf"), b"newer").unwrap();
        std::fs::write(root.join("etc/._cfg0000_b~"), b"skip").unwrap();
        std::fs::write(root.join("etc/dir/._cfg0000_c.conf"), b"nested").unwrap();
        std::fs::write(root.join("opt/a.conf"), b"user").unwrap();
        std::fs::write(root.join("opt/._cfg0000_a.conf"), b"new").unwrap();

        let groups = find_updated_config_files(&root, &["/etc".into(), "/opt/a.conf".into()]);
        assert_eq!(groups.len(), 2);
        assert_eq!(groups[0].protected, root.join("etc"));
        assert_eq!(groups[0].files.as_ref().unwrap().len(), 3);
        assert_eq!(groups[1].protected, root.join("opt/a.conf"));
        assert!(groups[1].files.is_none());
    }
}
