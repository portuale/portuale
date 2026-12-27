//! Blockers against installed packages and file collisions.

use crate::ebuild_merge::*;

/// `mypkglist = others_in_slot + blockers`: the blocker half. Portage's
/// `dblink._blockers` is injected by the depgraph resolver, which knows
/// the full graph by merge time; standalone `ebuild <file> merge` has no
/// depgraph, so this resolves config, computes effective USE, flattens
/// all five `*DEPEND` keys and matches every blocker atom against every
/// installed package. Weak vs. strong blockers are not distinguished
/// (Portage's `mypkglist` construction doesn't either).
///
/// Degrades to an empty set on any resolution failure: a missed
/// exclusion only reports an ordinary collision, never a silent
/// corruption.
// Portage: vartree.py, dblink.merge
pub(crate) fn blocked_installed_packages(
    root: &Path,
    config_root: &Path,
    env: &ebuild_phases::Environment,
    slot: &str,
    repository: &str,
) -> HashSet<(String, String)> {
    (|| -> Option<HashSet<(String, String)>> {
        let repo_root = ebuild_phases::repo_root_for(&env.pkg_dir)?;
        let metadata =
            portage_repo::repo_aux_metadata(&repo_root, &env.category, &env.split.pf).ok()?;

        let repos = portage_repo::find_repos(config_root).ok()?;
        let main_repo = repos.iter().find(|r| r.is_main)?;
        let overlay_repos: Vec<(String, PathBuf)> = repos
            .iter()
            .filter(|r| !r.is_main)
            .map(|r| (r.name.clone(), r.location.clone()))
            .collect();
        let repo_masters: HashMap<String, Vec<PathBuf>> = repos
            .iter()
            .map(|r| (r.name.clone(), r.masters.clone()))
            .collect();
        let repo_aliases: Vec<(String, PathBuf)> = repos
            .iter()
            .flat_map(|r| r.aliases.iter().map(|a| (a.clone(), r.location.clone())))
            .collect();
        let config = portage_profile::resolve_config(portage_profile::ResolveConfigArgs {
            config_root,
            main_repo_location: &main_repo.location,
            overlay_repos: &overlay_repos,
            repo_aliases: &repo_aliases,
            main_repo_name: &main_repo.name,
            repo_masters: &repo_masters,
            eroot: root,
        })
        .ok()?;

        let iuse = metadata.get("IUSE").map(String::as_str).unwrap_or_default();
        let keywords: Vec<String> = metadata
            .get("KEYWORDS")
            .map(|s| s.split_whitespace().map(String::from).collect())
            .unwrap_or_default();
        let candidate_str = format!(
            // match-str-ok: installed-package env fields, not a Candidate
            "{}/{}-{}:{slot}/{slot}::{repository}",
            env.category, env.split.pn, env.split.pvr
        );
        let use_flags = portage_repo::effective_use_flags(portage_repo::EffectiveUseFlagsArgs {
            config: &config,
            iuse,
            keywords: &keywords,
            candidate_str: &candidate_str,
            build_id: None,
            category: &env.category,
            package: &env.split.pn,
            eapi: metadata.get("EAPI").map(String::as_str).unwrap_or(""),
            masked_use: metadata.get("MASKED_USE").map(String::as_str).unwrap_or(""),
            restrict: metadata.get("RESTRICT").map(String::as_str).unwrap_or(""),
            properties: metadata.get("PROPERTIES").map(String::as_str).unwrap_or(""),
        });

        let dep_keys = ["DEPEND", "RDEPEND", "BDEPEND", "PDEPEND", "IDEPEND"];
        let mut depstr = String::new();
        for dep_key in dep_keys {
            if let Some(d) = metadata.get(dep_key) {
                depstr.push_str(d);
                depstr.push(' ');
            }
        }
        let tokens: Vec<String> = depstr.split_whitespace().map(String::from).collect();
        let flat_deps = portage_use_reduce::use_reduce_flat(
            &tokens,
            &use_flags,
            portage_use_reduce::MatchMode::Normal,
        )
        .ok()?;
        Some(blockers_from_flat_deps(root, &flat_deps))
    })()
    .unwrap_or_default()
}

