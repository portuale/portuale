//! The closed `mrg` allowlist: remote runs only.
//!
//! Every admitted word is a row of the `mrg` OPTIONS table; the set is the
//! owner's decision. Portage has no remote mode; the oracle is
//! `docs/portuale-agent-network.md` and the `mrg.rs` OPTIONS table.

use crate::{InvalidArg, Validated, rule_name, rule_options, validate_argv};

fn argv(words: &[&str]) -> Vec<String> {
    words.iter().map(|word| (*word).to_owned()).collect()
}

fn accepts(words: &[&str]) -> Validated {
    validate_argv("mrg", &argv(words), &[]).unwrap_or_else(|error| panic!("{words:?}: {error:?}"))
}

fn refuses(words: &[&str], user_extra: &[usize]) -> InvalidArg {
    validate_argv("mrg", &argv(words), user_extra)
        .expect_err(&format!("{words:?} should have been refused"))
}

/// A complete remote run: every required word plus one value per kind.
const GOOD: &[&str] = &[
    "--getbinpkgonly",
    "--remote-hostname",
    "localtest",
    "--remote-user",
    "tester",
    "--remote-port",
    "2222",
    "--remote-key-file",
    "/run/client.key",
    "--remote-timeout",
    "10",
    "--remote-ssh-args=-o StrictHostKeyChecking=no",
    "--remote-strict-host-key-checking",
    "accept-new",
    "--remote-max-clock-skew",
    "900",
    "--remote-root",
    "/",
    "--remote-workdir",
    "/var/tmp/portage-remote",
    "--remote-transport",
    "local",
    "--remote-binpkg",
    "/tmp/bin.pkg.tbz2",
    "--remote-config-protect",
    "/etc",
    "--remote-config-protect-mask",
    "/etc/env.d",
    "--remote-etc-portage",
    "server:/etc/portage",
    "--remote-vdb",
    "client:/var/db/pkg",
    "--remote-edb",
    "server:/var/cache/edb",
    "--remote-ledger-dir",
    "/var/cache/remote-ledger",
    "--remote-require-ledger-match",
    "--remote-portuale-binary",
    "/opt/portuale",
    "--remote-portuale-dir",
    "/opt/bin",
];

/// Every long the class admits, in OPTIONS-table order.
const PINNED: [&str; 32] = [
    "--getbinpkgonly",
    "--pretend",
    "--keep-going",
    "--update",
    "--deep",
    "--newuse",
    "--oneshot",
    "--unmerge",
    "--depclean",
    "--remote-hostname",
    "--remote-user",
    "--remote-port",
    "--remote-key-file",
    "--remote-timeout",
    "--remote-ssh-args",
    "--remote-strict-host-key-checking",
    "--remote-max-clock-skew",
    "--remote-root",
    "--remote-workdir",
    "--remote-transport",
    "--remote-binpkg",
    "--remote-config-protect",
    "--remote-config-protect-mask",
    "--remote-etc-portage",
    "--remote-vdb",
    "--remote-edb",
    "--remote-ledger-dir",
    "--remote-require-ledger-match",
    "--remote-portuale-binary",
    "--remote-portuale-dir",
    "--remote-list-installed",
    "--remote-list-ledger",
];

/// One good value per value-taking long; `None` for the two flags.
fn mrg_value(long: &str) -> Option<&'static str> {
    match long {
        "--getbinpkgonly" | "--pretend" | "--keep-going" | "--remote-require-ledger-match" => None,
        "--update" | "--deep" | "--newuse" | "--oneshot" | "--unmerge" | "--depclean" => None,
        "--remote-hostname" => Some("localtest"),
        "--remote-user" => Some("tester"),
        "--remote-port" => Some("2222"),
        "--remote-key-file" => Some("/run/client.key"),
        "--remote-timeout" => Some("10"),
        "--remote-ssh-args" => Some("-o StrictHostKeyChecking=no"),
        "--remote-strict-host-key-checking" => Some("accept-new"),
        "--remote-max-clock-skew" => Some("900"),
        "--remote-root" => Some("/"),
        "--remote-workdir" => Some("/var/tmp/portage-remote"),
        "--remote-transport" => Some("local"),
        "--remote-binpkg" => Some("/tmp/bin.pkg.tbz2"),
        "--remote-config-protect" => Some("/etc"),
        "--remote-config-protect-mask" => Some("/etc/env.d"),
        "--remote-etc-portage" => Some("server:/etc/portage"),
        "--remote-vdb" => Some("client:/var/db/pkg"),
        "--remote-edb" => Some("server:/var/cache/edb"),
        "--remote-ledger-dir" => Some("/var/cache/remote-ledger"),
        "--remote-portuale-binary" => Some("/opt/portuale"),
        "--remote-portuale-dir" => Some("/opt/bin"),
        "--remote-list-installed" | "--remote-list-ledger" => None,
        _ => panic!("no good value for {long}"),
    }
}

