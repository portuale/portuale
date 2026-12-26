//! Package removal: `ebuild <file> unmerge`.
//!
//! Runs `pkg_prerm`, deletes every `CONTENTS`-listed entry deepest-first,
//! runs `pkg_postrm`, then removes the vdb entry itself on success.
//! Portage: dbapi/vartree.py, dblink.unmerge.
//!
//! Gaps: no `bsd_chflags` handling (dead code on Linux); other I/O errors
//! fail hard where Portage counts per-file failures; the unmerge builddir is
//! recomputed fresh under `._unmerge_` instead of reusing a prior merge's.

use crate::ebuild_merge;
use crate::ebuild_merge::{
    contents_isowner, contents_match_contents, installed_slot_is_invalid, read_entry_text,
    recorded_parent_inodes, remove_temp_environment,
};
use crate::ebuild_phases;
use crate::env_update;
use std::collections::{BTreeMap, BTreeSet};
use std::os::unix::fs::{FileTypeExt, MetadataExt};
use std::path::{Path, PathBuf};

/// Whether `command` is the unmerge command this module implements --
/// `ebuild.rs` checks this before routing to execution.
pub fn is_unmerge_command(command: &str) -> bool {
    command == "unmerge"
}

struct ContentsEntry {
    node_type: String,
    abs_path: String,
    /// Present for `obj`/`sym` lines; `None` for `dir` (no trailing field).
    mtime: Option<i64>,
    /// Present for `obj` lines; compared by the `!md5` arm.
    md5: Option<String>,
}

/// Parses a `CONTENTS` file's lines: a thin map over
/// [`portage_vdb::parse_line`], keeping only the kind, the absolute path
/// and (for `obj`/`sym`) the mtime `remove_contents` compares.
fn parse_contents(text: &str) -> Vec<ContentsEntry> {
    text.lines()
        .filter_map(|line| {
            let entry = portage_vdb::parse_line(line)?;
            let (node_type, mtime, md5) = match entry {
                portage_vdb::ContentsLine::Obj { mtime, md5, .. } => {
                    ("obj", Some(mtime), Some(md5.to_string()))
                }
                portage_vdb::ContentsLine::Sym { mtime, .. } => ("sym", Some(mtime), None),
                portage_vdb::ContentsLine::Dir { .. } => ("dir", None, None),
                portage_vdb::ContentsLine::Dev { .. } => ("dev", None, None),
                portage_vdb::ContentsLine::Fif { .. } => ("fif", None, None),
                portage_vdb::ContentsLine::Bin { .. } => ("bin", None, None),
            };
            Some(ContentsEntry {
                node_type: node_type.to_string(),
                abs_path: entry.path().to_string(),
                mtime,
                md5,
            })
        })
        .collect()
}

/// `unmerge-orphans` from the calling env alone: the default-on token
/// folded with the incremental semantics, so `-unmerge-orphans` removes
/// it and `-*` clears it (a bare `FEATURES=buildpkg` keeps it on).
/// The fallback wherever no resolved config is available.
/// Portage: const.py:130, incremental FEATURES
pub fn unmerge_orphans_from_env() -> bool {
    let env_tokens: Vec<String> = std::env::var("FEATURES")
        .map(|f| f.split_whitespace().map(String::from).collect())
        .unwrap_or_default();
    let base = ["unmerge-orphans".to_string()];
    let layers: Vec<&[String]> = vec![&base, &env_tokens];
    portage_profile::fold_token_layers(&layers)
        .iter()
        .any(|t| t == "unmerge-orphans")
}

/// `PACKDEBUG_PATH` (`const.py:113`): under `FEATURES=packdebug` Portage
/// keeps serving old debuginfo tarballs to binhost clients instead of
/// unmerging them.
pub(crate) const PACKDEBUG_TARBALL_IGNORE: &str = "/usr/lib/debug/.tarball/*";

/// The `UNINSTALL_IGNORE` list with the packdebug tarball dir appended
/// exactly when `features` carries `packdebug` (a stale copy is dropped
/// first, so re-resolving is idempotent).
/// Portage: dbapi/vartree.py, _unmerge_pkgfiles; const.py:113
pub(crate) fn uninstall_ignore_with_packdebug(base: &str, features: &str) -> String {
    let mut patterns: Vec<String> = shlex_split(base)
        .into_iter()
        .filter(|p| p != PACKDEBUG_TARBALL_IGNORE)
        .collect();
    if features.split_whitespace().any(|t| t == "packdebug") {
        patterns.push(PACKDEBUG_TARBALL_IGNORE.to_string());
    }
    patterns.join(" ")
}

/// POSIX-shell word splitting for `UNINSTALL_IGNORE` (quotes group,
/// backslash escapes the next char), as Portage's `shlex.split` does.
/// Portage: dbapi/vartree.py, _unmerge_pkgfiles (`shlex.split`)
pub(crate) fn shlex_split(s: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    let mut in_word = false;
    let mut quote: Option<char> = None;
    let mut chars = s.chars();
    while let Some(c) = chars.next() {
        match quote {
            Some(q) => {
                if c == q {
                    quote = None;
                } else if q == '"' && c == '\\' {
                    match chars.next() {
                        Some(n) if n == '"' || n == '\\' => cur.push(n),
                        Some(n) => {
                            cur.push('\\');
                            cur.push(n);
                        }
                        None => cur.push('\\'),
                    }
                } else {
                    cur.push(c);
                }
            }
            None => match c {
                '\'' | '"' => {
                    quote = Some(c);
                    in_word = true;
                }
                '\\' => {
                    if let Some(n) = chars.next() {
                        cur.push(n);
                    }
                    in_word = true;
                }
                c if c.is_whitespace() => {
                    if in_word {
                        out.push(std::mem::take(&mut cur));
                        in_word = false;
                    }
                }
                _ => {
                    cur.push(c);
                    in_word = true;
                }
            },
        }
    }
    if in_word {
        out.push(cur);
    }
    out
}

/// Whether the root-relative `abs_path` (leading `/`) matches any
/// `UNINSTALL_IGNORE` pattern, with Python-fnmatch semantics.
/// Portage: dbapi/vartree.py, _unmerge_pkgfiles (`fnmatch.fnmatch`)
fn uninstall_ignore_matches(patterns: &[String], abs_path: &str) -> bool {
    patterns
        .iter()
        .any(|p| crate::install_mask::fnmatch(abs_path, p))
}

/// Whether `text` owns `abs_path`: the exact path, or any recorded path
/// holding it as a proper prefix component. Portage's `getcontents`
/// materialises implicit parent `dir` entries, so a file installed
/// through a directory symlink owns the symlink too; the prefix form is
/// that mechanism without materialising the entries.
/// Portage: dbapi/vartree.py, getcontents (`dir_entry`); _owners.
fn contents_owns_or_under(text: &str, abs_path: &str) -> bool {
    let prefix = format!("{abs_path}/");
    portage_vdb::paths(text).any(|(_, path)| path == abs_path || path.starts_with(prefix.as_str()))
}

