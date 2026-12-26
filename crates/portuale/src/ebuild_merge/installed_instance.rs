//! INSTALL_MASK and what is already installed.

use crate::ebuild_merge::*;

/// `treewalk()`'s `preinst_mask` + `install_mask_dir` step, before the
/// collision check and before any copy: apply `options.install_mask` to
/// the staged image, then -- when a `no{man,info,doc}` feature folded a
/// `/usr/share/*` entry in -- `rmdir` a now-empty `<d>/usr/share`. The
/// resolved mask is also written to `<build_info>/INSTALL_MASK`. A no-op
/// with an empty mask -- and then no file, matching the `[[ -n ${x} ]]`
/// guard.
///
/// Shared with the remote-merge server (`remote_bundle::build_bundle`).
// Portage: vartree.py, treewalk
pub(crate) fn apply_install_mask(
    d: &Path,
    build_info: &Path,
    options: &MergeOptions,
) -> Result<(), String> {
    let value = options.install_mask.trim();
    if value.is_empty() {
        return Ok(());
    }
    if build_info.is_dir() {
        std::fs::write(build_info.join("INSTALL_MASK"), format!("{value}\n"))
            .map_err(|e| format!("{}: {e}", build_info.join("INSTALL_MASK").display()))?;
    }
    let mask = crate::install_mask::InstallMask::new(value);
    if mask.is_empty() {
        return Ok(());
    }
    crate::install_mask::install_mask_dir(d, &mask)
        .map_err(|e| format!("{}: install_mask_dir: {e}", d.display()))?;
    if options.install_mask_prunes_usr_share {
        let _ = std::fs::remove_dir(d.join("usr/share"));
    }
    Ok(())
}

/// The installed `SLOT` (main slot only) of an installed
/// `<category>/<package>-<version>`, through the shared
/// `vdb_entry_slot` seam. A missing or empty `SLOT` reads as `"0"`.
/// Always `Some` in practice: callers only query listed versions.
/// Portage: vartree.py, aux_get
pub(crate) fn read_installed_slot(
    root: &Path,
    category: &str,
    package: &str,
    version: &str,
) -> Option<String> {
    let pf = format!("{package}-{version}");
    let raw = portage_repo::vdb_entry_slot(root, category, &pf);
    let main = raw.split('/').next().unwrap_or("");
    if main.is_empty() {
        Some("0".to_string())
    } else {
        Some(main.to_string())
    }
}

/// Whether a recorded `SLOT` value is invalid for Portage's slot
/// grammar (`[\w][\w+.-]*`, optional `/` sub-slot). Empty is missing,
/// not invalid.
pub(crate) fn slot_value_is_invalid(raw: &str) -> bool {
    let slot = raw.split_whitespace().collect::<Vec<_>>().join(" ");
    if slot.is_empty() {
        return false;
    }
    let valid_part = |part: &str| {
        let mut chars = part.chars();
        matches!(chars.next(), Some(c) if c.is_ascii_alphanumeric() || c == '_')
            && chars.all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '+' | '.' | '-'))
    };
    let mut parts = slot.split('/');
    let first = parts.next().unwrap_or("");
    let rest: Vec<&str> = parts.collect();
    !valid_part(first) || rest.len() > 1 || rest.first().is_some_and(|p| !valid_part(p))
}

/// Whether the installed entry's recorded `SLOT` is present but invalid.
pub(crate) fn installed_slot_is_invalid(root: &Path, category: &str, pf: &str) -> bool {
    read_entry_text(root, category, pf, "SLOT").is_some_and(|raw| slot_value_is_invalid(&raw))
}

/// Whether an installed entry is one the merge replaces: same main
/// slot, or the same `pf` being merged. Portage's `treewalk` appends
/// the installed same-cpv entry to `others_in_slot` when its recorded
/// slot differs (`vartree.py`, `dblink.treewalk`).
pub(crate) fn is_replaced_instance(
    pf: &str,
    installed_slot: Option<&str>,
    new_pf: &str,
    main_slot: &str,
) -> bool {
    pf == new_pf || installed_slot == Some(main_slot)
}