/// A host name with shell syntax is refused at its value word.
///
/// Portage has no remote mode; the oracle is `docs/portuale-agent-network.md`
/// and the `mrg.rs` OPTIONS table.
#[test]
fn mrg_refuses_a_hostname_with_shell_syntax() {
    for hostname in ["bad host", "bad;host"] {
        let words = ["--getbinpkgonly", "--remote-hostname", hostname];
        assert_eq!(
            refuses(&words, &[]),
            InvalidArg {
                index: 2,
                token: hostname.to_owned(),
                reason: "not allowed for this job".to_owned(),
            },
            "{hostname:?}"
        );
    }
}

/// A port outside 1-65535 is refused at its value word.
///
/// Portage has no remote mode; the oracle is `docs/portuale-agent-network.md`
/// and the `mrg.rs` OPTIONS table.
#[test]
fn mrg_refuses_a_port_outside_1_to_65535() {
    for port in ["0", "65536"] {
        let words = [
            "--getbinpkgonly",
            "--remote-hostname",
            "localtest",
            "--remote-port",
            port,
        ];
        assert_eq!(
            refuses(&words, &[]),
            InvalidArg {
                index: 4,
                token: port.to_owned(),
                reason: "not allowed for this job".to_owned(),
            },
            "{port:?}"
        );
    }
}

/// A relative key file is refused at its value word.
///
/// Portage has no remote mode; the oracle is `docs/portuale-agent-network.md`
/// and the `mrg.rs` OPTIONS table.
#[test]
fn mrg_refuses_a_relative_key_file() {
    let words = [
        "--getbinpkgonly",
        "--remote-hostname",
        "localtest",
        "--remote-key-file",
        "relative/key",
    ];
    assert_eq!(
        refuses(&words, &[]),
        InvalidArg {
            index: 4,
            token: "relative/key".to_owned(),
            reason: "not allowed for this job".to_owned(),
        }
    );
}

/// A placement outside `server:`/`client:` is refused, and the edb takes
/// `server:` only.
///
/// Portage has no remote mode; the oracle is `docs/portuale-agent-network.md`
/// and the `mrg.rs` OPTIONS table.
#[test]
fn mrg_refuses_a_placement_outside_server_or_client() {
    let words = [
        "--getbinpkgonly",
        "--remote-hostname",
        "localtest",
        "--remote-etc-portage=elsewhere:/x",
    ];
    assert_eq!(
        refuses(&words, &[]),
        InvalidArg {
            index: 3,
            token: "--remote-etc-portage=elsewhere:/x".to_owned(),
            reason: "not allowed for this job".to_owned(),
        }
    );
    let words = [
        "--getbinpkgonly",
        "--remote-hostname",
        "localtest",
        "--remote-edb",
        "client:/x",
    ];
    assert_eq!(
        refuses(&words, &[]),
        InvalidArg {
            index: 4,
            token: "client:/x".to_owned(),
            reason: "not allowed for this job".to_owned(),
        }
    );
}

/// Without `--remote-hostname` the job is accepted and installs on the
/// agent's own machine.
///
/// Portage has no remote mode; the oracle is `docs/portuale-agent-network.md`.
#[test]
fn mrg_accepts_a_binary_only_job_for_the_server_itself() {
    let validated = accepts(&["--getbinpkgonly", "sys-apps/portage"]);
    assert_eq!(validated.positionals, ["sys-apps/portage"]);
}