/// The installed-package scan + blocker-atom match half, split out so
/// `merge_binpkg` can reuse it: a binpkg's `*DEPEND` files are already
/// USE-reduced at build time. Matches every `!atom`/`!!atom` against
/// every installed entry (`category/pf:slot/sub_slot`).
// Portage: vartree.py, dblink.merge
pub(crate) fn blockers_from_flat_deps(
    root: &Path,
    flat_deps: &[String],
) -> HashSet<(String, String)> {
    (|| -> Option<HashSet<(String, String)>> {
        // Category by category, like the old walk: list the category,
        // then read each entry's `SLOT`, then the next category.
        let db = portage_vdb::for_root(root);
        let installed: Vec<(String, String, String)> = db
            .categories()
            .ok()?
            .into_iter()
            .flat_map(|category_name| {
                db.category_entries(&category_name)
                    .into_iter()
                    .flatten()
                    .map(move |pf| {
                        // Through the vdb seam, so the scan sees the same
                        // normalised `SLOT` every consumer does.
                        let slot = portage_repo::vdb_entry_slot(root, &category_name, &pf);
                        let (slot, sub_slot) = slot
                            .split_once('/')
                            .map(|(s, ss)| (s.to_string(), ss.to_string()))
                            .unwrap_or_else(|| (slot.clone(), slot.clone()));
                        let candidate_str = format!("{category_name}/{pf}:{slot}/{sub_slot}");
                        (category_name.clone(), pf, candidate_str)
                    })
                    .collect::<Vec<_>>()
            })
            .collect();
        let installed_strs: Vec<&str> = installed.iter().map(|(_, _, s)| s.as_str()).collect();
        let by_str: HashMap<&str, &(String, String, String)> = installed_strs
            .iter()
            .copied()
            .zip(installed.iter())
            .collect();

        let mut blocked: HashSet<(String, String)> = HashSet::new();
        for tok in flat_deps {
            let Some(dep_atom) = portage_dep::parse_atom(tok) else {
                continue;
            };
            if dep_atom.blocker == portage_dep::Blocker::None {
                continue;
            }
            if let Some(matched) = portage_dep::match_from_list(tok, &installed_strs) {
                for m in matched {
                    if let Some((category, pf, _)) = by_str.get(m) {
                        blocked.insert((category.clone(), pf.clone()));
                    }
                }
            }
        }
        Some(blocked)
    })()
    .unwrap_or_default()
}

/// PMS 13.4's symlink-over-directory ban (unconditional, but only for
/// the checked file-target/dangling symlinks) plus ordinary-collision
/// detection, preserve-libs exclusion and blocker exclusion.
/// `FEATURES=protect-owned` is decided by the caller from this
/// function's `collisions` plus `find_owners`, not inside. Walks `d`
/// read-only and file/symlink-only (directories merging into existing
/// directories are normal). Returns `(collisions, symlink_collisions,
/// plib_collisions, file_count, symlink_count, internal_collisions)` as
/// `ROOT`-relative absolute paths; `symlink_collisions` and
/// `internal_collisions` always abort, `plib_collisions` never does, and
/// the caller decides whether `collisions` aborts. Each internal
/// collision is `(target path, image paths landing on it)`.
// Portage: vartree.py, dblink._collision_protect
//
// The `(usize, usize)` pair is the collision line's `N`: regular
// files in the image (`file_list`) plus non-directory symlinks
// (`symlink_list`) — directories are never counted.
pub(crate) type CollisionsResult = Result<
    (
        Vec<String>,
        Vec<String>,
        BTreeMap<String, BTreeSet<String>>,
        usize,
        usize,
        Vec<(String, Vec<String>)>,
    ),
    String,