/// Orphaned symlinks by live target directory `(dev, ino)`; grouped so
/// `remove_dirs` can look them up by inode.
/// Portage: dbapi/vartree.py, _unmerge_dirs.
type ProtectedSymlinks = BTreeMap<(u64, u64), Vec<String>>;

/// Arguments of [`remove_contents`].
struct RemoveContentsArgs<'a> {
    root: &'a Path,
    category: &'a str,
    pf: &'a str,
    others_in_slot: &'a [String],
    /// `CONTENTS` texts of other installed packages sharing basenames with
    /// this package; consulted so removal never deletes their files.
    other_owner_texts: &'a [String],
    /// The members of `others_in_slot` that are the package being merged
    /// over this one; their ownership comes from the new image's `CONTENTS`.
    replacing: &'a [String],
    config_protect: &'a str,
    config_protect_mask: &'a str,
    unmerge_orphans: bool,
    /// Raw `UNINSTALL_IGNORE` (the resolved scalar with the packdebug fold);
    /// split shell-style once per call.
    uninstall_ignore: &'a str,
    infodirs_inodes: &'a BTreeSet<(u64, u64)>,
    cfgfiledict: &'a BTreeMap<String, String>,
    stale_confmem: &'a mut Vec<String>,
    preserved_paths: &'a BTreeSet<String>,
    contents_text: &'a str,
    /// The direct-path listing printer; a disabled listing is a no-op
    /// (the `emerge -C` path and silent unit tests).
    listing: &'a mut ebuild_merge::MergeListing,
}