/// A complete remote run is accepted, and a resolve run keeps its atom.
///
/// Portage has no remote mode; the oracle is `docs/portuale-agent-network.md`
/// and the `mrg.rs` OPTIONS table.
#[test]
fn mrg_accepts_a_complete_remote_run() {
    let validated = accepts(GOOD);
    assert!(validated.positionals.is_empty(), "{validated:?}");
    assert!(!validated.options.is_empty(), "{validated:?}");
    for option in &validated.options {
        assert!(
            PINNED.contains(&option.long.as_str()),
            "{} is not in the pinned set",
            option.long
        );
    }
    let resolved = accepts(&[
        "--getbinpkgonly",
        "--remote-hostname",
        "h",
        "sys-apps/portage",
    ]);
    assert_eq!(resolved.positionals, ["sys-apps/portage"]);
}

/// A run without `--getbinpkgonly` is refused with a message that says so.
///
/// Portage has no remote mode; the oracle is `docs/portuale-agent-network.md`
/// and the `mrg.rs` OPTIONS table.
#[test]
fn mrg_refuses_a_run_without_getbinpkgonly() {
    assert_eq!(
        refuses(&GOOD[1..], &[]),
        InvalidArg {
            index: 0,
            token: GOOD[1].to_owned(),
            reason: "needs --getbinpkgonly".to_owned(),
        }
    );
}

/// An unknown option is refused, as is an mrg-only option the class does
/// not admit.
///
/// Portage has no remote mode; the oracle is `docs/portuale-agent-network.md`
/// and the `mrg.rs` OPTIONS table.
#[test]
fn mrg_refuses_an_unknown_option() {
    let words = [
        "--getbinpkgonly",
        "--remote-hostname",
        "localtest",
        "--remote-nonsense",
    ];
    assert_eq!(
        refuses(&words, &[]),
        InvalidArg {
            index: 3,
            token: "--remote-nonsense".to_owned(),
            reason: "not allowed for this job".to_owned(),
        }
    );
    let words = [
        "--getbinpkgonly",
        "--remote-hostname",
        "localtest",
        "--vdb-backend",
        "sqlite",
    ];
    assert_eq!(
        refuses(&words, &[]),
        InvalidArg {
            index: 3,
            token: "--vdb-backend".to_owned(),
            reason: "not allowed for this job".to_owned(),
        }
    );
}

/// A path stays a path and never becomes an atom.
///
/// Portage has no remote mode; the oracle is `docs/portuale-agent-network.md`
/// and the `mrg.rs` OPTIONS table.
#[test]
fn mrg_refuses_a_path_positional() {
    for word in ["/x", "./x", "x.ebuild"] {
        let words = ["--getbinpkgonly", "--remote-hostname", "localtest", word];
        assert_eq!(
            refuses(&words, &[]),
            InvalidArg {
                index: 3,
                token: word.to_owned(),
                reason: "path argument not allowed".to_owned(),
            },
            "{word}"
        );
    }
}

/// A user-typed word that changes the command is refused; a typed display
/// word rides along.
///
/// Portage has no remote mode; the oracle is `docs/portuale-agent-network.md`
/// and the `mrg.rs` OPTIONS table.
#[test]
fn mrg_refuses_a_user_typed_word_that_changes_the_command() {
    let cases: &[(&[&str], usize)] = &[
        (&["--getbinpkgonly", "--remote-hostname", "localtest"], 1),
        (
            &[
                "--getbinpkgonly",
                "--remote-hostname",
                "localtest",
                "--remote-transport",
                "local",
            ],
            3,
        ),
        (
            &[
                "--getbinpkgonly",
                "--remote-hostname",
                "localtest",
                "--remote-binpkg",
                "/tmp/x.tbz2",
            ],
            3,
        ),
        (
            &[
                "--getbinpkgonly",
                "--remote-hostname",
                "localtest",
                "--vdb-backend",
                "sqlite",
            ],
            3,
        ),
        (
            &[
                "--getbinpkgonly",
                "--remote-hostname",
                "localtest",
                "--vdb-path",
                "/tmp/vdb",
            ],
            3,
        ),
        (
            &[
                "--getbinpkgonly",
                "--remote-hostname",
                "localtest",
                "--future-options",
                "name=value",
            ],
            3,
        ),
    ];
    for (words, typed) in cases {
        assert_eq!(
            refuses(words, &[*typed]),
            InvalidArg {
                index: *typed,
                token: words[*typed].to_owned(),
                reason: "changes the command".to_owned(),
            },
            "{words:?}"
        );
    }
    let words = [
        "--getbinpkgonly",
        "--remote-hostname",
        "localtest",
        "--remote-user",
        "tester",
    ];
    let typed = validate_argv("mrg", &argv(&words), &[3, 4])
        .unwrap_or_else(|error| panic!("{words:?}: {error:?}"));
    assert_eq!(typed, accepts(&words));
}