>;
/// Arguments of [`find_collisions`].
pub(crate) struct FindCollisionsArgs<'a> {
    pub(crate) d: &'a Path,
    pub(crate) root: &'a Path,
    pub(crate) category: &'a str,
    pub(crate) package: &'a str,
    pub(crate) new_pf: &'a str,
    pub(crate) slot: &'a str,
    pub(crate) config_protect: &'a str,
    pub(crate) config_protect_mask: &'a str,
    pub(crate) plib_inodes: &'a HashMap<(u64, u64), Vec<(String, String)>>,
    pub(crate) blocked: &'a HashSet<(String, String)>,
    pub(crate) collision_ignore: &'a str,
}

/// `COLLISION_IGNORE` patterns for Portage's collision check: each
/// `shlex.split()` token, with `/*` appended when it names an existing
/// directory under `root` (the path is normalized first).
/// Portage: vartree.py, dblink._collision_protect
fn collision_ignore_patterns(root: &Path, value: &str) -> Vec<String> {
    crate::ebuild_unmerge::shlex_split(value)
        .into_iter()
        .map(|x| {
            if root.join(x.trim_start_matches('/')).is_dir() {
                format!("{}/*", crate::info_files::normalize_path(&x))
            } else {
                x
            }
        })
        .collect()
}

pub(crate) fn find_collisions(args: FindCollisionsArgs<'_>) -> CollisionsResult {
    let FindCollisionsArgs {
        d,
        root,
        category,
        package,
        new_pf,
        slot,
        config_protect,
        config_protect_mask,
        plib_inodes,
        blocked,
        collision_ignore,
    } = args;
    let collision_ignore = collision_ignore_patterns(root, collision_ignore);
    let replaced = portage_repo::installed_versions(root, category, package)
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
        .map(|version| (category.to_string(), format!("{package}-{version}")));
    // The packages whose files this merge may overwrite.
    let leaving: Vec<ContentsIndex> = replaced
        .chain(blocked.iter().cloned())
        .map(|(category, pf)| ContentsIndex::installed(root, &category, &pf))
        .collect();

    let mut collisions = Vec::new();
    let mut symlink_collisions = Vec::new();
    let mut plib_collisions: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    // The collision line's `N`: regular files plus non-directory
    // symlinks (directories are never counted).
    // Portage: vartree.py, `dblink.treewalk` (`filelist`/`linklist`).
    let mut file_count = 0usize;
    let mut symlink_count = 0usize;
    let canon_root = std::fs::canonicalize(root).unwrap_or_else(|_| root.to_path_buf());
    let mut image_targets: BTreeMap<String, Vec<PathBuf>> = BTreeMap::new();
    let mut stack: Vec<PathBuf> = vec![PathBuf::new()];
    while let Some(relative_dir) = stack.pop() {
        let src_dir = d.join(&relative_dir);
        let children: Vec<PathBuf> = portage_util::read_dir_entries(&src_dir)
            .map_err(|e| format!("{}: {e}", src_dir.display()))?
            .into_iter()
            .map(|e| relative_dir.join(e.file_name()))
            .collect();

        for relative_path in children {
            let src = d.join(&relative_path);
            let dest = root.join(&relative_path);
            let abs_path = format!("/{}", relative_path.display());
            let file_type = std::fs::symlink_metadata(&src)
                .map_err(|e| format!("{}: {e}", src.display()))?
                .file_type();

            if file_type.is_dir() {
                stack.push(relative_path);
                continue;
            }

            // `os.walk` puts a directory-target symlink into `dirs`, not
            // `files`, so it is never collision-checked; only
            // file-target/dangling symlinks are checked below.
            // `metadata` follows the link like `os.walk`'s `is_dir()`
            // does; a dangling link errors and falls through to the
            // check.
            if file_type.is_symlink()
                && std::fs::metadata(&src).map(|m| m.is_dir()).unwrap_or(false)
            {
                continue;
            }
            if file_type.is_symlink() {
                symlink_count += 1;
            } else if file_type.is_file() {
                file_count += 1;
            }

            let target = resolved_image_target(ImageTargetArgs {
                root: &canon_root,
                relative_path: &relative_path,
            });
            image_targets.entry(target).or_default().push(relative_path);

            let Ok(dest_meta) = std::fs::symlink_metadata(&dest) else {
                continue;
            };

            if file_type.is_symlink() && dest_meta.is_dir() {
                symlink_collisions.push(abs_path);
                continue;
            }

            if let Some(plibs) = plib_inodes.get(&(dest_meta.dev(), dest_meta.ino())) {
                for (cpv, path) in plibs {
                    plib_collisions
                        .entry(cpv.clone())
                        .or_default()
                        .insert(path.clone());
                }
                continue;
            }

            let owned = leaving.iter().any(|index| index.owns(root, &abs_path));
            if owned || is_protected(root, config_protect, config_protect_mask, &dest) {
                continue;
            }
            if collision_ignore
                .iter()
                .any(|pattern| crate::install_mask::fnmatch(&abs_path, pattern))
            {
                continue;
            }
            collisions.push(abs_path);
        }
    }
    let internal_collisions = find_internal_collisions(FindInternalCollisionsArgs {
        d,
        targets: &image_targets,
    });
    Ok((
        collisions,
        symlink_collisions,
        plib_collisions,
        file_count,
        symlink_count,
        internal_collisions,
    ))
}

