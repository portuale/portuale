//! What a catalyst 4.2.0 run would use (`--plan`) and do (`--explain`).
//! Nothing here touches the disk.

use super::catalyst::Item;
use super::catalyst_conf::Conf;
use super::catalyst_spec::Spec;

fn step(what: &str, msg: String) -> Item {
    Item {
        kind: "step",
        line: 0,
        key: what.to_string(),
        msg,
    }
}

fn problem(msg: &str) -> Vec<Item> {
    vec![Item {
        kind: "error",
        line: 0,
        key: "plan".into(),
        msg: msg.into(),
    }]
}

/// The file extension `compression_mode` gives the stage tarball
/// (`DeComp/definitions.py`).
fn extension(mode: &str) -> Option<&'static str> {
    Some(match mode {
        "lbzip2" | "bzip2" => "tar.bz2",
        "xz" | "pixz" => "tar.xz",
        "gzip" => "tar.gz",
        "lzip" => "tar.lzip",
        "lzma" => "tar.lzma",
        "lzop" => "tar.lzop",
        "tar" => "tar",
        "squashfs_xz" | "squashfs_gzip" => "squashfs",
        _ => return None,
    })
}

/// The directories and files a run of the spec uses; `Err` holds what stops
/// the plan.
pub fn plan(spec: &Spec, conf: &Conf, versioned_flag: bool) -> Result<Vec<Item>, Vec<Item>> {
    let c = |k: &str| conf.get(k).unwrap_or_default();
    let store = c("storedir");
    let repo = c("repo_name");
    let Some(target) = spec.text("target") else {
        return Err(problem("target is needed to plan"));
    };
    let mut items = Vec::new();
    let treeish = spec.text("snapshot_treeish");
    let snapshot_file = treeish
        .as_ref()
        .map(|t| format!("{store}/snapshots/{repo}-{t}.sqfs"));
    if target == "snapshot" {
        let Some(file) = snapshot_file else {
            return Err(problem("snapshot_treeish is needed to plan a snapshot"));
        };
        items.push(step(
            "repository",
            format!("{}/{repo}.git", c("repos_storedir")),
        ));
        items.push(step("snapshot", file.clone()));
        items.push(step(
            "lock",
            format!(
                "{store}/snapshots/{repo}-{}.lock",
                treeish.unwrap_or_default()
            ),
        ));
        return Ok(items);
    }
    let (Some(subarch), Some(rel), Some(stamp)) = (
        spec.text("subarch"),
        spec.text("rel_type"),
        spec.text("version_stamp"),
    ) else {
        return Err(problem(
            "subarch, rel_type and version_stamp are needed to plan",
        ));
    };
    let name = format!("{target}-{subarch}-{stamp}");
    let plain = format!("{rel}/{target}-{subarch}");
    let cache = if versioned_flag || conf.has_option("versioned_cache") {
        format!("{rel}/{name}")
    } else {
        plain
    };
    if let Some(src) = spec.text("source_subpath") {
        items.push(step(
            "seed",
            format!("{store}/builds/{src} (plus the extension of the first match in decompressor_search_order)"),
        ));
    }
    if let Some(file) = snapshot_file {
        items.push(step("snapshot", file));
    }
    items.push(step("chroot", format!("{store}/tmp/{rel}/{name}")));
    items.push(step("lock", format!("{store}/tmp/{rel}/{name}.lock")));
    items.push(step(
        "autoresume",
        format!("{store}/tmp/{rel}/.autoresume-{name}"),
    ));
    items.push(step(
        "packages",
        spec.text("pkgcache_path")
            .unwrap_or_else(|| format!("{store}/packages/{cache}")),
    ));
    items.push(step(
        "kerncache",
        spec.text("kerncache_path")
            .unwrap_or_else(|| format!("{store}/kerncache/{cache}")),
    ));
    let mode = spec
        .text("compression_mode")
        .unwrap_or_else(|| c("compression_mode").to_string());
    let Some(ext) = extension(&mode) else {
        return Err(problem(&format!(
            "compression_mode {mode:?} has no known extension"
        )));
    };
    let file = format!("{store}/builds/{rel}/{name}.{ext}");
    items.push(step("artefact", file.clone()));
    items.push(step("artefact", format!("{file}.CONTENTS.gz")));
    if conf.get("digests").is_some() {
        items.push(step("artefact", format!("{file}.DIGESTS")));
        items.push(step("artefact", format!("{file}.sha256")));
    }
    Ok(items)
}