/// Deletes every `CONTENTS`-listed entry from `root`, deepest paths first,
/// in Portage's arm order: missing lstat skips, the `UNINSTALL_IGNORE` and
/// libdir-symlink ignores, the `is_owned`/symlink-orphan check, the orphan
/// arm for any non-directory (any recorded kind), the mtime check for kinds
/// other than `dir`/`fif`/`dev`, then the `!dir`, `!sym`, `!obj`+`!md5`,
/// `!fif` type guards. A `dir` entry that is a live symlink takes the sym
/// branch (R3); a symlink to a non-empty directory whose children are not
/// all owned regular files waits in `protected_symlinks` (R4) for the
/// owners search. Removed paths still remembered by `cfgfiledict` are
/// collected into `stale_confmem`; `preserved_paths` are filtered first.
/// Returns the R4b elog lines (empty when nothing was protected).
/// Portage: dbapi/vartree.py, _unmerge_pkgfiles.
fn remove_contents(args: RemoveContentsArgs<'_>) -> Result<Vec<String>, String> {
    let RemoveContentsArgs {
        root,
        category,
        pf,
        others_in_slot,
        other_owner_texts,
        replacing,
        config_protect,
        config_protect_mask,
        unmerge_orphans,
        uninstall_ignore,
        infodirs_inodes,
        cfgfiledict,
        stale_confmem,
        preserved_paths,
        contents_text,
        listing,
    } = args;
    let mut entries = parse_contents(contents_text);
    entries.retain(|e| !preserved_paths.contains(&e.abs_path));
    entries.sort_by(|a, b| b.abs_path.cmp(&a.abs_path));
    let ignore_patterns = shlex_split(uninstall_ignore);
    let self_inodes = recorded_parent_inodes(root, contents_text);

    let mut protected_symlinks: ProtectedSymlinks = BTreeMap::new();
    let mut dirs: Vec<(PathBuf, (u64, u64))> = Vec::new();

    // Each other instance's `CONTENTS`, read once, plus other packages' claims.
    let slot_owner_count = others_in_slot.len();
    let owner_texts: Vec<Option<String>> = others_in_slot
        .iter()
        .map(|other_pf| {
            if replacing.contains(other_pf) {
                ebuild_merge::read_replacing_contents_pf(root, category, other_pf)
            } else {
                ebuild_merge::read_contents_pf(root, category, other_pf)
            }
        })
        .chain(other_owner_texts.iter().cloned().map(Some))
        .collect();
    // Portage memoizes `_contents_inodes` per dblink; the maps are built
    // once here so the per-entry `is_owned` check stats nothing itself.
    let owner_inodes: Vec<BTreeMap<(u64, u64), Vec<String>>> = owner_texts
        .iter()
        .map(|text| {
            text.as_deref()
                .map(|t| recorded_parent_inodes(root, t))
                .unwrap_or_default()
        })
        .collect();

    for entry in entries {
        let relative = entry.abs_path.trim_start_matches('/');
        let dest = root.join(relative);

        // A missing lstat skips before anything else (a path under a
        // replaced directory reports ENOTDIR here too, not only ENOENT).
        // Portage: dbapi/vartree.py, `--- !found`.
        let lstat = match std::fs::symlink_metadata(&dest) {
            Ok(meta) => meta,
            Err(_) => {
                listing.unmerge_kept("!found", &entry.node_type, &dest);
                continue;
            }
        };
        let islink = lstat.file_type().is_symlink();
        // The followed stat: `None` includes a dangling symlink.
        let stat = std::fs::metadata(&dest).ok();
        let stat_is_dir = stat.as_ref().is_some_and(|m| m.is_dir());

        let is_owned_by = |texts: &[Option<String>],
                           inodes: &[BTreeMap<(u64, u64), Vec<String>>]| {
            texts.iter().zip(inodes.iter()).any(|(text, inodes)| {
                text.as_deref()
                    .is_some_and(|t| contents_isowner(root, t, &entry.abs_path, inodes))
            })
        };
        let is_owned = is_owned_by(&owner_texts, &owner_inodes);
        let is_owned_slot = is_owned_by(
            &owner_texts[..slot_owner_count],
            &owner_inodes[..slot_owner_count],
        );
        let is_live_dir_symlink =
            (entry.node_type == "sym" || entry.node_type == "dir") && islink && stat_is_dir;
        // A live symlink-to-directory claimed as a literal `dir` entry
        // elsewhere defers to `remove_dirs` (Portage: _unmerge_pkgfiles).
        let mut symlink_orphan = false;
        if is_owned
            && (entry.node_type == "sym" || entry.node_type == "dir")
            && let Ok(link_meta) = std::fs::symlink_metadata(&dest)
            && link_meta.file_type().is_symlink()
            && let Ok(target_meta) = std::fs::metadata(&dest)
            && target_meta.is_dir()
        {
            symlink_orphan = owner_texts
                .iter()
                .zip(owner_inodes.iter())
                .any(|(text, inodes)| {
                    text.as_deref().is_some_and(|t| {
                        contents_match_contents(root, t, &entry.abs_path, inodes)
                            .and_then(|matched| ebuild_merge::contents_text_node_type(t, &matched))
                            .as_deref()
                            == Some("dir")
                    })
                });
            if symlink_orphan {
                protected_symlinks
                    .entry((target_meta.dev(), target_meta.ino()))
                    .or_default()
                    .push(entry.abs_path.clone());
            }
        }
        // A directory symlink another package owns is reported and preserved
        // by the R4 owners search instead of taking the early replaced skip.
        let defer_other_owned_dir_symlink =
            is_owned && !is_owned_slot && is_live_dir_symlink && !symlink_orphan;

        // R1 (`UNINSTALL_IGNORE` fnmatch, packdebug folded) and R2 (live
        // `/lib`, `/usr/lib`, `/usr/local/lib` symlinks never go): both
        // skip before ownership, like Portage's `cfgpro` arm.
        // Portage: dbapi/vartree.py, _unmerge_pkgfiles.
        if uninstall_ignore_matches(&ignore_patterns, &entry.abs_path)
            || (islink
                && matches!(
                    entry.abs_path.as_str(),
                    "/lib" | "/usr/lib" | "/usr/local/lib"
                ))
        {
            listing.unmerge_kept("cfgpro", &entry.node_type, &dest);
            continue;
        }

        if is_owned && !defer_other_owned_dir_symlink {
            // Another package claims this path: skip before the mtime check.
            listing.unmerge_replaced(&entry.node_type, &dest);
            continue;
        } else if cfgfiledict.contains_key(&entry.abs_path) {
            // Going away and still remembered: its config-memory entry is stale too.
            stale_confmem.push(entry.abs_path.clone());
        }

        // `FEATURES=unmerge-orphans`: delete any non-directory that is
        // not a symlink to a directory and not protected, whatever the
        // recorded kind (`obj`/`sym`, but also `fif`/`dev` nodes and a
        // `dir` entry that is live a regular file).
        // Portage: dbapi/vartree.py, _unmerge_pkgfiles.
        if unmerge_orphans
            && !lstat.is_dir()
            && !(islink && stat_is_dir)
            && !ebuild_merge::is_protected(root, config_protect, config_protect_mask, &dest)
        {
            unlink_tolerant(&dest).map_err(|e| format!("{}: {e}", dest.display()))?;
            listing.unmerge_removed(&entry.node_type, &dest);
            continue;
        }

        // The mtime check covers every kind but `dir`/`fif`/`dev`.
        if !matches!(entry.node_type.as_str(), "dir" | "fif" | "dev")
            && let Some(recorded_mtime) = entry.mtime
        {
            let current_mtime = ebuild_merge::mtime_secs(&lstat)?;
            if current_mtime != recorded_mtime {
                // Locally modified since the merge that recorded
                // this entry -- leave it in place.
                listing.unmerge_kept("!mtime", &entry.node_type, &dest);
                continue;
            }
        }

        match entry.node_type.as_str() {
            "obj" | "bin" => {
                // `!obj`: the followed target must be a regular file
                // (an `obj` replaced by a directory skips instead of
                // aborting the whole unmerge with EISDIR).
                if !stat.as_ref().is_some_and(|m| m.is_file()) {
                    listing.unmerge_kept("!obj", &entry.node_type, &dest);
                    continue;
                }
                // `!md5`: an `obj` that survives this far (protected, or
                // `-unmerge-orphans`) is removed only when its md5 still
                // matches `CONTENTS`. A file that vanished mid-unmerge
                // reads as `!obj`.
                if entry.node_type == "obj"
                    && let Some(recorded_md5) = entry.md5.as_deref()
                {
                    let live_md5 = match ebuild_merge::md5_hex(&dest) {
                        Ok(md5) => md5,
                        Err(_) => {
                            listing.unmerge_kept("!obj", &entry.node_type, &dest);
                            continue;
                        }
                    };
                    if live_md5 != recorded_md5.to_lowercase() {
                        listing.unmerge_kept("!md5", &entry.node_type, &dest);
                        continue;
                    }
                }
                unlink_tolerant(&dest).map_err(|e| format!("{}: {e}", dest.display()))?;
                listing.unmerge_removed(&entry.node_type, &dest);
            }
            "sym" | "dir" => {
                // R3: a `dir` entry that is a live symlink takes the sym
                // branch (unlinked, subject to R4). A `dir` that is neither
                // a live symlink nor a live directory is `!dir`-kept.
                // Portage: dbapi/vartree.py, _unmerge_pkgfiles.
                if entry.node_type == "dir" && !islink {
                    // `!dir`: a recorded directory that is not a live
                    // directory stays (the mtime arm never ran for it).
                    if lstat.is_dir() {
                        dirs.push((dest, (lstat.dev(), lstat.ino())));
                    } else {
                        listing.unmerge_kept("!dir", &entry.node_type, &dest);
                    }
                    continue;
                }
                // `!sym`: a recorded symlink that is not a live symlink
                // stays.
                if !islink {
                    listing.unmerge_kept("!sym", &entry.node_type, &dest);
                    continue;
                }
                // R4: a symlink to a non-empty directory is kept unless
                // every child is a regular file this package owns; then it
                // waits in `protected_symlinks` for the owners search.
                // Portage: dbapi/vartree.py, _unmerge_pkgfiles (`!empty`).
                if let Some(target_meta) = stat.as_ref().filter(|m| m.is_dir()) {
                    let names: Vec<String> = portage_util::read_dir_entries(&dest)
                        .map(|entries| {
                            entries
                                .into_iter()
                                .map(|e| e.file_name().to_string_lossy().into_owned())
                                .collect()
                        })
                        .unwrap_or_default();
                    if !names.is_empty() {
                        let target_key = (target_meta.dev(), target_meta.ino());
                        let mut all_owned = true;
                        for name in &names {
                            let child_abs = format!("{}/{name}", entry.abs_path);
                            if !contents_isowner(root, contents_text, &child_abs, &self_inodes) {
                                all_owned = false;
                                break;
                            }
                            match std::fs::symlink_metadata(
                                root.join(child_abs.trim_start_matches('/')),
                            ) {
                                // Vanished mid-unmerge: skip, like Portage.
                                Err(_) => continue,
                                Ok(meta) if !meta.file_type().is_file() => {
                                    // Nested symlinks or directories make
                                    // the issue complex, so the symlink is
                                    // preserved to be on the safe side.
                                    all_owned = false;
                                    break;
                                }
                                Ok(_) => {}
                            }
                        }
                        if !all_owned {
                            protected_symlinks
                                .entry(target_key)
                                .or_default()
                                .push(entry.abs_path.clone());
                            listing.unmerge_kept("!empty", &entry.node_type, &dest);
                            continue;
                        }
                    }
                }
                if is_owned {
                    // A cross-package owner keeps an empty or all-owned
                    // directory symlink from being unlinked here.
                    listing.unmerge_replaced(&entry.node_type, &dest);
                    continue;
                }
                unlink_tolerant(&dest).map_err(|e| format!("{}: {e}", dest.display()))?;
                listing.unmerge_removed(&entry.node_type, &dest);
            }
            "fif" if !lstat.file_type().is_fifo() => {
                // `!fif`: a recorded fifo that is not a live fifo stays.
                listing.unmerge_kept("!fif", &entry.node_type, &dest);
            }
            "fif" => {
                // A live fifo was already unlinked by the orphan arm under
                // default FEATURES; reaching here keeps it.
                listing.unmerge_kept("", &entry.node_type, &dest);
            }
            _ => {
                // `dev` entries are kept, matching Portage.
                listing.unmerge_kept("", &entry.node_type, &dest);
            }
        }
    }
    remove_dirs(
        root,
        dirs,
        &mut protected_symlinks,
        infodirs_inodes,
        &mut *listing,
    );
    let mut elog = unmerge_protected_symlinks(UnmergeProtectedArgs {
        root,
        category,
        pf,
        others_in_slot: &owner_texts[..slot_owner_count],
        infodirs_inodes,
        protected_symlinks: &mut protected_symlinks,
        listing,
    })?;
    // Whatever R4b left behind stays, with the preserved notice.
    // Portage: dbapi/vartree.py, _unmerge_pkgfiles (trailing elog).
    if !protected_symlinks.is_empty() {
        let flat: BTreeSet<&String> = protected_symlinks
            .values()
            .flat_map(|syms| syms.iter())
            .collect();
        elog.extend(crate::emerge_build::wrap_words(
            "One or more symlinks to directories have been preserved in order to \
             ensure that files installed via these symlinks remain accessible. \
             This indicates that the mentioned symlink(s) may be obsolete remnants \
             of an old install, and it may be appropriate to replace a given symlink \
             with the directory that it points to.",
            72,
        ));
        elog.push(String::new());
        for f in flat {
            elog.push(format!(
                "\t{}",
                root.join(f.trim_start_matches('/')).display()
            ));
        }
        elog.push(String::new());
    }
    Ok(elog)
}