/// The admitted set is exactly the pinned longs, so widening it breaks
/// this test.
///
/// Portage has no remote mode; the oracle is `docs/portuale-agent-network.md`
/// and the `mrg.rs` OPTIONS table.
#[test]
fn mrg_options_are_the_pinned_set() {
    assert_eq!(rule_options("mrg").as_slice(), &PINNED[..]);
    for long in PINNED {
        let mut words = vec!["--getbinpkgonly", "--remote-hostname", "localtest"];
        if long == "--unmerge" {
            words.push("sys-apps/portage");
        }
        if !["--getbinpkgonly", "--remote-hostname"].contains(&long) {
            words.push(long);
            if let Some(value) = mrg_value(long) {
                words.push(value);
            }
        }
        accepts(&words);
    }
    for word in ["--remote-keep-workdir", "--remote-jobs"] {
        let words = ["--getbinpkgonly", "--remote-hostname", "h", word];
        assert_eq!(
            refuses(&words, &[]),
            InvalidArg {
                index: 3,
                token: word.to_owned(),
                reason: "not allowed for this job".to_owned(),
            },
            "{word}"
        );
    }
}

/// Remote options without a host name are refused with a message that
/// names it.
///
/// Portage has no remote mode; the oracle is `docs/portuale-agent-network.md`
/// and the `mrg.rs` OPTIONS table.
#[test]
fn mrg_refuses_remote_options_without_a_hostname() {
    assert_eq!(
        refuses(&["--getbinpkgonly", "--remote-port", "22"], &[]),
        InvalidArg {
            index: 0,
            token: "--getbinpkgonly".to_owned(),
            reason: "needs --remote-hostname".to_owned(),
        }
    );
}

/// A `Choice` value outside the closed set is refused at its value word.
///
/// Portage has no remote mode; the oracle is `docs/portuale-agent-network.md`
/// and the `mrg.rs` OPTIONS table.
#[test]
fn mrg_refuses_a_choice_outside_the_closed_set() {
    for (long, bogus) in [
        ("--remote-transport", "bogus"),
        ("--remote-strict-host-key-checking", "bogus"),
    ] {
        let words = [
            "--getbinpkgonly",
            "--remote-hostname",
            "localtest",
            long,
            bogus,
        ];
        assert_eq!(
            refuses(&words, &[]),
            InvalidArg {
                index: 4,
                token: bogus.to_owned(),
                reason: "not allowed for this job".to_owned(),
            },
            "{long} {bogus}"
        );
    }
}

/// A `Uint` value that is not a number is refused at its value word.
///
/// Portage has no remote mode; the oracle is `docs/portuale-agent-network.md`
/// and the `mrg.rs` OPTIONS table.
#[test]
fn mrg_refuses_a_non_numeric_uint() {
    for long in ["--remote-timeout", "--remote-max-clock-skew"] {
        let words = [
            "--getbinpkgonly",
            "--remote-hostname",
            "localtest",
            long,
            "x",
        ];
        assert_eq!(
            refuses(&words, &[]),
            InvalidArg {
                index: 4,
                token: "x".to_owned(),
                reason: "not allowed for this job".to_owned(),
            },
            "{long}"
        );
    }
}

/// A relative path for an `AbsPath` option is refused at its value word.
///
/// Portage has no remote mode; the oracle is `docs/portuale-agent-network.md`
/// and the `mrg.rs` OPTIONS table.
#[test]
fn mrg_refuses_a_relative_path_for_an_abs_path_option() {
    for long in [
        "--remote-portuale-binary",
        "--remote-portuale-dir",
        "--remote-workdir",
    ] {
        let words = [
            "--getbinpkgonly",
            "--remote-hostname",
            "localtest",
            long,
            "relative/path",
        ];
        assert_eq!(
            refuses(&words, &[]),
            InvalidArg {
                index: 4,
                token: "relative/path".to_owned(),
                reason: "not allowed for this job".to_owned(),
            },
            "{long}"
        );
    }
}