struct ImageTargetArgs<'a> {
    root: &'a Path,
    relative_path: &'a Path,
}

/// The `ROOT`-relative target path of an image entry: its parent directory
/// resolved through `ROOT`'s symlinks (like Portage's `os.path.realpath` on
/// the parent), joined to its basename.
/// Portage: vartree.py, dblink._collision_protect (`real_relative_path`)
fn resolved_image_target(args: ImageTargetArgs<'_>) -> String {
    let ImageTargetArgs {
        root,
        relative_path,
    } = args;
    let mut missing = Vec::new();
    let mut cur = relative_path.parent().unwrap_or_else(|| Path::new(""));
    let mut target = loop {
        if let Ok(real) = std::fs::canonicalize(root.join(cur)) {
            break real;
        }
        let Some(name) = cur.file_name() else {
            break root.to_path_buf();
        };
        missing.push(name);
        cur = cur.parent().unwrap_or_else(|| Path::new(""));
    };
    for name in missing.iter().rev() {
        target.push(name);
    }
    if let Some(base) = relative_path.file_name() {
        target.push(base);
    }
    let rel = target.strip_prefix(root).unwrap_or(&target);
    format!("/{}", rel.display())
}

struct ImageFilesDifferArgs<'a> {
    a: &'a Path,
    b: &'a Path,
}

/// Whether two image files differ for Portage's internal-collision check:
/// same inode is never a difference; otherwise type, mode, owner, group,
/// device number and content (link target for symlinks) are compared, never
/// atime/mtime/ctime.
/// Portage: util/_compare_files.py, compare_files
fn image_files_differ(args: ImageFilesDifferArgs<'_>) -> bool {
    let (Ok(ma), Ok(mb)) = (
        std::fs::symlink_metadata(args.a),
        std::fs::symlink_metadata(args.b),
    ) else {
        return true;
    };
    if (ma.dev(), ma.ino()) == (mb.dev(), mb.ino()) {
        return false;
    }
    let kind_a = ma.mode() & 0o170000;
    if kind_a != mb.mode() & 0o170000
        || ma.mode() & 0o7777 != mb.mode() & 0o7777
        || ma.uid() != mb.uid()
        || ma.gid() != mb.gid()
        || ma.rdev() != mb.rdev()
    {
        return true;
    }
    if kind_a == 0o120000 {
        return match (std::fs::read_link(args.a), std::fs::read_link(args.b)) {
            (Ok(ta), Ok(tb)) => ta != tb,
            _ => true,
        };
    }
    if ma.len() != mb.len() {
        return true;
    }
    match (std::fs::read(args.a), std::fs::read(args.b)) {
        (Ok(da), Ok(db)) => da != db,
        _ => true,
    }
}