/// Arguments of [`installed_instance_pf`].
pub(crate) struct InstalledInstancePfArgs<'a> {
    pub(crate) root: &'a Path,
    pub(crate) category: &'a str,
    pub(crate) package: &'a str,
    pub(crate) new_pf: &'a str,
    pub(crate) slot: &'a str,
}

/// The installed instance this merge upgrades over: among every
/// replaced instance of this `category/package`, the one with the
/// highest `COUNTER`. `None` when none exists.
/// Portage: vartree.py, _installed_instance
pub(crate) fn installed_instance_pf(args: InstalledInstancePfArgs<'_>) -> Option<String> {
    let InstalledInstancePfArgs {
        root,
        category,
        package,
        new_pf,
        slot,
    } = args;
    portage_repo::installed_versions(root, category, package)
        .into_iter()
        .filter(|version| {
            let pf = format!("{package}-{version}");
            is_replaced_instance(
                &pf,
                read_installed_slot(root, category, package, version).as_deref(),
                new_pf,
                slot,
            )
        })
        .filter_map(|version| {
            let pf = format!("{package}-{version}");
            let counter: i64 = read_entry_text(root, category, &pf, "COUNTER")?
                .trim()
                .parse()
                .ok()?;
            Some((pf, counter))
        })
        .max_by_key(|(_, counter)| *counter)
        .map(|(pf, _)| pf)
}

/// Arguments of [`package_empty_abort_message`].
pub(crate) struct PackageEmptyAbortArgs<'a> {
    pub(crate) root: &'a Path,
    pub(crate) category: &'a str,
    pub(crate) package: &'a str,
    pub(crate) new_pf: &'a str,
    pub(crate) main_slot: &'a str,
    pub(crate) image: &'a Path,
    pub(crate) options: &'a MergeOptions,
}

/// The abort message when `PORTAGE_PACKAGE_EMPTY_ABORT="1"`, the image has
/// no regular file or non-directory symlink, and an installed same-slot
/// package has files. `None` when the merge may proceed.
/// Portage: vartree.py, dblink.treewalk
pub(crate) fn package_empty_abort_message(
    args: PackageEmptyAbortArgs<'_>,
) -> Result<Option<String>, String> {
    let PackageEmptyAbortArgs {
        root,
        category,
        package,
        new_pf,
        main_slot,
        image,
        options,
    } = args;
    if !options.package_empty_abort {
        return Ok(None);
    }
    let installed: Vec<String> = portage_repo::installed_versions(root, category, package)
        .into_iter()
        .filter(|version| {
            let pf = format!("{package}-{version}");
            is_replaced_instance(
                &pf,
                read_installed_slot(root, category, package, version).as_deref(),
                new_pf,
                main_slot,
            )
        })
        .collect();
    if installed.is_empty() || image_has_files_or_symlinks(image)? {
        return Ok(None);
    }
    let new_cpv = format!("{category}/{new_pf}");
    let mut blocks = Vec::new();
    for version in installed {
        let old_pf = format!("{package}-{version}");
        let Some(contents) = read_contents_pf(root, category, &old_pf) else {
            continue;
        };
        let files = contents_full_paths(root, &contents);
        if files.is_empty() {
            continue;
        }
        let old_cpv = format!("{category}/{old_pf}");
        blocks.push(empty_package_message(&new_cpv, &old_cpv, &files));
    }
    Ok((!blocks.is_empty()).then(|| blocks.join("\n")))
}