/// A `--remote-vdb` placement outside `server:`/`client:` is refused.
///
/// Portage has no remote mode; the oracle is `docs/portuale-agent-network.md`
/// and the `mrg.rs` OPTIONS table.
#[test]
fn mrg_refuses_a_vdb_placement_outside_server_or_client() {
    let words = [
        "--getbinpkgonly",
        "--remote-hostname",
        "localtest",
        "--remote-vdb=elsewhere:/x",
    ];
    assert_eq!(
        refuses(&words, &[]),
        InvalidArg {
            index: 3,
            token: "--remote-vdb=elsewhere:/x".to_owned(),
            reason: "not allowed for this job".to_owned(),
        }
    );
}

/// An option left without its value is refused with `missing value`.
///
/// Portage has no remote mode; the oracle is `docs/portuale-agent-network.md`
/// and the `mrg.rs` OPTIONS table.
#[test]
fn mrg_refuses_an_option_without_its_value() {
    let words = [
        "--getbinpkgonly",
        "--remote-hostname",
        "localtest",
        "--remote-port",
    ];
    assert_eq!(
        refuses(&words, &[]),
        InvalidArg {
            index: 3,
            token: "--remote-port".to_owned(),
            reason: "missing value".to_owned(),
        }
    );
}

/// A host name starting with `-` is refused: ssh would read it as an option.
///
/// Portage has no remote mode; the oracle is `docs/portuale-agent-network.md`
/// and the `mrg.rs` OPTIONS table.
#[test]
fn mrg_refuses_a_hostname_with_a_leading_dash() {
    let words = [
        "--getbinpkgonly",
        "--remote-hostname",
        "-oProxyCommand=curl",
    ];
    assert_eq!(
        refuses(&words, &[]),
        InvalidArg {
            index: 2,
            token: "-oProxyCommand=curl".to_owned(),
            reason: "not allowed for this job".to_owned(),
        }
    );
    let words = ["--getbinpkgonly", "--remote-hostname=-oProxyCommand=curl"];
    assert_eq!(
        refuses(&words, &[]),
        InvalidArg {
            index: 1,
            token: "--remote-hostname=-oProxyCommand=curl".to_owned(),
            reason: "not allowed for this job".to_owned(),
        }
    );
}

/// `--remote-list-installed` with `--remote-hostname` and no
/// `--getbinpkgonly` is accepted: the listing reads, it installs nothing.
///
/// Portage has no remote mode; the oracle is `docs/portuale-agent-network.md`
/// and the `mrg.rs` OPTIONS table.
#[test]
fn mrg_accepts_remote_list_installed_without_getbinpkgonly() {
    let validated = accepts(&["--remote-hostname", "localtest", "--remote-list-installed"]);
    assert!(validated.positionals.is_empty(), "{validated:?}");
    assert!(
        validated
            .options
            .iter()
            .any(|option| option.long == "--remote-list-installed"),
        "{validated:?}"
    );
}

/// `--remote-list-installed` without `--remote-hostname` is refused with a
/// message that names it.
///
/// Portage has no remote mode; the oracle is `docs/portuale-agent-network.md`
/// and the `mrg.rs` OPTIONS table.
#[test]
fn mrg_refuses_remote_list_installed_without_a_hostname() {
    assert_eq!(
        refuses(&["--remote-list-installed"], &[]),
        InvalidArg {
            index: 0,
            token: "--remote-list-installed".to_owned(),
            reason: "needs --remote-hostname".to_owned(),
        }
    );
}

/// The listing takes no atoms: the positional is refused with a message
/// naming the combination.
///
/// Portage has no remote mode; the oracle is `docs/portuale-agent-network.md`
/// and the `mrg.rs` OPTIONS table.
#[test]
fn mrg_refuses_remote_list_installed_with_an_atom() {
    let words = [
        "--remote-hostname",
        "localtest",
        "--remote-list-installed",
        "sys-apps/portage",
    ];
    assert_eq!(
        refuses(&words, &[]),
        InvalidArg {
            index: 3,
            token: "sys-apps/portage".to_owned(),
            reason: "--remote-list-installed cannot be combined with target atoms".to_owned(),
        }
    );
}

