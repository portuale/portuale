//! Generated from catalyst 4.2.0 (`catalyst/base/stagebase.py`, `catalyst/targets/*.py`) by
//! `LLM/tools/catalyst/gen_keys.py`. Do not edit by hand.

pub const BASE_REQUIRED: &[&str] = &[
    "profile",
    "rel_type",
    "snapshot_treeish",
    "source_subpath",
    "subarch",
    "target",
    "version_stamp",
];

pub const BASE_VALID: &[&str] = &[
    "asflags",
    "binrepo_path",
    "catalyst_use",
    "cbuild",
    "cflags",
    "common_flags",
    "compression_mode",
    "cxxflags",
    "decompressor_search_order",
    "fcflags",
    "fflags",
    "hostuse",
    "install_mask",
    "interpreter",
    "keep_repos",
    "kerncache_path",
    "ldflags",
    "pkgcache_path",
    "portage_confdir",
    "portage_prefix",
    "profile",
    "rel_type",
    "rename_regexp",
    "repos",
    "snapshot_treeish",
    "source_subpath",
    "subarch",
    "target",
    "version_stamp",
];

pub const DISKIMAGE_STAGE1_REQUIRED: &[&str] = &["diskimage/packages"];

pub const DISKIMAGE_STAGE1_VALID: &[&str] = &["diskimage/packages", "diskimage/use"];

pub const DISKIMAGE_STAGE2_REQUIRED: &[&str] = &["boot/kernel"];

pub const DISKIMAGE_STAGE2_VALID: &[&str] = &[
    "boot/kernel",
    "diskimage/bootargs",
    "diskimage/depclean",
    "diskimage/empty",
    "diskimage/fsops",
    "diskimage/fsscript",
    "diskimage/gk_mainargs",
    "diskimage/modblacklist",
    "diskimage/motd",
    "diskimage/qcow2",
    "diskimage/qcow2_efisize",
    "diskimage/qcow2_roottype",
    "diskimage/qcow2_size",
    "diskimage/rcadd",
    "diskimage/rcdel",
    "diskimage/readme",
    "diskimage/rm",
    "diskimage/sshkey",
    "diskimage/type",
    "diskimage/unmerge",
    "diskimage/users",
    "diskimage/verify",
    "diskimage/volid",
    "repos",
];

pub const EMBEDDED_REQUIRED: &[&str] = &[];

pub const EMBEDDED_VALID: &[&str] = &[
    "boot/kernel",
    "embedded/empty",
    "embedded/fs-finish",
    "embedded/fs-ops",
    "embedded/fs-prepare",
    "embedded/fs-type",
    "embedded/linuxrc",
    "embedded/mergeroot",
    "embedded/packages",
    "embedded/rm",
    "embedded/root_overlay",
    "embedded/runscript",
    "embedded/unmerge",
    "embedded/use",
];

pub const LIVECD_STAGE1_REQUIRED: &[&str] = &["livecd/packages"];

pub const LIVECD_STAGE1_VALID: &[&str] = &["livecd/packages", "livecd/use"];

pub const LIVECD_STAGE2_REQUIRED: &[&str] = &["boot/kernel"];

pub const LIVECD_STAGE2_VALID: &[&str] = &[
    "boot/kernel",
    "livecd/bootargs",
    "livecd/cdtar",
    "livecd/depclean",
    "livecd/empty",
    "livecd/fsops",
    "livecd/fsscript",
    "livecd/fstype",
    "livecd/gk_mainargs",
    "livecd/iso",
    "livecd/iso_extra_partition",
    "livecd/linuxrc",
    "livecd/modblacklist",
    "livecd/motd",
    "livecd/overlay",
    "livecd/rcadd",
    "livecd/rcdel",
    "livecd/readme",
    "livecd/rm",
    "livecd/root_overlay",
    "livecd/type",
    "livecd/unmerge",
    "livecd/users",
    "livecd/verify",
    "livecd/volid",
    "repos",
];

pub const NETBOOT_REQUIRED: &[&str] = &["boot/kernel"];

pub const NETBOOT_VALID: &[&str] = &[
    "boot/kernel",
    "netboot/busybox_config",
    "netboot/extra_files",
    "netboot/linuxrc",
    "netboot/overlay",
    "netboot/packages",
    "netboot/root_overlay",
    "netboot/use",
];

pub const SNAPSHOT_REQUIRED: &[&str] = &["target"];

pub const SNAPSHOT_VALID: &[&str] = &["snapshot_treeish", "target"];

pub const STAGE1_REQUIRED: &[&str] = &[];

pub const STAGE1_VALID: &[&str] = &["chost", "update_seed", "update_seed_command"];

pub const STAGE2_REQUIRED: &[&str] = &[];

pub const STAGE2_VALID: &[&str] = &["chost"];

pub const STAGE3_REQUIRED: &[&str] = &[];

pub const STAGE3_VALID: &[&str] = &[];

pub const STAGE4_REQUIRED: &[&str] = &["stage4/packages"];

pub const STAGE4_VALID: &[&str] = &[
    "boot/kernel",
    "repos",
    "stage4/empty",
    "stage4/fsscript",
    "stage4/gk_mainargs",
    "stage4/groups",
    "stage4/linuxrc",
    "stage4/packages",
    "stage4/rcadd",
    "stage4/rcdel",
    "stage4/rm",
    "stage4/root_overlay",
    "stage4/ssh_public_keys",
    "stage4/unmerge",
    "stage4/use",
    "stage4/users",
];

/// `(target, own required keys, own valid keys)`; the base lists apply to every target but `snapshot`.
pub const TARGETS: &[(&str, &[&str], &[&str])] = &[
    (
        "diskimage-stage1",
        DISKIMAGE_STAGE1_REQUIRED,
        DISKIMAGE_STAGE1_VALID,
    ),
    (
        "diskimage-stage2",
        DISKIMAGE_STAGE2_REQUIRED,
        DISKIMAGE_STAGE2_VALID,
    ),
    ("embedded", EMBEDDED_REQUIRED, EMBEDDED_VALID),
    ("livecd-stage1", LIVECD_STAGE1_REQUIRED, LIVECD_STAGE1_VALID),
    ("livecd-stage2", LIVECD_STAGE2_REQUIRED, LIVECD_STAGE2_VALID),
    ("netboot", NETBOOT_REQUIRED, NETBOOT_VALID),
    ("snapshot", SNAPSHOT_REQUIRED, SNAPSHOT_VALID),
    ("stage1", STAGE1_REQUIRED, STAGE1_VALID),
    ("stage2", STAGE2_REQUIRED, STAGE2_VALID),
    ("stage3", STAGE3_REQUIRED, STAGE3_VALID),
    ("stage4", STAGE4_REQUIRED, STAGE4_VALID),
];