/// Arguments of [`other_owner_texts`].
struct OtherOwnerTextsArgs<'a> {
    root: &'a Path,
    category: &'a str,
    pf: &'a str,
    others_in_slot: &'a [String],
    already_unmerged: &'a [String],
    contents_text: &'a str,
}

/// The path field of a `CONTENTS` line without full metadata parsing.
fn contents_line_path(line: &str) -> Option<&str> {
    let (kind, rest) = line.split_once(' ')?;
    let end = if kind == "sym" {
        rest.rfind(" -> ")
    } else {
        rest.find(' ')
    }
    .unwrap_or(rest.len());
    Some(&rest[..end])
}

/// `CONTENTS` texts of other installed packages listing at least one of the
/// same basenames as `contents_text` (excluding self, `others_in_slot`
/// already read by the caller, and `already_unmerged`).
fn other_owner_texts(args: OtherOwnerTextsArgs<'_>) -> Vec<String> {
    let OtherOwnerTextsArgs {
        root,
        category,
        pf,
        others_in_slot,
        already_unmerged,
        contents_text,
    } = args;
    let basenames: BTreeSet<&str> = contents_text
        .lines()
        .filter_map(contents_line_path)
        .map(|p| p.rsplit_once('/').map_or(p, |(_, b)| b))
        .collect();
    if basenames.is_empty() {
        return Vec::new();
    }
    let Ok(all) = portage_vdb::for_root(root).read_file_all("CONTENTS") else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for (key, bytes) in all {
        if key.category == category
            && (key.pf == pf
                || others_in_slot.contains(&key.pf)
                || already_unmerged.contains(&key.pf))
        {
            continue;
        }
        let Some(bytes) = bytes else { continue };
        let Ok(text) = std::str::from_utf8(&bytes) else {
            continue;
        };
        if text
            .lines()
            .filter_map(contents_line_path)
            .any(|p| basenames.contains(p.rsplit_once('/').map_or(p, |(_, b)| b)))
        {
            out.push(text.to_string());
        }
    }
    out
}

/// Arguments of [`unmerge_protected_symlinks`].
struct UnmergeProtectedArgs<'a> {
    root: &'a Path,
    category: &'a str,
    pf: &'a str,
    others_in_slot: &'a [Option<String>],
    infodirs_inodes: &'a BTreeSet<(u64, u64)>,
    protected_symlinks: &'a mut ProtectedSymlinks,
    listing: &'a mut ebuild_merge::MergeListing,
}

/// Portage's `_unmerge_protected_symlinks`: for the leftover
/// `protected_symlinks`, return early when a same-slot instance owns the
/// path; otherwise search every installed package for owners of the
/// symlink path (an exact record, or a record under it — Portage's
/// `getcontents` materialises implicit parent dirs) and unlink it when
/// only this package owns it, re-running `remove_dirs` over its ancestors.
/// Returns the search elog lines (empty when the early return fires).
/// Portage: dbapi/vartree.py, _unmerge_protected_symlinks.
fn unmerge_protected_symlinks(args: UnmergeProtectedArgs<'_>) -> Result<Vec<String>, String> {
    let UnmergeProtectedArgs {
        root,
        category,
        pf,
        others_in_slot,
        infodirs_inodes,
        protected_symlinks,
        listing,
    } = args;
    if protected_symlinks.is_empty() {
        return Ok(Vec::new());
    }
    let flat: Vec<String> = {
        let mut set = BTreeSet::new();
        for syms in protected_symlinks.values() {
            set.extend(syms.iter().cloned());
        }
        set.into_iter().collect()
    };

    for f in &flat {
        for other in others_in_slot.iter().flatten() {
            let inodes = recorded_parent_inodes(root, other);
            if contents_isowner(root, other, f, &inodes) {
                // Another same-slot instance owns a file via this
                // symlink: skip the search (the trailing preserved
                // notice still fires in the caller).
                return Ok(Vec::new());
            }
        }
    }

    let mut elog = vec![
        String::new(),
        "Directory symlink(s) may need protection:".to_string(),
        String::new(),
    ];
    for f in &flat {
        elog.push(format!(
            "\t{}",
            root.join(f.trim_start_matches('/')).display()
        ));
    }
    elog.extend(
        [
            "",
            "Use the UNINSTALL_IGNORE variable to exempt specific symlinks",
            "from the following search (see the make.conf man page).",
            "",
            "Searching all installed packages for files installed via above symlink(s)...",
            "",
        ]
        .into_iter()
        .map(String::from),
    );

    let db = portage_vdb::for_root(root);
    let all = db.read_file_all("CONTENTS").map_err(|e| e.to_string())?;
    let mut owned = false;
    'scan: for (key, bytes) in &all {
        if key.category == category && key.pf == pf {
            continue;
        }
        let Some(bytes) = bytes else { continue };
        let Ok(text) = std::str::from_utf8(bytes) else {
            continue;
        };
        for f in &flat {
            if contents_owns_or_under(text, f) {
                owned = true;
                break 'scan;
            }
        }
    }

    if !owned {
        elog.push(
            "The above directory symlink(s) are all safe to remove. Removing them now..."
                .to_string(),
        );
        elog.push(String::new());
        let mut dirs = Vec::new();
        for syms in protected_symlinks.values() {
            for relative_path in syms {
                let obj = root.join(relative_path.trim_start_matches('/'));
                let mut parent = obj.parent().map(Path::to_path_buf);
                while let Some(p) = parent {
                    if p == root || !p.starts_with(root) {
                        break;
                    }
                    if let Ok(meta) = std::fs::symlink_metadata(&p) {
                        dirs.push((p.clone(), (meta.dev(), meta.ino())));
                    }
                    parent = p.parent().map(Path::to_path_buf);
                }
                unlink_tolerant(&obj).map_err(|e| format!("{}: {e}", obj.display()))?;
                listing.unmerge_removed("sym", &obj);
            }
        }
        protected_symlinks.clear();
        remove_dirs(
            root,
            dirs,
            protected_symlinks,
            infodirs_inodes,
            &mut *listing,
        );
    }
    Ok(elog)
}