/// The listing takes no `--remote-binpkg`: refused with a message naming
/// the combination.
///
/// Portage has no remote mode; the oracle is `docs/portuale-agent-network.md`
/// and the `mrg.rs` OPTIONS table.
#[test]
fn mrg_refuses_remote_list_installed_with_remote_binpkg() {
    let words = [
        "--remote-hostname",
        "localtest",
        "--remote-list-installed",
        "--remote-binpkg",
        "/tmp/x.tbz2",
    ];
    assert_eq!(
        refuses(&words, &[]),
        InvalidArg {
            index: 3,
            token: "--remote-binpkg".to_owned(),
            reason: "--remote-list-installed cannot be combined with --remote-binpkg".to_owned(),
        }
    );
}

/// The listing takes no action: refused with a message naming the
/// combination.
///
/// Portage has no remote mode; the oracle is `docs/portuale-agent-network.md`
/// and the `mrg.rs` OPTIONS table.
#[test]
fn mrg_refuses_remote_list_installed_with_an_action() {
    let words = [
        "--remote-hostname",
        "localtest",
        "--remote-list-installed",
        "--status",
    ];
    assert_eq!(
        refuses(&words, &[]),
        InvalidArg {
            index: 3,
            token: "--status".to_owned(),
            reason: "--remote-list-installed cannot be combined with --status (remote runs install, not actions)".to_owned(),
        }
    );
}

/// A value that merely spells `--remote-list-installed` is not the listing
/// flag: the run still needs `--getbinpkgonly`.
#[test]
fn mrg_listing_flag_inside_an_option_value_is_not_the_listing() {
    let error = refuses(
        &[
            "--remote-hostname",
            "localtest",
            "--remote-ssh-args",
            "--remote-list-installed",
        ],
        &[],
    );
    assert_eq!(error.reason, "needs --getbinpkgonly");
}

/// `--remote-list-ledger` is admitted alone, and only with a host.
#[test]
fn mrg_accepts_remote_list_ledger_and_needs_a_hostname() {
    let validated = accepts(&["--remote-hostname", "localtest", "--remote-list-ledger"]);
    assert!(validated.positionals.is_empty(), "{validated:?}");
    let refused = refuses(&["--remote-list-ledger"], &[]);
    assert_eq!(refused.reason, "needs --remote-hostname");
    let refused = refuses(
        &[
            "--remote-hostname",
            "h",
            "--remote-ssh-args",
            "--remote-list-ledger",
        ],
        &[],
    );
    assert_eq!(refused.reason, "needs --getbinpkgonly");
}

/// Atoms, actions, the other listing, `--remote-binpkg` and the update
/// options are refused with the ledger listing, in either order.
#[test]
fn mrg_refuses_remote_list_ledger_combined() {
    let base = ["--remote-hostname", "h"];
    for extra in [
        &["dev-libs/a"][..],
        &["--status"],
        &["--remote-binpkg", "/x.tbz2"],
        &["--remote-list-installed"],
        &["--update"],
        &["--deep"],
        &["--newuse"],
        &["--oneshot"],
        &["-uDN"],
        &["--unmerge"],
        &["--depclean"],
        &["--pretend"],
    ] {
        for first in [true, false] {
            let mut words = base.to_vec();
            if first {
                words.push("--remote-list-ledger");
                words.extend(extra);
            } else {
                words.extend(extra);
                words.push("--remote-list-ledger");
            }
            refuses(&words, &[]);
        }
    }
    let refused = refuses(
        &[
            "--remote-hostname",
            "h",
            "--remote-list-ledger",
            "dev-libs/a",
        ],
        &[],
    );
    assert_eq!(
        refused.reason,
        "--remote-list-ledger cannot be combined with target atoms"
    );
}

/// A user-typed listing word changes the command.
#[test]
fn mrg_refuses_a_typed_remote_list_ledger() {
    let refused = refuses(&["--remote-hostname", "h", "--remote-list-ledger"], &[2]);
    assert_eq!(refused.reason, "changes the command");
}

/// A remote preview is admitted, with `--pretend` before or after the host.
///
/// Portage has no remote mode; the oracle is `docs/portuale-agent-network.md`
/// and the `mrg.rs` OPTIONS table.
#[test]
fn mrg_accepts_a_remote_preview() {
    for words in [
        [
            "--pretend",
            "--getbinpkgonly",
            "--remote-hostname",
            "h",
            "sys-apps/portage",
        ],
        [
            "--getbinpkgonly",
            "--remote-hostname",
            "h",
            "--pretend",
            "sys-apps/portage",
        ],
    ] {
        assert_eq!(accepts(&words).positionals, ["sys-apps/portage"]);
    }
    // A preview is a remote run: it needs a host.
    let refused = refuses(&["--getbinpkgonly", "--pretend", "sys-apps/portage"], &[]);
    assert_eq!(refused.reason, "needs --remote-hostname");
    let refused = refuses(
        &["--getbinpkgonly", "--remote-hostname", "h", "--pretend=y"],
        &[],
    );
    assert_eq!(refused.reason, "not allowed for this job");
}