/// One empty-package abort block for `old_cpv`'s installed files.
/// Portage: vartree.py, dblink.treewalk
fn empty_package_message(new_cpv: &str, old_cpv: &str, files: &[String]) -> String {
    let mut lines = vec![
        format!(
            "The '{new_cpv}' package will not install any files, but the \
             currently installed '{old_cpv}' package has the following files: "
        ),
        String::new(),
    ];
    lines.extend(files.iter().map(|path| format!("\t{path}")));
    lines.push(String::new());
    lines.push(format!("package {new_cpv} NOT merged"));
    lines.push(String::new());
    lines.push(format!(
        "Manually run `emerge --unmerge ={old_cpv}` if you really want to \
         remove the above files. Set PORTAGE_PACKAGE_EMPTY_ABORT=\"0\" in \
         /etc/portage/make.conf if you do not want to abort in cases like this."
    ));
    lines.join("\n")
}

/// Whether `image` holds at least one regular file or non-directory
/// symlink (directories and directory-target symlinks do not count, like
/// Portage's `filelist`/`linklist`).
fn image_has_files_or_symlinks(image: &Path) -> Result<bool, String> {
    let mut stack = vec![image.to_path_buf()];
    while let Some(dir) = stack.pop() {
        let entries = std::fs::read_dir(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
        for entry in entries {
            let entry = entry.map_err(|e| format!("{}: {e}", dir.display()))?;
            let path = entry.path();
            let file_type = std::fs::symlink_metadata(&path)
                .map_err(|e| format!("{}: {e}", path.display()))?
                .file_type();
            if file_type.is_dir() {
                stack.push(path);
            } else if file_type.is_file() || file_type.is_symlink() && !path.is_dir() {
                return Ok(true);
            }
        }
    }
    Ok(false)
}

/// `CONTENTS` paths prefixed with `root`, with every parent directory up to
/// `root` added, like Portage's `dblink.getcontents()`.
/// Portage: vartree.py, dblink.getcontents
fn contents_full_paths(root: &Path, contents: &str) -> Vec<String> {
    let mut paths: BTreeSet<String> = BTreeSet::new();
    for (_, path) in portage_vdb::paths(contents) {
        let mut current = Path::new(path.trim_start_matches('/'));
        while !current.as_os_str().is_empty() {
            paths.insert(root.join(current).to_string_lossy().into_owned());
            match current.parent() {
                Some(parent) => current = parent,
                None => break,
            }
        }
    }
    paths.into_iter().collect()
}

/// The versions of the installed same-slot instances this merge
/// replaces, for `REPLACING_VERSIONS`. `None` for a first-ever install.
/// Portage: vartree.py, treewalk; doebuild.py, doebuild_environment
pub(crate) fn replacing_versions(pn: &str, installed_instance_pf: Option<&str>) -> Option<String> {
    let version = installed_instance_pf?.strip_prefix(pn)?.strip_prefix('-')?;
    (!version.is_empty()).then(|| version.to_string())
}

/// Whether the installed `<package>-<version>` claims `abs_path` in its
/// `CONTENTS` (`dblink.isowner`: exact path, or rebuilt under a recorded
/// parent directory with the same live inode).
/// Portage: vartree.py, dblink._match_contents
pub(crate) fn owns_path(
    root: &Path,
    category: &str,
    package: &str,
    version: &str,
    abs_path: &str,
) -> bool {
    owns_path_pf(root, category, &format!("{package}-{version}"), abs_path)
}

/// Live `(dev, ino)` of every recorded path's parent directory, each with
/// the recorded parents behind it. Portage builds the same map per dblink
/// to match a path through a symlinked directory by inode.
/// Portage: dbapi/vartree.py, dblink._match_contents (`_contents_inodes`)
pub(crate) fn recorded_parent_inodes(root: &Path, text: &str) -> BTreeMap<(u64, u64), Vec<String>> {
    let mut map: BTreeMap<(u64, u64), Vec<String>> = BTreeMap::new();
    let mut stat_done: BTreeSet<String> = BTreeSet::new();
    for (_, recorded) in portage_vdb::paths(text) {
        let parent = Path::new(recorded.trim_start_matches('/'))
            .parent()
            .map(|p| p.to_string_lossy().into_owned())
            .unwrap_or_default();
        if !stat_done.insert(parent.clone()) {
            continue;
        }
        if let Ok(meta) = std::fs::metadata(root.join(&parent)) {
            map.entry((meta.dev(), meta.ino()))
                .or_default()
                .push(parent);
        }
    }
    map
}

/// The recorded path Portage's `dblink._match_contents` returns for
/// `abs_path`: the exact path, or the path rebuilt under a recorded
/// parent whose live `(dev, ino)` equals the queried parent's (both
/// stats follow symlinks, so either spelling of one directory matches).
/// `None` is "not owned". Portage also consults implicit parent `dir`
/// entries and shortcuts on the basename; with real merges every
/// ancestor is recorded explicitly, so neither changes the verdict.
/// Portage: dbapi/vartree.py, dblink._match_contents.
pub(crate) fn contents_match_contents(
    root: &Path,
    text: &str,
    abs_path: &str,
    inodes: &BTreeMap<(u64, u64), Vec<String>>,
) -> Option<String> {
    if contents_text_owns(text, abs_path) {
        return Some(abs_path.to_string());
    }
    let rel = abs_path.trim_start_matches('/');
    let path = Path::new(rel);
    let (Some(parent), Some(base)) = (path.parent(), path.file_name().and_then(|n| n.to_str()))
    else {
        return None;
    };
    let Ok(parent_meta) = std::fs::metadata(root.join(parent)) else {
        return None;
    };
    let parents = inodes.get(&(parent_meta.dev(), parent_meta.ino()))?;
    parents.iter().find_map(|dir| {
        let rebuilt = if dir.is_empty() {
            format!("/{base}")
        } else {
            format!("/{dir}/{base}")
        };
        contents_text_owns(text, &rebuilt).then_some(rebuilt)
    })
}

/// Whether `text` owns `abs_path`: the exact path, or Portage's narrow parent-inode form.
/// Portage: dbapi/vartree.py, dblink._match_contents.
pub(crate) fn contents_isowner(
    root: &Path,
    text: &str,
    abs_path: &str,
    inodes: &BTreeMap<(u64, u64), Vec<String>>,
) -> bool {
    contents_match_contents(root, text, abs_path, inodes).is_some()
}

/// The `CONTENTS` text of `category/pf`: the live entry first, falling
/// back to its `-MERGING-<pf>` temporary when the live one is absent
/// (mid-merge, the new entry is not yet renamed into place, so an
/// ownership check against the replacing version sees the just-written
/// list). Outside a merge the live entry always exists when queried.
/// Portage: vartree.py, dblink.getcontents
pub(crate) fn read_contents_pf(root: &Path, category: &str, pf: &str) -> Option<String> {
    if let Some(text) = read_entry_text(root, category, pf, "CONTENTS") {
        return Some(text);
    }
    portage_vdb::for_root(root)
        .read_pending_file(&portage_vdb::EntryKey::new(category, pf), "CONTENTS")
        .ok()
        .flatten()
        .map(|bytes| String::from_utf8_lossy(&bytes).into_owned())
}

/// One `stat` through the installed-db seam; a missing entry, file or
/// error is `false`.
pub(crate) fn entry_file_is_regular(root: &Path, category: &str, pf: &str, name: &str) -> bool {
    portage_vdb::for_root(root)
        .file_meta(&portage_vdb::EntryKey::new(category, pf), name)
        .ok()
        .flatten()
        .is_some_and(|meta| meta.mode & 0o170000 == 0o100000)
}

/// One file of the live entry `category/pf` as lossy UTF-8 text. `None`
/// when missing or unreadable.
pub(crate) fn read_entry_text(root: &Path, category: &str, pf: &str, name: &str) -> Option<String> {
    portage_vdb::for_root(root)
        .read_file(&portage_vdb::EntryKey::new(category, pf), name)
        .ok()
        .flatten()
        .map(|bytes| String::from_utf8_lossy(&bytes).into_owned())
}

/// The installed entry's `cat/pf:slot/sub` identity, for matching
/// `package.env` against it.
pub(crate) fn installed_cpv_slot(root: &Path, category: &str, pf: &str) -> String {
    let slot = read_entry_text(root, category, pf, "SLOT").unwrap_or_default();
    crate::ebuild_phases::cpv_slot_from_slot(&format!("{category}/{pf}"), &slot)
}

/// The installed entry's repository name from its `repository` file.
pub(crate) fn installed_repo_name(root: &Path, category: &str, pf: &str) -> Option<String> {
    read_entry_text(root, category, pf, "repository")
        .and_then(|text| text.lines().next().map(|line| line.trim().to_string()))
        .filter(|name| !name.is_empty())
}

/// Same `CONTENTS`-ownership check as `owns_path`, but keyed by a bare
/// `category`/`pf` pair (the vdb directory-name convention) for callers
/// holding only the directory name.
/// Portage: vartree.py, dblink._match_contents
pub(crate) fn owns_path_pf(root: &Path, category: &str, pf: &str, abs_path: &str) -> bool {
    read_contents_pf(root, category, pf).is_some_and(|text| {
        if contents_text_owns(&text, abs_path) {
            return true;
        }
        let inodes = recorded_parent_inodes(root, &text);
        contents_isowner(root, &text, abs_path, &inodes)
    })
}

/// Whether a `CONTENTS` text lists `abs_path`.
pub(crate) fn contents_text_owns(text: &str, abs_path: &str) -> bool {
    portage_vdb::paths(text).any(|(_, path)| path == abs_path)
}

/// The node type a `CONTENTS` text records for `abs_path`.
pub(crate) fn contents_text_node_type(text: &str, abs_path: &str) -> Option<String> {
    text.lines().find_map(|line| {
        let entry = portage_vdb::parse_line(line)?;
        (entry.path() == abs_path).then(|| entry.kind().to_string())
    })
}

/// The `CONTENTS` text of a package being merged over `category/pf`: its
/// `-MERGING-<pf>` temporary first, the live entry only when there is no
/// temporary. On a same-version reinstall the live entry is the copy being
/// replaced, so the live-first [`read_contents_pf`] would credit the new
/// package with the old files.
/// Portage: vartree.py, dblink.treewalk (`self.dbdir` is `dbtmpdir`)
pub(crate) fn read_replacing_contents_pf(root: &Path, category: &str, pf: &str) -> Option<String> {
    portage_vdb::for_root(root)
        .read_pending_file(&portage_vdb::EntryKey::new(category, pf), "CONTENTS")
        .ok()
        .flatten()
        .map(|bytes| String::from_utf8_lossy(&bytes).into_owned())
        .or_else(|| read_contents_pf(root, category, pf))
}

/// An `obj` entry's content MD5, or a `sym` entry's target string --
/// the values `protect_decision` compares for `protect_if_modified`.
/// `None` for other node types or unowned paths.
// Portage: vartree.py, dblink._protect
pub(crate) fn owned_node_value_pf(
    root: &Path,
    category: &str,
    pf: &str,
    abs_path: &str,
) -> Option<(String, String)> {
    let text = read_contents_pf(root, category, pf)?;
    text.lines().find_map(|line| {
        let entry = portage_vdb::parse_line(line)?;
        if entry.path() != abs_path {
            return None;
        }
        match entry {
            portage_vdb::ContentsLine::Obj { md5, .. } => {
                Some(("obj".to_string(), md5.to_string()))
            }
            portage_vdb::ContentsLine::Sym { target, .. } => {
                Some(("sym".to_string(), target.to_string()))
            }
            _ => None,
        }
    })
}