struct FindInternalCollisionsArgs<'a> {
    d: &'a Path,
    targets: &'a BTreeMap<String, Vec<PathBuf>>,
}

/// Non-identical image files that resolve to one `ROOT` path, sorted by
/// target. Identical duplicates (same content and metadata, ignoring times)
/// are left alone, like Portage.
/// Portage: vartree.py, dblink._collision_protect (`internal_collisions`)
fn find_internal_collisions(args: FindInternalCollisionsArgs<'_>) -> Vec<(String, Vec<String>)> {
    let mut out = Vec::new();
    for (target, paths) in args.targets {
        if paths.len() < 2 {
            continue;
        }
        let mut sorted = paths.clone();
        sorted.sort();
        let differs = sorted.windows(2).any(|pair| {
            image_files_differ(ImageFilesDifferArgs {
                a: &args.d.join(&pair[0]),
                b: &args.d.join(&pair[1]),
            })
        });
        if differs {
            out.push((
                target.clone(),
                sorted.iter().map(|p| format!("/{}", p.display())).collect(),
            ));
        }
    }
    out
}

/// Arguments of [`internal_collision_message`].
pub(crate) struct InternalCollisionMessageArgs<'a> {
    pub(crate) cpv: &'a str,
    pub(crate) root: &'a Path,
    pub(crate) internal: &'a [(String, Vec<String>)],
}

/// The abort message for non-identical image files landing on one target.
/// Portage: vartree.py, dblink.treewalk (`internal_collisions`)
pub(crate) fn internal_collision_message(args: InternalCollisionMessageArgs<'_>) -> String {
    let InternalCollisionMessageArgs {
        cpv,
        root,
        internal,
    } = args;
    let mut lines = vec![
        format!(
            "Package '{cpv}' has internal collisions between non-identical files \
             (located in separate directories in the installation image (${{D}}) \
             corresponding to merged directories in the target filesystem (${{ROOT}})):"
        ),
        String::new(),
    ];
    for (target, sources) in internal {
        lines.push(format!(
            "\t{}",
            root.join(target.trim_start_matches('/')).display()
        ));
        for src in sources {
            lines.push(format!(
                "\t\t{}",
                root.join(src.trim_start_matches('/')).display()
            ));
        }
        lines.push(String::new());
    }
    lines.push(format!(
        "Package '{cpv}' NOT merged due to internal collisions between non-identical files."
    ));
    lines.join("\n")
}

struct OwnerAliasQueriesArgs<'a> {
    root: &'a Path,
    collisions: &'a [String],
}

/// Query spellings for [`find_owners`]: each collision path plus, for every
/// recorded parent directory with the same live `(dev, ino)`, that path
/// rebuilt under the recorded parent. Maps each query spelling back to the
/// collision string asked about (literal spellings win ties).
/// Portage: vartree.py, _owners_db._dir_aliases, iter_owners
fn owner_alias_queries(args: OwnerAliasQueriesArgs<'_>) -> (Vec<String>, BTreeMap<String, String>) {
    let OwnerAliasQueriesArgs { root, collisions } = args;
    let mut inode_dirs: BTreeMap<(u64, u64), BTreeSet<String>> = BTreeMap::new();
    if let Ok(all) = portage_vdb::for_root(root).read_file_all("CONTENTS") {
        let mut seen_parents = HashSet::new();
        for (_, bytes) in all {
            let Some(bytes) = bytes else { continue };
            let Ok(text) = std::str::from_utf8(&bytes) else {
                continue;
            };
            for (_, path) in portage_vdb::paths(text) {
                let Some(parent_path) = Path::new(path).parent() else {
                    continue;
                };
                let parent = parent_path.to_string_lossy().into_owned();
                if !seen_parents.insert(parent.clone()) {
                    continue;
                }
                if let Ok(meta) = std::fs::metadata(
                    root.join(parent_path.strip_prefix("/").unwrap_or(parent_path)),
                ) {
                    inode_dirs
                        .entry((meta.dev(), meta.ino()))
                        .or_default()
                        .insert(parent);
                }
            }
        }
    }
    let mut query_for: BTreeMap<String, String> = BTreeMap::new();
    for collision in collisions {
        query_for.insert(collision.clone(), collision.clone());
    }
    for collision in collisions {
        let path = Path::new(collision);
        let (Some(parent), Some(base)) = (path.parent(), path.file_name()) else {
            continue;
        };
        let parent_rel = parent.strip_prefix("/").unwrap_or(parent);
        if let Ok(meta) = std::fs::metadata(root.join(parent_rel))
            && let Some(dirs) = inode_dirs.get(&(meta.dev(), meta.ino()))
        {
            for dir in dirs {
                let rebuilt = if dir == "/" {
                    format!("/{}", base.to_string_lossy())
                } else {
                    format!("{dir}/{}", base.to_string_lossy())
                };
                query_for
                    .entry(rebuilt)
                    .or_insert_with(|| collision.clone());
            }
        }
    }
    (query_for.keys().cloned().collect(), query_for)
}