/// Echo the R4b lines (` * `, Portage's echo module) and append them to the
/// elog summary log; both best-effort around a successful unmerge.
/// Portage: dbapi/vartree.py, dblink._elog("elog", "postrm", ...).
pub(crate) fn emit_unmerge_elog(root: &Path, category: &str, pf: &str, lines: &[String]) {
    if lines.is_empty() {
        return;
    }
    if crate::elog::echo_enabled() {
        for line in lines {
            println!(" * {line}");
        }
    }
    if crate::elog::module_enabled("save_summary") {
        let _ = crate::elog::save_summary_process(
            &crate::elog::logdir(root),
            &format!("{category}/{pf}"),
            &lines.join("\n"),
        );
    }
}

/// `remove_file` tolerating what Portage's `unlink()` tolerates beyond
/// "already gone": the type-confusion pair (a path that changed kind
/// mid-unmerge), so a stale `CONTENTS` line can never abort the removal.
/// Portage: dbapi/vartree.py, `_ignored_unlink_errnos`.
fn unlink_tolerant(dest: &Path) -> std::io::Result<()> {
    ebuild_merge::drop_setid_bits_if_hardlinked(dest)?;
    match std::fs::remove_file(dest) {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(e) if matches!(e.raw_os_error(), Some(n) if n == libc::EISDIR || n == libc::ENOTDIR) => {
            Ok(())
        }
        Err(e) => Err(e),
    }
}

/// Filenames the install-info index leaves behind.
/// Portage: dbapi/vartree.py, _infodir_cleanup.
const INFODIR_CLEANUP: [&str; 2] = ["dir", "dir.old"];

/// Removes leftover install-info index files so the `rmdir` can succeed.
/// Fires for a literal `info` name or an `INFOPATH`/`INFODIR` inode match;
/// only regular files are deleted.
/// Portage: dbapi/vartree.py, _unmerge_dirs.
fn cleanup_info_dir(
    dest: &Path,
    inode_key: (u64, u64),
    infodirs_inodes: &BTreeSet<(u64, u64)>,
    listing: &mut ebuild_merge::MergeListing,
) {
    let is_info_dir = infodirs_inodes.contains(&inode_key)
        || dest.file_name().and_then(|n| n.to_str()) == Some("info");
    if !is_info_dir {
        return;
    }
    let Ok(entries) = portage_util::read_dir_entries(dest) else {
        return;
    };
    let names: Vec<String> = entries
        .into_iter()
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .collect();
    if names.is_empty()
        || names.len() > INFODIR_CLEANUP.len()
        || !names.iter().all(|n| INFODIR_CLEANUP.contains(&n.as_str()))
    {
        return;
    }
    for name in &names {
        let child = dest.join(name);
        if std::fs::symlink_metadata(&child).is_ok_and(|m| m.is_file()) {
            let _ = ebuild_merge::drop_setid_bits_if_hardlinked(&child);
            match std::fs::remove_file(&child) {
                Ok(()) => listing.unmerge_removed("obj", &child),
                Err(_) => listing.show_unmerge("!!!", "", "obj", &child),
            }
        }
    }
}

/// Removes this package's literal `dir` entries, tolerating "already gone"
/// and "not empty". Deleting a directory also deletes orphaned symlinks
/// pointing at it and re-queues newly-emptied parents. `dirs` is a LIFO
/// stack so a directory can be pushed back after popping.
/// Portage: dbapi/vartree.py, _unmerge_dirs.
fn remove_dirs(
    root: &Path,
    dirs: Vec<(PathBuf, (u64, u64))>,
    protected_symlinks: &mut ProtectedSymlinks,
    infodirs_inodes: &BTreeSet<(u64, u64)>,
    listing: &mut ebuild_merge::MergeListing,
) {
    // Sorted ascending so `pop()` visits deepest paths first (a path
    // sorts after its own ancestor).
    let mut stack = dirs;
    stack.sort_by(|a, b| a.0.cmp(&b.0));
    let mut revisit: BTreeMap<PathBuf, (u64, u64)> = BTreeMap::new();

    while let Some((dest, inode_key)) = stack.pop() {
        cleanup_info_dir(&dest, inode_key, infodirs_inodes, &mut *listing);
        match std::fs::remove_dir(&dest) {
            Ok(()) => {
                listing.unmerge_removed("dir", &dest);
                let Some(unmerge_syms) = protected_symlinks.remove(&inode_key) else {
                    continue;
                };
                let mut parents: BTreeSet<PathBuf> = BTreeSet::new();
                for relative_path in &unmerge_syms {
                    let sym_dest = root.join(relative_path.trim_start_matches('/'));
                    match std::fs::remove_file(&sym_dest) {
                        Ok(()) => {
                            listing.unmerge_removed("sym", &sym_dest);
                            if let Some(parent) = sym_dest.parent() {
                                parents.insert(parent.to_path_buf());
                            }
                        }
                        Err(_) => listing.show_unmerge("!!!", "", "sym", &sym_dest),
                    }
                }
                // Walk each newly-emptied ancestor chain, re-queuing failed
                // rmdirs now that the symlink is gone.
                let mut recursive_parents: BTreeSet<PathBuf> = BTreeSet::new();
                for parent in parents {
                    let mut cur = parent;
                    while revisit.contains_key(&cur) {
                        recursive_parents.insert(cur.clone());
                        match cur.parent() {
                            Some(p) => cur = p.to_path_buf(),
                            None => break,
                        }
                    }
                }
                for parent in recursive_parents {
                    if let Some(key) = revisit.remove(&parent) {
                        stack.push((parent, key));
                    }
                }
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                // Already gone: tolerate, no revisit needed.
            }
            Err(_) => {
                // Any other tolerated failure (chiefly "not empty") is
                // tracked for a possible later revisit.
                listing.unmerge_kept("!empty", "dir", &dest);
                revisit.insert(dest, inode_key);
            }
        }
    }
}