const PREPARE: &[&str] = &[
    "unpack",
    "config_profile_link",
    "setup_confdir",
    "process_repos",
];
const BASE_BUILD: &[&str] = &["bind", "chroot_setup", "setup_environment"];

/// `(target, build steps, finish steps)` after the shared ones; `+` in the
/// finish list means "then the completion steps".
const SEQUENCES: &[(&str, &[&str], &[&str])] = &[
    ("stage1", &["run_local", "preclean"], &["clean", "+"]),
    ("stage2", &["run_local", "preclean"], &["clean", "+"]),
    ("stage3", &["run_local", "preclean"], &["clean", "+"]),
    (
        "stage4",
        &[
            "build_packages",
            "build_kernel",
            "bootloader",
            "root_overlay",
            "fsscript",
            "preclean",
            "rcupdate",
            "unmerge",
        ],
        &[
            "remove",
            "groups",
            "users",
            "ssh_public_keys",
            "empty",
            "clean",
            "+",
        ],
    ),
    (
        "embedded",
        &[
            "build_kernel",
            "build_packages",
            "root_overlay",
            "fsscript",
            "unmerge",
        ],
        &["remove", "empty", "clean", "capture", "+"],
    ),
    ("livecd-stage1", &["build_packages"], &["clean", "+"]),
    (
        "livecd-stage2",
        &[
            "run_local",
            "build_kernel",
            "bootloader",
            "preclean",
            "livecd_update",
            "root_overlay",
            "fsscript",
            "rcupdate",
            "unmerge",
        ],
        &[
            "remove",
            "empty",
            "clean",
            "target_setup",
            "setup_overlay",
            "create_iso",
            "+",
        ],
    ),
    ("diskimage-stage1", &["build_packages"], &["clean", "+"]),
    (
        "diskimage-stage2",
        &[
            "run_local",
            "build_kernel",
            "preclean",
            "diskimage_update",
            "fsscript",
            "rcupdate",
            "unmerge",
        ],
        &["remove", "empty", "clean", "create_qcow2", "+"],
    ),
    (
        "netboot",
        &[
            "build_packages",
            "root_overlay",
            "copy_files_to_image",
            "setup_overlay",
            "build_kernel",
            "move_kernels",
            "remove",
            "empty",
        ],
        &["clean", "clear_autoresume"],
    ),
];

/// The steps catalyst runs for `target`, in order, with the conditions that
/// skip some of them. `None` for an unknown target.
pub fn explain(target: &str) -> Option<Vec<Item>> {
    let mut items = Vec::new();
    if target == "snapshot" {
        for (what, msg) in [
            (
                "run",
                "treeish `stable`: clone the repository bare (depth 1) or fetch into it",
            ),
            (
                "run",
                "git archive of the treeish, piped into tar2sqfs (gzip) to the snapshot file",
            ),
        ] {
            items.push(step(what, msg.to_string()));
        }
        return Some(items);
    }
    let (_, build, finish) = SEQUENCES.iter().find(|(t, ..)| *t == target)?;
    for s in PREPARE {
        items.push(step("prepare", (*s).to_string()));
    }
    for s in BASE_BUILD {
        items.push(step("build", (*s).to_string()));
    }
    items.push(step(
        "build",
        "enter_chroot (only with --enter-chroot)".into(),
    ));
    for s in *build {
        let msg = match (target, *s) {
            (
                "livecd-stage2",
                "bootloader" | "preclean" | "livecd_update" | "root_overlay" | "fsscript"
                | "rcupdate" | "unmerge",
            ) => {
                format!("{s} (not with -F)")
            }
            _ => (*s).to_string(),
        };
        items.push(step("build", msg));
    }
    for s in *finish {
        if *s == "+" {
            for (what, msg) in [
                ("finish", "capture (not with -F)"),
                ("finish", "with keepwork: clear_autoresume"),
                (
                    "finish",
                    if target == "stage1" {
                        "with seedcache: remove_autoresume, clean_stage1 (keeps the seed chroot)"
                    } else {
                        "with seedcache: remove_autoresume"
                    },
                ),
                ("finish", "otherwise: remove_autoresume, remove_chroot"),
            ] {
                items.push(step(what, msg.to_string()));
            }
        } else {
            items.push(step("finish", (*s).to_string()));
        }
    }
    Some(items)
}

pub fn targets_with_sequences() -> Vec<&'static str> {
    SEQUENCES.iter().map(|(t, ..)| *t).collect()
}