/// For each collision, the installed packages claiming it (by exact path
/// or under a symlinked parent directory of the same inode). A fresh scan
/// per abort (an error path only); no persistent reverse index here.
///
/// An entry name that is not `<package>-<version>` claims nothing, and
/// each value lists the matched collision strings from `collisions`.
pub(crate) fn find_owners(root: &Path, collisions: &[String]) -> BTreeMap<String, Vec<String>> {
    if collisions.is_empty() {
        return BTreeMap::new();
    }
    let (queries, query_for) = owner_alias_queries(OwnerAliasQueriesArgs { root, collisions });
    let paths: Vec<&[u8]> = queries.iter().map(|q| q.as_bytes()).collect();
    let Ok(claims) = portage_vdb::for_root(root).owners(&paths) else {
        return BTreeMap::new();
    };
    let mut grouped: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    for (path, key) in claims {
        if portage_repo::split_pf(&key.pf).is_none() {
            continue;
        }
        let query = String::from_utf8_lossy(&path).into_owned();
        if let Some(collision) = query_for.get(&query) {
            grouped
                .entry(format!("{}/{}", key.category, key.pf))
                .or_default()
                .insert(collision.clone());
        }
    }
    grouped
        .into_iter()
        .map(|(owner, paths)| (owner, paths.into_iter().collect()))
        .collect()
}

/// The file-collision message: every colliding path, annotated with the
/// installed packages claiming it (`(unclaimed)` when none did -- e.g. a
/// stray file with no owner). `aborted` selects the "NOT merged" ending;
/// otherwise the merge proceeds "despite file collisions", as Portage warns.
pub(crate) fn collision_message(
    root: &Path,
    cpv: &str,
    collisions: &[String],
    symlink_collisions: &[String],
    aborted: bool,
) -> String {
    let mut lines = Vec::new();
    if !symlink_collisions.is_empty() {
        lines.push(format!(
            "Package '{cpv}' NOT merged: one or more collisions between \
             symlinks and directories, forbidden by PMS section 13.4:"
        ));
        for f in symlink_collisions {
            lines.push(format!("\t{f}"));
        }
    }
    if !collisions.is_empty() {
        lines.push(
            "This package will overwrite one or more files that may belong \
             to other packages:"
                .to_string(),
        );
        let owners = find_owners(root, collisions);
        for (owner, paths) in &owners {
            lines.push(format!("{owner}:"));
            for f in paths {
                lines.push(format!("\t{f}"));
            }
        }
        let claimed: std::collections::HashSet<&String> = owners.values().flatten().collect();
        let unclaimed: Vec<&String> = collisions.iter().filter(|f| !claimed.contains(f)).collect();
        if !unclaimed.is_empty() {
            lines.push("(unclaimed):".to_string());
            for f in unclaimed {
                lines.push(format!("\t{f}"));
            }
        }
        lines.push(if aborted {
            format!("Package '{cpv}' NOT merged due to file collisions.")
        } else {
            format!("Package '{cpv}' merged despite file collisions.")
        });
    }
    lines.join("\n")
}