/// Options for `run_unmerge`. `config_protect`/`config_protect_mask`
/// are only consulted by `FEATURES=unmerge-orphans`; defaults match
/// `make.globals`, like `MergeOptions::default()`.
pub struct UnmergeOptions {
    pub debug: bool,
    pub shell: ebuild_phases::ShellBackend,
    pub config_protect: String,
    pub config_protect_mask: String,
    /// `unmerge-orphans` is a default-on `FEATURES` token, so `Default`
    /// is `true`. The env-var read only checks the literal value, not the
    /// accumulated default set -- setting `FEATURES` to any other token
    /// reads as `false` here, unlike Portage.
    pub unmerge_orphans: bool,
    /// `preserve-libs` in the resolved `FEATURES`; the package's own `RESTRICT` is checked
    /// per unmerge. Default token, so `Default` is `true`.
    /// Portage: vartree.py, dblink.__init__ and dblink.unmerge
    pub preserve_libs: bool,
    /// `UNINSTALL_IGNORE` paths the unmerge skips (the resolved scalar with
    /// the packdebug fold); mirrors `MergeOptions::uninstall_ignore`, which
    /// is where the three entry points resolve it.
    /// Portage: dbapi/vartree.py, _unmerge_pkgfiles; cnf/make.globals:93
    pub uninstall_ignore: String,
    /// Portage's `PORTAGE_CONFIGROOT`; only consulted by the masters-chain
    /// resolution reached via the `prerm`/`postrm` phase calls below.
    pub config_root: PathBuf,
    /// `pf`s of the same category the merge's replace loop already unmerged
    /// but a database backend keeps installed until the publishing commit.
    /// Left out of `others_in_slot`; empty everywhere else.
    pub already_unmerged: Vec<String>,
    /// Print the per-file unmerge listing to stdout: set only on the
    /// direct `ebuild <file> unmerge` path (and the direct merge's
    /// replace loop, via `MergeOptions.direct`). The `emerge -C` path
    /// stays silent.
    /// Portage: vartree.py, `dblink._display_merge`.
    pub direct: bool,
}

impl Default for UnmergeOptions {
    fn default() -> Self {
        Self {
            debug: false,
            shell: ebuild_phases::ShellBackend::default(),
            config_protect: "/etc".to_string(),
            config_protect_mask: "/etc/env.d".to_string(),
            unmerge_orphans: true,
            preserve_libs: true,
            uninstall_ignore: "/lib/modules/*".to_string(),
            config_root: PathBuf::from("/dev/null/no-config-root-configured"),
            already_unmerged: Vec::new(),
            direct: false,
        }
    }
}

/// Arguments of [`unmerge_pkgfiles`].
#[cfg(test)]
pub(crate) struct UnmergePkgfilesArgs<'a> {
    pub(crate) root: &'a Path,
    pub(crate) category: &'a str,
    pub(crate) pn: &'a str,
    pub(crate) pf: &'a str,
    pub(crate) also_keep: &'a [String],
    pub(crate) options: &'a UnmergeOptions,
    pub(crate) is_replacement: bool,
    pub(crate) replacement_preserved: &'a BTreeMap<String, Vec<String>>,
    pub(crate) replacement_needed: &'a [(String, Vec<crate::needed_elf::NeededEntry>)],
}

/// File-removal core of the unmerge: deletes every `CONTENTS` entry
/// deepest-first with the same skips as `remove_contents`, but no
/// `prerm`/`postrm` hooks and no vdb-directory removal. Split out so the
/// binpkg replace path can reuse it phase-free (a binpkg carries no
/// ebuild to source a phase from). `also_keep` folds into `others_in_slot`;
/// the `is_replacement`/`replacement_*` triple threads the replace-loop
/// preserved-libs state (empty on a standalone `emerge -C`).
/// Portage: dbapi/vartree.py, _unmerge_pkgfiles.
#[cfg(test)]
pub(crate) fn unmerge_pkgfiles(args: UnmergePkgfilesArgs<'_>) -> Result<(), String> {
    let UnmergePkgfilesArgs {
        root,
        category,
        pn,
        pf,
        also_keep,
        options,
        is_replacement,
        replacement_preserved,
        replacement_needed,
    } = args;
    unmerge_pkgfiles_into(UnmergePkgfilesIntoArgs {
        root,
        category,
        pn,
        pf,
        also_keep,
        options,
        is_replacement,
        replacement_preserved,
        replacement_needed,
        retire: None,
        listing: &mut ebuild_merge::MergeListing::new(false),
    })
    .map(|_| ())
}

/// Arguments of [`unmerge_pkgfiles_into`].
pub(crate) struct UnmergePkgfilesIntoArgs<'a> {
    pub(crate) root: &'a Path,
    pub(crate) category: &'a str,
    pub(crate) pn: &'a str,
    pub(crate) pf: &'a str,
    pub(crate) also_keep: &'a [String],
    pub(crate) options: &'a UnmergeOptions,
    pub(crate) is_replacement: bool,
    pub(crate) replacement_preserved: &'a BTreeMap<String, Vec<String>>,
    pub(crate) replacement_needed: &'a [(String, Vec<crate::needed_elf::NeededEntry>)],
    pub(crate) retire: Option<&'a mut ebuild_merge::RetireWrites>,
    /// The direct-path listing printer; a disabled listing is a no-op.
    pub(crate) listing: &'a mut ebuild_merge::MergeListing,
}

