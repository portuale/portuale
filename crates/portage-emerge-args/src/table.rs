//! Every `emerge` option Portage recognizes, implemented or not.

use crate::{Accept, Kind, OptSpec};

/// The rows in inventory order: implemented options first, then the ones only
/// recognized so the error can say so.
pub static OPTIONS: &[OptSpec] = &[
    OptSpec {
        long: "--pretend",
        short: Some('p'),
        kind: Kind::Flag,
        implemented: true,
    },
    OptSpec {
        long: "--ask-enter-invalid",
        short: None,
        kind: Kind::Flag,
        implemented: true,
    },
    OptSpec {
        long: "--ignore-default-opts",
        short: None,
        kind: Kind::Flag,
        implemented: true,
    },
    OptSpec {
        long: "--ask",
        short: Some('a'),
        kind: Kind::OptionalValue {
            separate: Accept::Choices(&["y", "n"]),
            inline: Accept::Any,
        },
        implemented: true,
    },
    OptSpec {
        long: "--read-news",
        short: None,
        kind: Kind::OptionalValue {
            separate: Accept::Choices(&["y", "n"]),
            inline: Accept::Any,
        },
        implemented: true,
    },
    OptSpec {
        long: "--newuse",
        short: Some('N'),
        kind: Kind::Flag,
        implemented: true,
    },
    OptSpec {
        long: "--changed-use",
        short: Some('U'),
        kind: Kind::Flag,
        implemented: true,
    },
    OptSpec {
        long: "--nodeps",
        short: Some('O'),
        kind: Kind::Flag,
        implemented: true,
    },
    OptSpec {
        long: "--onlydeps",
        short: Some('o'),
        kind: Kind::Flag,
        implemented: true,
    },
    OptSpec {
        long: "--onlydeps-with-rdeps",
        short: None,
        kind: Kind::OptionalValue {
            separate: Accept::Choices(&["y", "n"]),
            inline: Accept::Choices(&["True", "y", "n"]),
        },
        implemented: true,
    },
    OptSpec {
        long: "--onlydeps-with-ideps",
        short: None,
        kind: Kind::OptionalValue {
            separate: Accept::Choices(&["y", "n"]),
            inline: Accept::Choices(&["True", "y", "n"]),
        },
        implemented: true,
    },
    OptSpec {
        long: "--oneshot",
        short: Some('1'),
        kind: Kind::Flag,
        implemented: true,
    },
    OptSpec {
        long: "--tree",
        short: Some('t'),
        kind: Kind::Flag,
        implemented: true,
    },
    OptSpec {
        long: "--unordered-display",
        short: None,
        kind: Kind::Flag,
        implemented: true,
    },
    OptSpec {
        long: "--columns",
        short: None,
        kind: Kind::Flag,
        implemented: true,
    },
    OptSpec {
        long: "--alphabetical",
        short: None,
        kind: Kind::Flag,
        implemented: true,
    },
    OptSpec {
        long: "--color",
        short: None,
        kind: Kind::Value,
        implemented: true,
    },
    OptSpec {
        long: "--depclean-lib-check",
        short: None,
        kind: Kind::OptionalValue {
            separate: Accept::Choices(&["y", "n", "True"]),
            inline: Accept::Any,
        },
        implemented: true,
    },
    OptSpec {
        long: "--update",
        short: Some('u'),
        kind: Kind::Flag,
        implemented: true,
    },
    OptSpec {
        long: "--update-if-installed",
        short: None,
        kind: Kind::Flag,
        implemented: true,
    },
    OptSpec {
        long: "--noreplace",
        short: Some('n'),
        kind: Kind::Flag,
        implemented: true,
    },
    OptSpec {
        long: "--deep",
        short: Some('D'),
        kind: Kind::OptionalValue {
            separate: Accept::Integer,
            inline: Accept::Integer,
        },
        implemented: true,
    },
    OptSpec {
        long: "--backtrack",
        short: None,
        kind: Kind::OptionalValue {
            separate: Accept::Integer,
            inline: Accept::Integer,
        },
        implemented: true,
    },
    OptSpec {
        long: "--exclude",
        short: Some('X'),
        kind: Kind::Value,
        implemented: true,
    },
    OptSpec {
        long: "--reinstall-atoms",
        short: None,
        kind: Kind::Value,
        implemented: true,
    },
    OptSpec {
        long: "--useoldpkg-atoms",
        short: None,
        kind: Kind::Value,
        implemented: true,
    },
    OptSpec {
        long: "--rebuild-exclude",
        short: None,
        kind: Kind::Value,
        implemented: true,
    },
    OptSpec {
        long: "--rebuild-ignore",
        short: None,
        kind: Kind::Value,
        implemented: true,
    },
    OptSpec {
        long: "--dynamic-deps",
        short: None,
        kind: Kind::OptionalValue {
            separate: Accept::Choices(&["y", "n"]),
            inline: Accept::Any,
        },
        implemented: true,
    },
    OptSpec {
        long: "--misspell-suggestions",
        short: None,
        kind: Kind::OptionalValue {
            separate: Accept::Choices(&["y", "n"]),
            inline: Accept::Any,
        },
        implemented: true,
    },
    OptSpec {
        long: "--package-moves",
        short: None,
        kind: Kind::OptionalValue {
            separate: Accept::Choices(&["y", "n"]),
            inline: Accept::Any,
        },
        implemented: true,
    },
    OptSpec {
        long: "--implicit-system-deps",
        short: None,
        kind: Kind::OptionalValue {
            separate: Accept::Choices(&["y", "n"]),
            inline: Accept::Any,
        },
        implemented: true,
    },
    OptSpec {
        long: "--rebuild-if-new-slot",
        short: None,
        kind: Kind::OptionalValue {
            separate: Accept::Choices(&["y", "n"]),
            inline: Accept::Any,
        },
        implemented: true,
    },
    OptSpec {
        long: "--rebuild-if-unbuilt",
        short: None,
        kind: Kind::OptionalValue {
            separate: Accept::Choices(&["y", "n", "True"]),
            inline: Accept::Any,
        },
        implemented: true,
    },
    OptSpec {
        long: "--rebuild-if-new-rev",
        short: None,
        kind: Kind::OptionalValue {
            separate: Accept::Choices(&["y", "n", "True"]),
            inline: Accept::Any,
        },
        implemented: true,
    },
    OptSpec {
        long: "--rebuild-if-new-ver",
        short: None,
        kind: Kind::OptionalValue {
            separate: Accept::Choices(&["y", "n", "True"]),
            inline: Accept::Any,
        },
        implemented: true,
    },
    OptSpec {
        long: "--binpkg-changed-deps",
        short: None,
        kind: Kind::OptionalValue {
            separate: Accept::Choices(&["y", "n", "True"]),
            inline: Accept::Any,
        },
        implemented: true,
    },
    OptSpec {
        long: "--use-ebuild-visibility",
        short: None,
        kind: Kind::OptionalValue {
            separate: Accept::Choices(&["y", "n", "True"]),
            inline: Accept::Any,
        },
        implemented: true,
    },
    OptSpec {
        long: "--complete-graph",
        short: None,
        kind: Kind::OptionalValue {
            separate: Accept::Choices(&["y", "n", "True"]),
            inline: Accept::Any,
        },
        implemented: true,
    },
    OptSpec {
        long: "--ignore-world",
        short: None,
        kind: Kind::OptionalValue {
            separate: Accept::Choices(&["y", "n", "True"]),
            inline: Accept::Any,
        },
        implemented: true,
    },
    OptSpec {
        long: "--complete-graph-if-new-use",
        short: None,
        kind: Kind::OptionalValue {
            separate: Accept::Choices(&["y", "n"]),
            inline: Accept::Any,
        },
        implemented: true,
    },
    OptSpec {
        long: "--complete-graph-if-new-ver",
        short: None,
        kind: Kind::OptionalValue {
            separate: Accept::Choices(&["y", "n"]),
            inline: Accept::Any,
        },
        implemented: true,
    },
    OptSpec {
        long: "--usepkg-exclude",
        short: None,
        kind: Kind::Value,
        implemented: true,
    },
    OptSpec {
        long: "--usepkg-include",
        short: None,
        kind: Kind::Value,
        implemented: true,
    },
    OptSpec {
        long: "--getbinpkg-exclude",
        short: None,
        kind: Kind::Value,
        implemented: true,
    },
    OptSpec {
        long: "--getbinpkg-include",
        short: None,
        kind: Kind::Value,
        implemented: true,
    },
    OptSpec {
        long: "--buildpkg-exclude",
        short: None,
        kind: Kind::Value,
        implemented: true,
    },
    OptSpec {
        long: "--shell",
        short: None,
        kind: Kind::Value,
        implemented: true,
    },
    OptSpec {
        long: "--solver",
        short: None,
        kind: Kind::Value,
        implemented: true,
    },
    OptSpec {
        long: "--json",
        short: None,
        kind: Kind::Flag,
        implemented: true,
    },
    OptSpec {
        long: "--verbose",
        short: Some('v'),
        kind: Kind::OptionalValue {
            separate: Accept::Choices(&["y", "n"]),
            inline: Accept::Any,
        },
        implemented: true,
    },
    OptSpec {
        long: "--quiet",
        short: Some('q'),
        kind: Kind::OptionalValue {
            separate: Accept::Choices(&["y", "n"]),
            inline: Accept::Any,
        },
        implemented: true,
    },
    OptSpec {
        long: "--nospinner",
        short: None,
        kind: Kind::Flag,
        implemented: true,
    },
    OptSpec {
        long: "--deselect",
        short: Some('W'),
        kind: Kind::OptionalValue {
            separate: Accept::Choices(&["y", "n"]),
            inline: Accept::Any,
        },
        implemented: true,
    },
    OptSpec {
        long: "--unmerge",
        short: Some('C'),
        kind: Kind::Action,
        implemented: true,
    },
    OptSpec {
        long: "--depclean",
        short: Some('c'),
        kind: Kind::Action,
        implemented: true,
    },
    OptSpec {
        long: "--prune",
        short: Some('P'),
        kind: Kind::Action,
        implemented: true,
    },
    OptSpec {
        long: "--config",
        short: None,
        kind: Kind::Action,
        implemented: true,
    },
    OptSpec {
        long: "--with-bdeps",
        short: None,
        kind: Kind::Value,
        implemented: true,
    },
    OptSpec {
        long: "--with-bdeps-auto",
        short: None,
        kind: Kind::Value,
        implemented: true,
    },
    OptSpec {
        long: "--changed-deps",
        short: None,
        kind: Kind::OptionalValue {
            separate: Accept::Choices(&["y", "n"]),
            inline: Accept::Any,
        },
        implemented: true,
    },
    OptSpec {
        long: "--changed-deps-report",
        short: None,
        kind: Kind::OptionalValue {
            separate: Accept::Choices(&["y", "n"]),
            inline: Accept::Any,
        },
        implemented: true,
    },
    OptSpec {
        long: "--cycle-break",
        short: None,
        kind: Kind::OptionalValue {
            separate: Accept::Choices(&["y", "n"]),
            inline: Accept::Choices(&["True", "y", "n"]),
        },
        implemented: true,
    },
    OptSpec {
        long: "--verbose-conflicts",
        short: None,
        kind: Kind::OptionalValue {
            separate: Accept::Choices(&["y", "n"]),
            inline: Accept::Any,
        },
        implemented: true,
    },
    OptSpec {
        long: "--verbose-slot-rebuilds",
        short: None,
        kind: Kind::OptionalValue {
            separate: Accept::Choices(&["y", "n"]),
            inline: Accept::Any,
        },
        implemented: true,
    },
    OptSpec {
        long: "--ignore-built-slot-operator-deps",
        short: None,
        kind: Kind::OptionalValue {
            separate: Accept::Choices(&["y", "n"]),
            inline: Accept::Any,
        },
        implemented: true,
    },
    OptSpec {
        long: "--selective",
        short: None,
        kind: Kind::OptionalValue {
            separate: Accept::Choices(&["y", "n"]),
            inline: Accept::Any,
        },
        implemented: true,
    },
    OptSpec {
        long: "--changed-slot",
        short: None,
        kind: Kind::OptionalValue {
            separate: Accept::Choices(&["y", "n"]),
            inline: Accept::Any,
        },
        implemented: true,
    },
    OptSpec {
        long: "--newrepo",
        short: None,
        kind: Kind::Flag,
        implemented: true,
    },
    OptSpec {
        long: "--emptytree",
        short: Some('e'),
        kind: Kind::Flag,
        implemented: true,
    },
    OptSpec {
        long: "--buildpkgonly",
        short: Some('B'),
        kind: Kind::Flag,
        implemented: true,
    },
    OptSpec {
        long: "--fetchonly",
        short: Some('f'),
        kind: Kind::Flag,
        implemented: true,
    },
    OptSpec {
        long: "--fetch-all-uri",
        short: Some('F'),
        kind: Kind::Flag,
        implemented: true,
    },
    OptSpec {
        long: "--buildpkg",
        short: Some('b'),
        kind: Kind::OptionalValue {
            separate: Accept::Choices(&["y", "n"]),
            inline: Accept::Any,
        },
        implemented: true,
    },
    OptSpec {
        long: "--quiet-fail",
        short: None,
        kind: Kind::OptionalValue {
            separate: Accept::Choices(&["y", "n"]),
            inline: Accept::Any,
        },
        implemented: true,
    },
    OptSpec {
        long: "--quiet-build",
        short: None,
        kind: Kind::OptionalValue {
            separate: Accept::Choices(&["y", "n"]),
            inline: Accept::Any,
        },
        implemented: true,
    },
    OptSpec {
        long: "--keep-going",
        short: None,
        kind: Kind::OptionalValue {
            separate: Accept::Choices(&["y", "n"]),
            inline: Accept::Choices(&["True", "y", "n"]),
        },
        implemented: true,
    },
    OptSpec {
        long: "--debug",
        short: Some('d'),
        kind: Kind::Flag,
        implemented: true,
    },
    OptSpec {
        long: "--resume",
        short: Some('r'),
        kind: Kind::Flag,
        implemented: true,
    },
    OptSpec {
        long: "--list-sets",
        short: None,
        kind: Kind::Action,
        implemented: true,
    },
    OptSpec {
        long: "--search",
        short: Some('s'),
        kind: Kind::Action,
        implemented: true,
    },
    OptSpec {
        long: "--searchdesc",
        short: Some('S'),
        kind: Kind::Action,
        implemented: true,
    },
    OptSpec {
        long: "--fuzzy-search",
        short: None,
        kind: Kind::OptionalValue {
            separate: Accept::Choices(&["y", "n", "True"]),
            inline: Accept::Any,
        },
        implemented: true,
    },
    OptSpec {
        long: "--regex-search-auto",
        short: None,
        kind: Kind::OptionalValue {
            separate: Accept::Choices(&["y", "n"]),
            inline: Accept::Any,
        },
        implemented: true,
    },
    OptSpec {
        long: "--search-similarity",
        short: None,
        kind: Kind::Value,
        implemented: true,
    },
    OptSpec {
        long: "--check-news",
        short: None,
        kind: Kind::Action,
        implemented: true,
    },
    OptSpec {
        long: "--regen",
        short: None,
        kind: Kind::Action,
        implemented: true,
    },
    OptSpec {
        long: "--metadata",
        short: None,
        kind: Kind::Action,
        implemented: true,
    },
    OptSpec {
        long: "--sync",
        short: None,
        kind: Kind::Action,
        implemented: true,
    },
    OptSpec {
        long: "--clean",
        short: None,
        kind: Kind::Action,
        implemented: true,
    },
    OptSpec {
        long: "--rage-clean",
        short: None,
        kind: Kind::Action,
        implemented: true,
    },
    OptSpec {
        long: "--info",
        short: None,
        kind: Kind::Action,
        implemented: true,
    },
    OptSpec {
        long: "--version",
        short: Some('V'),
        kind: Kind::Action,
        implemented: true,
    },
    OptSpec {
        long: "--status",
        short: None,
        kind: Kind::Action,
        implemented: true,
    },
    OptSpec {
        long: "--skipfirst",
        short: None,
        kind: Kind::Flag,
        implemented: true,
    },
    OptSpec {
        long: "--skip-first",
        short: None,
        kind: Kind::Flag,
        implemented: true,
    },
    OptSpec {
        long: "--jobs",
        short: Some('j'),
        kind: Kind::OptionalValue {
            separate: Accept::IntegerOr(&["y", "n"]),
            inline: Accept::Integer,
        },
        implemented: true,
    },
    OptSpec {
        long: "--load-average",
        short: Some('l'),
        kind: Kind::OptionalValue {
            separate: Accept::Float,
            inline: Accept::Float,
        },
        implemented: true,
    },
    OptSpec {
        long: "--root-deps",
        short: None,
        kind: Kind::OptionalValue {
            separate: Accept::Choices(&["rdeps"]),
            inline: Accept::Any,
        },
        implemented: true,
    },
    OptSpec {
        long: "--with-test-deps",
        short: None,
        kind: Kind::OptionalValue {
            separate: Accept::Choices(&["y", "n"]),
            inline: Accept::Any,
        },
        implemented: true,
    },
    OptSpec {
        long: "--autounmask",
        short: None,
        kind: Kind::OptionalValue {
            separate: Accept::Choices(&["y", "n"]),
            inline: Accept::Any,
        },
        implemented: true,
    },
    OptSpec {
        long: "--autounmask-only",
        short: None,
        kind: Kind::OptionalValue {
            separate: Accept::Choices(&["y", "n", "True"]),
            inline: Accept::Any,
        },
        implemented: true,
    },
    OptSpec {
        long: "--autounmask-continue",
        short: None,
        kind: Kind::OptionalValue {
            separate: Accept::Choices(&["y", "n", "True"]),
            inline: Accept::Any,
        },
        implemented: true,
    },
    OptSpec {
        long: "--autounmask-backtrack",
        short: None,
        kind: Kind::Value,
        implemented: true,
    },
    OptSpec {
        long: "--autounmask-keep-keywords",
        short: None,
        kind: Kind::OptionalValue {
            separate: Accept::Choices(&["y", "n"]),
            inline: Accept::Any,
        },
        implemented: true,
    },
    OptSpec {
        long: "--autounmask-use",
        short: None,
        kind: Kind::Value,
        implemented: true,
    },
    OptSpec {
        long: "--autounmask-license",
        short: None,
        kind: Kind::Value,
        implemented: true,
    },
    OptSpec {
        long: "--autounmask-keep-masks",
        short: None,
        kind: Kind::OptionalValue {
            separate: Accept::Choices(&["y", "n"]),
            inline: Accept::Any,
        },
        implemented: true,
    },
    OptSpec {
        long: "--binpkg-respect-user-patches",
        short: None,
        kind: Kind::OptionalValue {
            separate: Accept::Choices(&["y", "n"]),
            inline: Accept::Choices(&["True", "y", "n"]),
        },
        implemented: true,
    },
    OptSpec {
        long: "--circular-deps-report",
        short: None,
        kind: Kind::OptionalValue {
            separate: Accept::Choices(&["text", "json"]),
            inline: Accept::Choices(&["True", "text", "json"]),
        },
        implemented: true,
    },
    OptSpec {
        long: "--merge-wait-scope",
        short: None,
        kind: Kind::Value,
        implemented: true,
    },
    OptSpec {
        long: "--usepkg",
        short: Some('k'),
        kind: Kind::OptionalValue {
            separate: Accept::Choices(&["y", "n"]),
            inline: Accept::Any,
        },
        implemented: true,
    },
    OptSpec {
        long: "--usepkgonly",
        short: Some('K'),
        kind: Kind::OptionalValue {
            separate: Accept::Choices(&["y", "n"]),
            inline: Accept::Any,
        },
        implemented: true,
    },
    OptSpec {
        long: "--getbinpkg",
        short: Some('g'),
        kind: Kind::OptionalValue {
            separate: Accept::Choices(&["y", "n"]),
            inline: Accept::Any,
        },
        implemented: true,
    },
    OptSpec {
        long: "--getbinpkgonly",
        short: Some('G'),
        kind: Kind::OptionalValue {
            separate: Accept::Choices(&["y", "n"]),
            inline: Accept::Any,
        },
        implemented: true,
    },
    OptSpec {
        long: "--binpkg-respect-use",
        short: None,
        kind: Kind::OptionalValue {
            separate: Accept::Choices(&["y", "n"]),
            inline: Accept::Any,
        },
        implemented: true,
    },
    OptSpec {
        long: "--rebuilt-binaries",
        short: None,
        kind: Kind::OptionalValue {
            separate: Accept::Choices(&["y", "n"]),
            inline: Accept::Any,
        },
        implemented: true,
    },
    OptSpec {
        long: "--rebuilt-binaries-timestamp",
        short: None,
        kind: Kind::Value,
        implemented: true,
    },
    OptSpec {
        long: "--quickpkg-direct",
        short: None,
        kind: Kind::Value,
        implemented: true,
    },
    OptSpec {
        long: "--quickpkg-direct-root",
        short: None,
        kind: Kind::Value,
        implemented: true,
    },
    OptSpec {
        long: "--noconfmem",
        short: None,
        kind: Kind::Flag,
        implemented: true,
    },
    // Recognized by Portage but not accepted here.
    OptSpec {
        long: "--digest",
        short: None,
        kind: Kind::Flag,
        implemented: false,
    },
    OptSpec {
        long: "--nobindeps",
        short: None,
        kind: Kind::Flag,
        implemented: false,
    },
    OptSpec {
        long: "--quiet-repo-display",
        short: None,
        kind: Kind::Flag,
        implemented: false,
    },
    OptSpec {
        long: "--quiet-unmerge-warn",
        short: None,
        kind: Kind::Flag,
        implemented: false,
    },
    OptSpec {
        long: "--cols",
        short: None,
        kind: Kind::Flag,
        implemented: false,
    },
    OptSpec {
        long: "--alert",
        short: Some('A'),
        kind: Kind::Value,
        implemented: false,
    },
    OptSpec {
        long: "--autounmask-unrestricted-atoms",
        short: None,
        kind: Kind::Value,
        implemented: false,
    },
    OptSpec {
        long: "--autounmask-write",
        short: None,
        kind: Kind::Value,
        implemented: false,
    },
    OptSpec {
        long: "--accept-properties",
        short: None,
        kind: Kind::Value,
        implemented: false,
    },
    OptSpec {
        long: "--accept-restrict",
        short: None,
        kind: Kind::Value,
        implemented: false,
    },
    OptSpec {
        long: "--config-root",
        short: None,
        kind: Kind::Value,
        implemented: false,
    },
    OptSpec {
        long: "--fail-clean",
        short: None,
        kind: Kind::Value,
        implemented: false,
    },
    OptSpec {
        long: "--ignore-soname-deps",
        short: None,
        kind: Kind::Value,
        implemented: false,
    },
    OptSpec {
        long: "--jobs-tmpdir-require-free-gb",
        short: None,
        kind: Kind::Value,
        implemented: false,
    },
    OptSpec {
        long: "--reinstall",
        short: None,
        kind: Kind::Value,
        implemented: false,
    },
    OptSpec {
        long: "--prefix",
        short: None,
        kind: Kind::Value,
        implemented: false,
    },
    OptSpec {
        long: "--pkg-format",
        short: None,
        kind: Kind::Value,
        implemented: false,
    },
    OptSpec {
        long: "--root",
        short: None,
        kind: Kind::Value,
        implemented: false,
    },
    OptSpec {
        long: "--search-index",
        short: None,
        kind: Kind::Value,
        implemented: false,
    },
    OptSpec {
        long: "--select",
        short: Some('w'),
        kind: Kind::OptionalValue {
            separate: Accept::Choices(&["y", "n"]),
            inline: Accept::Any,
        },
        implemented: false,
    },
    OptSpec {
        long: "--sync-submodule",
        short: None,
        kind: Kind::Value,
        implemented: false,
    },
    OptSpec {
        long: "--sysroot",
        short: None,
        kind: Kind::Value,
        implemented: false,
    },
    OptSpec {
        long: "--usepkg-exclude-live",
        short: None,
        kind: Kind::Value,
        implemented: false,
    },
    OptSpec {
        long: "--verbose-missing-ebuilds",
        short: None,
        kind: Kind::Value,
        implemented: false,
    },
    OptSpec {
        long: "--moo",
        short: None,
        kind: Kind::Action,
        implemented: false,
    },
];