/// Neither the listing nor the single-file run has a preview.
///
/// Portage has no remote mode; the oracle is `docs/portuale-agent-network.md`
/// and the `mrg.rs` OPTIONS table.
#[test]
fn mrg_refuses_pretend_with_the_listing_and_with_a_binpkg_file() {
    for (other, extra) in [
        ("--remote-list-installed", None),
        ("--remote-list-ledger", None),
        ("--remote-binpkg", Some("/tmp/x.tbz2")),
    ] {
        for pretend_first in [true, false] {
            let mut words = vec!["--getbinpkgonly", "--remote-hostname", "h"];
            let mut tail = vec![other];
            tail.extend(extra);
            if pretend_first {
                words.push("--pretend");
                words.extend(&tail);
            } else {
                words.extend(&tail);
                words.push("--pretend");
            }
            let refused = refuses(&words, &[]);
            let index = words.iter().position(|word| *word == "--pretend").unwrap();
            assert_eq!(refused.index, index, "{words:?}");
            assert_eq!(
                refused.reason,
                format!("--pretend cannot be combined with {other}"),
                "{words:?}"
            );
        }
    }
}

/// The update options of a `@world` run, long, short and bundled.
#[test]
fn mrg_accepts_the_update_options_in_every_spelling() {
    for options in [
        &["--update", "--deep", "--newuse"][..],
        &["-u", "-D", "-N"],
        &["-uDN"],
        &["--deep=2"],
        &["--deep", "2"],
        &["-D", "2"],
    ] {
        let mut words = vec!["--getbinpkgonly", "--remote-hostname", "h"];
        words.extend(options);
        words.push("@world");
        assert_eq!(accepts(&words).positionals, ["@world"], "{words:?}");
    }
}

/// A one-shot install is asked for in any spelling, alone or bundled, and
/// never with a removal.
#[test]
fn mrg_admits_oneshot() {
    for options in [
        &["--oneshot"][..],
        &["-1"],
        &["-1uDN"],
        &["--oneshot", "--keep-going"],
    ] {
        let mut words = vec!["--getbinpkgonly", "--remote-hostname", "h"];
        words.extend(options);
        words.push("dev-libs/a");
        let validated = accepts(&words);
        assert!(
            validated.options.iter().any(|o| o.long == "--oneshot"),
            "{words:?}"
        );
    }
    for action in ["--unmerge", "--depclean"] {
        for flag in ["--oneshot", "-1"] {
            refuses(&[action, "--remote-hostname", "h", flag, "dev-libs/a"], &[]);
        }
    }
    let words = ["--getbinpkgonly", "--oneshot=y", "dev-libs/a"];
    assert_eq!(refuses(&words, &[]).index, 1);
}

/// A short word stays refused unless every letter in it is an update option.
#[test]
fn mrg_refuses_every_other_short_word() {
    for word in [
        "-p",
        "-uDNp",
        "-C",
        "-uC",
        "-g",
        "-G",
        "-r",
        "--deep=x",
        "--update=y",
    ] {
        let words = ["--getbinpkgonly", "--remote-hostname", "h", word, "@world"];
        let refused = refuses(&words, &[]);
        assert_eq!(refused.index, 3, "{word}");
        assert_eq!(refused.reason, "not allowed for this job", "{word}");
    }
    let refused = refuses(&["--getbinpkgonly", "-uDN", "@world"], &[]);
    assert_eq!(refused.reason, "needs --remote-hostname");
}

/// A remote unmerge needs no `--getbinpkgonly`, and always a host.
#[test]
fn mrg_accepts_a_remote_unmerge_with_atoms() {
    for words in [
        &["--unmerge", "--remote-hostname", "h", "dev-libs/a"][..],
        &[
            "--pretend",
            "--remote-hostname=h",
            "--unmerge",
            "=dev-libs/a-1",
            "dev-libs/b",
        ],
    ] {
        assert!(!accepts(words).positionals.is_empty(), "{words:?}");
    }
}