/// [`unmerge_pkgfiles`] collecting the registry/config-memory/other-entry
/// writes into `retire` instead of committing one by one; `None` commits
/// directly. Returns the R4b elog lines for the caller to echo and log.
/// See [`retire_entry`].
pub(crate) fn unmerge_pkgfiles_into(
    args: UnmergePkgfilesIntoArgs<'_>,
) -> Result<Vec<String>, String> {
    let UnmergePkgfilesIntoArgs {
        root,
        category,
        pn,
        pf,
        also_keep,
        options,
        is_replacement,
        replacement_preserved,
        replacement_needed,
        mut retire,
        listing,
    } = args;
    // Through the root's installed-database backend. An entry that exists
    // without a usable `CONTENTS` owns no recorded files, like Portage's
    // `getcontents()` returning `{}` on `ENOENT` and reading a non-UTF-8
    // file with `errors="replace"` (vartree.py, `dblink.getcontents`).
    let key = portage_vdb::EntryKey::new(category, pf);
    let db = portage_vdb::for_root(root);
    let not_installed = |e: &dyn std::fmt::Display| {
        format!(
            "{}: not installed ({e})",
            entry_path_for_message(root, category, pf).display()
        )
    };
    let entry_exists = db.has_entry(&key).unwrap_or(false);
    let contents_text = match db.read_file(&key, "CONTENTS") {
        Ok(Some(bytes)) => {
            if std::str::from_utf8(&bytes).is_err() {
                warn_invalid_db_entry(root, category, pf);
            }
            String::from_utf8_lossy(&bytes).into_owned()
        }
        Ok(None) if entry_exists => {
            warn_invalid_db_entry(root, category, pf);
            String::new()
        }
        Ok(None) if is_replacement => String::new(),
        Err(portage_vdb::Error::Io { source, .. })
            if source.raw_os_error() == Some(2) && (entry_exists || is_replacement) =>
        {
            if entry_exists {
                warn_invalid_db_entry(root, category, pf);
            }
            String::new()
        }
        Ok(None) => return Err(not_installed(&std::io::Error::from_raw_os_error(2))),
        Err(portage_vdb::Error::Io { source, .. }) => return Err(not_installed(&source)),
        Err(e) => return Err(not_installed(&e)),
    };

    // Every other installed version of this same category/PN in the same
    // SLOT, excluding self.
    let version = &pf[pn.len() + 1..];
    if installed_slot_is_invalid(root, category, pf) {
        warn_invalid_db_entry(root, category, pf);
    }
    let own_slot = ebuild_merge::read_installed_slot(root, category, pn, version);
    let mut others_in_slot: Vec<String> = match &own_slot {
        Some(slot) => portage_repo::installed_versions(root, category, pn)
            .into_iter()
            .map(|version| format!("{pn}-{version}"))
            .filter(|other_pf| other_pf != pf && !options.already_unmerged.contains(other_pf))
            .filter(|other_pf| {
                let version = &other_pf[pn.len() + 1..];
                ebuild_merge::read_installed_slot(root, category, pn, version).as_deref()
                    == Some(slot.as_str())
            })
            .collect(),
        None => Vec::new(),
    };
    for keep_pf in also_keep {
        if !others_in_slot.contains(keep_pf) {
            others_in_slot.push(keep_pf.clone());
        }
    }

    // `INFOPATH`/`INFODIR`, collated from `/etc/env.d/*`; see
    // `env_update::info_dirs_inodes` for why this stays a separate computation.
    let infodirs_inodes = env_update::info_dirs_inodes(root);

    // The `_conf_mem_file` memory `ebuild_merge` writes on merge, read once
    // up front, then pruned of every path this unmerge removes and rewritten.
    let cfgfiledict = ebuild_merge::read_cfgfiledict(root);
    let mut stale_confmem: Vec<String> = Vec::new();

    // Portage: _prune_plib_registry with unmerge=True (see
    // `ebuild_merge::preserve_libs_on_unmerge`). `own_slot` defaults to
    // `"0"` like the installed-slot fallback for a package with no slot.
    // On the files backend the shared registry is read-modify-written
    // under the per-root lock; the database backend holds it around the
    // whole deferred retire transaction.
    let preserved_paths = if retire.is_none() {
        let lock = ebuild_merge::root_unmerge_lock(root);
        let _guard = lock.lock().unwrap_or_else(|p| p.into_inner());
        ebuild_merge::preserve_libs_on_unmerge_into(ebuild_merge::PreserveLibsOnUnmergeIntoArgs {
            root,
            category,
            pn,
            pf,
            slot: own_slot.as_deref().unwrap_or("0"),
            contents_text: &contents_text,
            is_replacement,
            preserve_libs: options.preserve_libs
                && !ebuild_merge::installed_restricts_preserve_libs(root, category, pf),
            retire: retire.as_deref_mut(),
        })?
    } else {
        ebuild_merge::preserve_libs_on_unmerge_into(ebuild_merge::PreserveLibsOnUnmergeIntoArgs {
            root,
            category,
            pn,
            pf,
            slot: own_slot.as_deref().unwrap_or("0"),
            contents_text: &contents_text,
            is_replacement,
            preserve_libs: options.preserve_libs
                && !ebuild_merge::installed_restricts_preserve_libs(root, category, pf),
            retire: retire.as_deref_mut(),
        })?
    };

    let other_owners = other_owner_texts(OtherOwnerTextsArgs {
        root,
        category,
        pf,
        others_in_slot: &others_in_slot,
        already_unmerged: &options.already_unmerged,
        contents_text: &contents_text,
    });
    let elog = remove_contents(RemoveContentsArgs {
        root,
        category,
        pf,
        others_in_slot: &others_in_slot,
        other_owner_texts: &other_owners,
        replacing: also_keep,
        config_protect: &options.config_protect,
        config_protect_mask: &options.config_protect_mask,
        unmerge_orphans: options.unmerge_orphans,
        uninstall_ignore: &options.uninstall_ignore,
        infodirs_inodes: &infodirs_inodes,
        cfgfiledict: &cfgfiledict,
        stale_confmem: &mut stale_confmem,
        preserved_paths: &preserved_paths,
        contents_text: &contents_text,
        listing,
    })?;
    if !stale_confmem.is_empty() {
        // Another member of an unmerge group may have written the config
        // memory since this unmerge read it, so re-read under the lock
        // before pruning.
        // Portage: dbapi/vartree.py, dblink._unmerge_pkgfiles
        let lock = retire
            .is_none()
            .then(|| ebuild_merge::root_unmerge_lock(root));
        let _guard = lock
            .as_ref()
            .map(|lock| lock.lock().unwrap_or_else(|p| p.into_inner()));
        let mut updated = ebuild_merge::read_cfgfiledict(root);
        for filename in &stale_confmem {
            updated.remove(filename);
        }
        match retire.as_deref_mut() {
            Some(retire) => retire.set_config_memory(updated),
            None => ebuild_merge::write_cfgfiledict(root, &updated)?,
        }
    }

    // A preserved library whose last surviving consumer is the package now
    // being removed is orphaned: delete it and drop it from the registry.
    // In replacement mode a consumer owned by the old instance still counts,
    // the old instance's linkmap data is excluded, and the replacing
    // package's `NEEDED` lines feed explicitly (see
    // `ebuild_merge::find_unused_preserved_libs`).
    let own_files = !contents_text.trim().is_empty();
    if own_files {
        let being_unmerged: std::collections::BTreeSet<String> = portage_vdb::paths(&contents_text)
            .map(|(_, p)| p.to_string())
            .collect();
        // The unmerged instance itself, plus (database backends) the same-slot
        // instances this replace loop already unmerged: their entries stay
        // installed until the publishing commit, so they must not feed the
        // linkage map of the later instances' prune.
        let exclude_cpvs: Vec<String> = if is_replacement {
            std::iter::once(format!("{category}/{pf}"))
                .chain(
                    options
                        .already_unmerged
                        .iter()
                        .map(|gone| format!("{category}/{gone}")),
                )
                .collect()
        } else {
            Vec::new()
        };
        let lock = ebuild_merge::root_unmerge_lock(root);
        let _guard = retire
            .is_none()
            .then(|| lock.lock().unwrap_or_else(|p| p.into_inner()));
        ebuild_merge::prune_unused_preserved_libs_into(
            ebuild_merge::PruneUnusedPreservedLibsIntoArgs {
                root,
                unmerge_no_replacement: !is_replacement,
                being_unmerged: &|p| being_unmerged.contains(p),
                exclude_cpvs: &exclude_cpvs,
                replacement_preserved,
                replacement_needed,
                retire,
            },
        )?;
    }

    Ok(elog)
}