/// An agent job never unmerges on the server: without a host every unmerge
/// is refused, also when the host is only the value of another option.
#[test]
fn mrg_never_unmerges_without_a_hostname() {
    for words in [
        &["--unmerge", "dev-libs/a"][..],
        &["--getbinpkgonly", "--unmerge", "dev-libs/a"],
        &["--unmerge", "--pretend", "dev-libs/a"],
        &[
            "--unmerge",
            "--remote-ssh-args",
            "--remote-hostname=h",
            "dev-libs/a",
        ],
        &["--unmerge"],
    ] {
        assert_eq!(
            refuses(words, &[]).reason,
            "needs --remote-hostname",
            "{words:?}"
        );
    }
    for word in ["--remote-hostname=", "--remote-hostname"] {
        refuses(&["--unmerge", "dev-libs/a", word], &[]);
    }
}

/// Unmerge takes atoms only, and no option of another run shape.
#[test]
fn mrg_refuses_a_widened_unmerge() {
    let base = ["--unmerge", "--remote-hostname", "h"];
    let refused_after = |extra: &[&str]| {
        let mut words = base.to_vec();
        words.extend(extra);
        refuses(&words, &[])
    };
    assert_eq!(refused_after(&[]).reason, "needs a package atom");
    for set in ["@world", "@system"] {
        assert_eq!(
            refused_after(&[set]).reason,
            "not a valid atom for this job"
        );
    }
    for extra in [
        &["--update"][..],
        &["--keep-going"],
        &["-uDN"],
        &["--remote-binpkg", "/x.gpkg.tar"],
        &["--remote-list-installed"],
        &["--remote-list-ledger"],
        &["--remote-vdb", "server:/x"],
        &["--depclean"],
        &["--prune"],
        &["--fetchonly"],
        &["--rage-clean"],
        &["--deselect"],
        &["-C"],
    ] {
        let mut words = extra.to_vec();
        words.push("dev-libs/a");
        refused_after(&words);
    }
    let words = ["--unmerge", "--remote-hostname", "h", "dev-libs/a"];
    assert_eq!(refuses(&words, &[0]).reason, "changes the command");
}

/// A remote depclean runs with or without atoms, and only for a client.
#[test]
fn mrg_accepts_depclean_only_with_a_hostname() {
    for words in [
        &["--depclean", "--remote-hostname", "h"][..],
        &["--depclean", "--pretend", "--remote-hostname", "h"],
        &["--remote-hostname=h", "--depclean", "dev-libs/a"],
    ] {
        accepts(words);
    }
    for words in [
        &["--depclean"][..],
        &["--depclean", "--pretend"],
        &["--getbinpkgonly", "--depclean", "dev-libs/a"],
        &["--depclean", "--remote-ssh-args", "--remote-hostname=h"],
    ] {
        assert_eq!(
            refuses(words, &[]).reason,
            "needs --remote-hostname",
            "{words:?}"
        );
    }
    for extra in [
        &["@world"][..],
        &["--unmerge"],
        &["--prune"],
        &["--update"],
        &["-uDN"],
        &["--keep-going"],
        &["--exclude", "dev-libs/a"],
        &["--with-bdeps", "n"],
        &["--remote-binpkg", "/x.gpkg.tar"],
        &["--remote-vdb", "server:/x"],
    ] {
        let mut words = vec!["--depclean", "--remote-hostname", "h"];
        words.extend(extra);
        refuses(&words, &[]);
    }
    let words = ["--depclean", "--remote-hostname", "h"];
    assert_eq!(refuses(&words, &[0]).reason, "changes the command");
}

/// Remote removals belong to the emerge removal rules in an allowlist file.
#[test]
fn mrg_removals_use_the_emerge_removal_rule_names() {
    let unmerge = accepts(&["--unmerge", "--remote-hostname", "h", "dev-libs/a"]);
    assert_eq!(rule_name(unmerge.class), "emerge unmerge");
    let depclean = accepts(&["--depclean", "--remote-hostname", "h"]);
    assert_eq!(rule_name(depclean.class), "emerge depclean");
    assert_eq!(
        rule_name(accepts(&["--getbinpkgonly", "--remote-hostname", "h"]).class),
        "mrg"
    );
}