/// Removes the vdb entry directory itself, then best-effort `rmdir`s its
/// now-maybe-empty parent category directory (ignored on failure). Split
/// out so the binpkg replace path can drop an old entry phaselessly.
/// Portage: dbapi/vartree.py, dblink.delete.
pub(crate) fn delete_vdb_dir(root: &Path, category: &str, pf: &str) -> Result<(), String> {
    // Deletes the entry, then best-effort category `rmdir`.
    let db = portage_vdb::for_root(root);
    let mut txn = db.begin_write().map_err(|e| e.to_string())?;
    txn.delete_entry(&portage_vdb::EntryKey::new(category, pf))
        .map_err(|e| e.to_string())?;
    txn.commit().map_err(|e| e.to_string())
}

/// The last step of a standalone unmerge: with `retire` one transaction
/// holds the row deletion with the collected writes; without it the entry
/// directory is removed directly (see [`delete_vdb_dir`]).
pub(crate) fn retire_entry(
    root: &Path,
    category: &str,
    pf: &str,
    retire: Option<ebuild_merge::RetireWrites>,
) -> Result<(), String> {
    match retire {
        Some(writes) => writes.commit(root, &portage_vdb::EntryKey::new(category, pf)),
        None => delete_vdb_dir(root, category, pf),
    }
}

/// The directory of the installed entry `category/pf` as messages print
/// it; the bare `category/pf` on a backend with no such directory.
pub(crate) fn entry_path_for_message(root: &Path, category: &str, pf: &str) -> std::path::PathBuf {
    portage_vdb::for_root(root)
        .entry_path(&portage_vdb::EntryKey::new(category, pf))
        .unwrap_or_else(|| std::path::PathBuf::from(format!("{category}/{pf}")))
}

/// Warns about a damaged installed entry, naming its path like Portage's
/// `invalidentry` ("!!! Invalid db entry: <path>").
/// Portage: dbapi/__init__.py, vardbapi.invalidentry
pub(crate) fn warn_invalid_db_entry(root: &Path, category: &str, pf: &str) {
    eprintln!(
        "!!! Invalid db entry: {}",
        entry_path_for_message(root, category, pf).display()
    );
}

/// prerm -> delete files -> postrm, then the vdb entry itself.
/// A failing hook is reported and does not stop the removal.
/// Portage: top-level `unmerge()`.
pub fn run_unmerge(
    ebuild_path: &Path,
    root: &Path,
    portage_tmpdir: &Path,
    options: &UnmergeOptions,
) -> Result<i32, String> {
    let env = ebuild_phases::compute_unmerge_environment(ebuild_path, portage_tmpdir)?;
    let db = portage_vdb::for_root(root);
    let key = portage_vdb::EntryKey::new(env.category.as_str(), env.split.pf.as_str());
    let installed = db.has_entry(&key).unwrap_or(false);
    if !installed {
        return Err(format!(
            "{}: not installed",
            entry_path_for_message(root, &env.category, &env.split.pf).display()
        ));
    }
    remove_temp_environment(&env.t().join("environment"))?;
    let cpv_slot = crate::ebuild_merge::installed_cpv_slot(root, &env.category, &env.split.pf);

    let merge = crate::events::MergeBracket::start(&format!("{}/{}", env.category, env.split.pf));
    let prerm_status = ebuild_phases::run_single_phase(ebuild_phases::RunSinglePhaseArgs {
        ebuild_path,
        phase: "prerm",
        root,
        portage_tmpdir,
        debug: options.debug,
        config_root: &options.config_root,
        shell: options.shell,
        build_env: &[],
        log_file: crate::ebuild_phases::PhaseLog::Foreground,
    })?;
    if prerm_status != 0 {
        eprintln!("!!! FAILED prerm: {prerm_status}");
    }

    let mut retire = ebuild_merge::RetireWrites::for_root(root);
    let mut listing = ebuild_merge::MergeListing::new(options.direct);
    let has_contents = read_entry_text(root, &env.category, &env.split.pf, "CONTENTS")
        .is_some_and(|text| !text.trim().is_empty());
    let elog_lines = unmerge_pkgfiles_into(UnmergePkgfilesIntoArgs {
        root,
        category: &env.category,
        pn: &env.split.pn,
        pf: &env.split.pf,
        also_keep: &[],
        options,
        is_replacement: false,
        replacement_preserved: &BTreeMap::new(), // Standalone `emerge -C`: no replacing package.
        replacement_needed: &[],
        retire: retire.as_mut(),
        listing: &mut listing,
    })?;
    emit_unmerge_elog(root, &env.category, &env.split.pf, &elog_lines);

    let postrm_status = ebuild_phases::run_single_phase(ebuild_phases::RunSinglePhaseArgs {
        ebuild_path,
        phase: "postrm",
        root,
        portage_tmpdir,
        debug: options.debug,
        config_root: &options.config_root,
        shell: options.shell,
        build_env: &[],
        log_file: crate::ebuild_phases::PhaseLog::Foreground,
    })?;
    if postrm_status != 0 {
        eprintln!("!!! FAILED postrm: {postrm_status}");
    }

    let split_elog = std::env::var("FEATURES")
        .unwrap_or_default()
        .split_whitespace()
        .any(|t| t == "split-elog");
    process_unmerge_elog(root, &env, Some(cpv_slot), split_elog);

    if postrm_status == 0 {
        let cleanrm_status = ebuild_phases::run_single_phase(ebuild_phases::RunSinglePhaseArgs {
            ebuild_path,
            phase: "cleanrm",
            root,
            portage_tmpdir,
            debug: options.debug,
            config_root: &options.config_root,
            shell: options.shell,
            build_env: &[],
            log_file: crate::ebuild_phases::PhaseLog::Foreground,
        })?;
        if cleanrm_status != 0 {
            eprintln!("!!! FAILED cleanrm: {cleanrm_status}");
        }
    }

    retire_entry(root, &env.category, &env.split.pf, retire)?;
    merge.finish();
    if has_contents {
        env_update::run_env_update(root)?;
    }
    Ok(0)
}

/// Hands the removed package's `prerm`/`postrm` logging to the elog modules.
fn process_unmerge_elog(
    root: &Path,
    env: &ebuild_phases::Environment,
    cpv_slot: Option<String>,
    split_elog: bool,
) {
    crate::elog::process_batch(crate::elog::ProcessBatchArgs {
        logdir: &crate::elog::logdir(root),
        root_display: &root.display().to_string(),
        items: &[crate::elog::ElogTarget::new(
            format!("{}/{}", env.category, env.split.pf),
            env.t(),
            cpv_slot,
        )],
        phases: Some(&["prerm", "postrm"]),
        split_elog,
    });
}

#[cfg(test)]
mod tests;
