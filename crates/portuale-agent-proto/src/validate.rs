//! The closed allowlist on top of the shared `emerge` parser.
//!
//! The class comes from the agent's own action options; every other word is
//! checked against that class's closed set of accepted options and its
//! positional kind. The lists are the owner's 2026-12-04 decision, written in
//! ponte's `docs/architecture.md` §2.1. Portage's `_emerge/main.py` is cited
//! only for the shape of an option.

use portage_dep::parse_atom;
use portage_emerge_args::{Kind, Token, lookup_long, lookup_short, parse_recognized};

use crate::InvalidArg;

mod write_applets;

/// The command a `run` request asks the agent to perform.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum JobClass {
    /// An ordinary merge or update.
    Update,
    /// Removing atoms.
    Unmerge,
    /// Removing packages that nothing needs.
    Depclean,
    /// Syncing a repository.
    Sync,
    /// Adding atoms to the world set.
    Select,
    /// Removing atoms from the world set.
    Deselect,
    /// A remote run through `mrg`.
    Mrg,
    /// A sestante applet.
    Sestante(&'static str),
}

/// A request that passed the allowlist.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Validated {
    /// The class the request belongs to.
    pub class: JobClass,
    /// The positional words, in order.
    pub positionals: Vec<String>,
    /// Every option word the request used, in the order it appeared.
    pub options: Vec<ValidatedOption>,
}

/// One option word a request used, as the validator read it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ValidatedOption {
    /// The shared table's long spelling for the option.
    pub long: String,
    /// The option word's index in the words after the program.
    pub index: usize,
}

/// Accepted long option names per emerge class.
///
/// Every short form and every spelling of the same option is accepted through
/// the shared table; a name here only needs to be a row of that table.
pub static ALLOWED: &[(JobClass, &[&str])] = &[
    (
        JobClass::Update,
        &[
            "--pretend",
            "--verbose",
            "--quiet",
            "--update",
            "--deep",
            "--newuse",
            "--changed-use",
            "--changed-deps",
            "--with-bdeps",
            "--complete-graph",
            "--oneshot",
            "--noreplace",
            "--emptytree",
            "--onlydeps",
            "--usepkg",
            "--usepkgonly",
            "--getbinpkg",
            "--getbinpkgonly",
            "--buildpkg",
            "--buildpkgonly",
            "--binpkg-respect-use",
            "--keep-going",
            "--jobs",
            "--load-average",
            "--backtrack",
            "--exclude",
            "--tree",
            "--columns",
            "--nospinner",
            "--quiet-build",
            "--fetchonly",
            "--fetch-all-uri",
            "--autounmask",
        ],
    ),
    (
        JobClass::Unmerge,
        &["--pretend", "--verbose", "--quiet", "--nospinner"],
    ),
    (
        JobClass::Depclean,
        &[
            "--pretend",
            "--verbose",
            "--quiet",
            "--nospinner",
            "--exclude",
            "--with-bdeps",
        ],
    ),
    (JobClass::Sync, &["--quiet", "--verbose"]),
    (JobClass::Select, &["--pretend", "--verbose", "--quiet"]),
    (JobClass::Deselect, &["--pretend", "--verbose", "--quiet"]),
];

/// The forms ponte copies into a job, and the agreement test's input.
pub const ALLOWLIST_EXAMPLES: &[(&str, &[&str])] = &[
    ("emerge", &["-p", "-v", "sys-apps/portage"]),
    ("emerge", &["-puDN", "@world"]),
    ("emerge", &["--update", "--deep", "@world"]),
    ("emerge", &["-uDN", "--complete-graph", "@world"]),
    ("emerge", &["--getbinpkg", "sys-apps/portage"]),
    ("emerge", &["-g", "sys-apps/portage"]),
    ("emerge", &["--getbinpkg=y", "sys-apps/portage"]),
    ("emerge", &["--getbinpkgonly", "sys-apps/portage"]),
    ("emerge", &["-G", "sys-apps/portage"]),
    ("emerge", &["-C", "sys-apps/portage"]),
    ("emerge", &["--depclean", "sys-apps/portage"]),
    ("emerge", &["--sync", "gentoo"]),
    ("emerge", &["--deselect", "sys-apps/portage"]),
    ("revdep-rebuild", &["-p"]),
    ("qcheck", &["-q", "sys-apps/portage"]),
    ("dispatch-conf", &["--auto"]),
    ("etc-update", &["-p"]),
    ("euse", &["-E", "-p", "dev-lang/python", "sqlite"]),
    ("eix-update", &["-q"]),
    ("eclean-pkg", &["-p"]),
    ("eclean-dist", &["-p", "-d"]),
    ("profile", &["list"]),
    ("profile", &["set", "1"]),
];

/// Every rule an allowlist file may keep, one per class the validator returns.
pub const RULES: &[&str] = &[
    "emerge update",
    "emerge unmerge",
    "emerge depclean",
    "emerge sync",
    "emerge select",
    "emerge deselect",
    "revdep-rebuild",
    "qcheck",
    "dispatch-conf",
    "etc-update",
    "mrg",
    "euse",
    "eix-update",
    "eclean-pkg",
    "eclean-dist",
    "profile",
];

/// The rule name for `class`.
pub fn rule_name(class: JobClass) -> &'static str {
    match class {
        JobClass::Update => "emerge update",
        JobClass::Unmerge => "emerge unmerge",
        JobClass::Depclean => "emerge depclean",
        JobClass::Sync => "emerge sync",
        JobClass::Select => "emerge select",
        JobClass::Deselect => "emerge deselect",
        JobClass::Mrg => "mrg",
        JobClass::Sestante(applet) => applet,
    }
}

/// The long option names `rule` accepts; empty for an unknown rule.
pub fn rule_options(rule: &str) -> Vec<&'static str> {
    match rule {
        "revdep-rebuild" => REVDEP_REBUILD_OPTIONS
            .iter()
            .map(|option| option.long)
            .collect(),
        "qcheck" => QCHECK_OPTIONS.iter().map(|option| option.long).collect(),
        "dispatch-conf" => DISPATCH_CONF_OPTIONS
            .iter()
            .map(|option| option.long)
            .collect(),
        "etc-update" => ETC_UPDATE_OPTIONS
            .iter()
            .map(|option| option.long)
            .collect(),
        "mrg" => MRG_OPTIONS.iter().map(|option| option.long).collect(),
        "euse" | "eix-update" | "eclean-pkg" | "eclean-dist" => write_applets::options(rule),
        _ => ALLOWED
            .iter()
            .find(|(class, _)| rule_name(*class) == rule)
            .map(|(_, names)| names.to_vec())
            .unwrap_or_default(),
    }
}

const REASON_SET_BY_AGENT: &str = "set by the agent";
const REASON_MOVES_TARGET: &str = "moves the target system";
const REASON_ABOVE_MAX: &str = "above the agent's maximum";
const REASON_NOT_ALLOWED: &str = "not allowed for this job";
const REASON_UNKNOWN_OPTION: &str = "unknown option";
const REASON_PROGRAM: &str = "program not allowed";
const REASON_CHANGES_COMMAND: &str = "changes the command";
const REASON_ENV_ASSIGNMENT: &str = "environment assignment";
const REASON_PATH: &str = "path argument not allowed";
const REASON_POSITIONAL: &str = "not a valid atom for this job";
const REASON_REPOSITORY: &str = "not a repository name";
const REASON_MISSING_VALUE: &str = "missing value";
const REASON_PRETEND: &str = "needs --pretend";
const REASON_GETBINPKGONLY: &str = "needs --getbinpkgonly";
const REASON_HOSTNAME: &str = "needs --remote-hostname";
const REASON_ATOM: &str = "needs a package atom";

/// The highest accepted `--jobs` value.
const MAX_JOBS: u64 = 16;
/// The highest accepted `--backtrack` value.
const MAX_BACKTRACK: u64 = 100;

/// Checks `args` against the allowlist for `applet`.
///
/// `applet` is `"emerge"` or a sestante applet name; `args` are the words after
/// the program. `user_extra` and [`InvalidArg::index`] are indexes into `args`.
///
/// # Errors
///
/// Returns the first word the allowlist refuses.
pub fn validate_argv(
    applet: &str,
    args: &[String],
    user_extra: &[usize],
) -> Result<Validated, InvalidArg> {
    match applet {
        "emerge" => validate_emerge(args, user_extra),
        "mrg" => validate_mrg(args, user_extra),
        "revdep-rebuild" => validate_sestante("revdep-rebuild", args, user_extra),
        "qcheck" => validate_sestante("qcheck", args, user_extra),
        "dispatch-conf" => validate_sestante("dispatch-conf", args, user_extra),
        "etc-update" => validate_sestante("etc-update", args, user_extra),
        "euse" => validate_sestante("euse", args, user_extra),
        "eix-update" => validate_sestante("eix-update", args, user_extra),
        "eclean-pkg" => validate_sestante("eclean-pkg", args, user_extra),
        "eclean-dist" => validate_sestante("eclean-dist", args, user_extra),
        "profile" => validate_sestante("profile", args, user_extra),
        _ => Err(InvalidArg {
            index: 0,
            token: applet.to_owned(),
            reason: REASON_PROGRAM.to_owned(),
        }),
    }
}

/// Checks an `emerge` argv.
fn validate_emerge(args: &[String], user_extra: &[usize]) -> Result<Validated, InvalidArg> {
    let tokens = match parse_recognized(args) {
        Ok(tokens) => tokens,
        Err(error) => return Err(refuse_parse_error(args, error)),
    };
    let class = detect_class(&tokens, user_extra);
    let mut positionals = Vec::new();
    let mut options = Vec::new();
    for token in &tokens {
        match token {
            Token::Positional { text, index } => {
                check_positional(*index, text, class, args)?;
                positionals.push((*text).to_owned());
            }
            Token::Opt {
                spec,
                value,
                index,
                value_index,
            } => {
                if user_extra.contains(index) && changes_command(spec.long) {
                    return Err(refusal(args, *index, REASON_CHANGES_COMMAND));
                }
                check_option(OptionCheck {
                    args,
                    long: spec.long,
                    value: *value,
                    index: *index,
                    value_index: *value_index,
                    class,
                })?;
                if !class_actions(class).contains(&spec.long) {
                    options.push(ValidatedOption {
                        long: spec.long.to_owned(),
                        index: *index,
                    });
                }
            }
        }
    }
    Ok(Validated {
        class,
        positionals,
        options,
    })
}

/// Reads the class from the action options the agent itself supplied.
fn detect_class(tokens: &[Token<'_>], user_extra: &[usize]) -> JobClass {
    let mut class = None;
    for token in tokens {
        let Token::Opt {
            spec, value, index, ..
        } = token
        else {
            continue;
        };
        if user_extra.contains(index) {
            continue;
        }
        let Some(action) = action_class(spec.long) else {
            continue;
        };
        if matches!(action, JobClass::Select | JobClass::Deselect) && matches!(value, Some("n")) {
            continue;
        }
        if class.is_none() {
            class = Some(action);
        }
    }
    class.unwrap_or(JobClass::Update)
}

/// The class an action option selects, when the allowlist supports it.
fn action_class(long: &str) -> Option<JobClass> {
    match long {
        "--unmerge" | "--rage-clean" => Some(JobClass::Unmerge),
        "--depclean" | "--prune" => Some(JobClass::Depclean),
        "--sync" => Some(JobClass::Sync),
        "--select" => Some(JobClass::Select),
        "--deselect" => Some(JobClass::Deselect),
        _ => None,
    }
}

/// Whether a word changes which command runs.
fn changes_command(long: &str) -> bool {
    matches!(
        long,
        "--select" | "--deselect" | "--unmerge" | "--rage-clean" | "--depclean" | "--prune"
    ) || lookup_long(long).is_some_and(|spec| spec.kind == Kind::Action)
}

/// The action names the class itself admits.
fn class_actions(class: JobClass) -> &'static [&'static str] {
    match class {
        JobClass::Unmerge => &["--unmerge", "--rage-clean"],
        JobClass::Depclean => &["--depclean", "--prune"],
        JobClass::Sync => &["--sync"],
        JobClass::Select => &["--select"],
        JobClass::Deselect => &["--deselect"],
        JobClass::Update | JobClass::Mrg | JobClass::Sestante(_) => &[],
    }
}

/// One option token being checked.
struct OptionCheck<'a> {
    /// The request's words, for the refused token's exact text.
    args: &'a [String],
    /// The table's long name for the option.
    long: &'a str,
    /// The value, if the option has one.
    value: Option<&'a str>,
    /// The word the option was read from.
    index: usize,
    /// The separate value word, when the value came from its own word.
    value_index: Option<usize>,
    /// The class the whole request belongs to.
    class: JobClass,
}

/// Checks one option token against the always-refused set and its class.
fn check_option(check: OptionCheck<'_>) -> Result<(), InvalidArg> {
    let OptionCheck {
        args,
        long,
        value,
        index,
        value_index,
        class,
    } = check;
    let value_at = value_index.unwrap_or(index);
    match long {
        "--ask" | "--color" | "--ignore-default-opts" => {
            return Err(refusal(args, index, REASON_SET_BY_AGENT));
        }
        "--root" | "--config-root" | "--sysroot" | "--prefix" => {
            return Err(refusal(args, index, REASON_MOVES_TARGET));
        }
        "--jobs" => {
            let Some(value) = value else {
                return Err(refusal(args, index, REASON_ABOVE_MAX));
            };
            match value.parse::<u64>() {
                Ok(jobs) if (1..=MAX_JOBS).contains(&jobs) => {}
                _ => return Err(refusal(args, value_at, REASON_ABOVE_MAX)),
            }
        }
        "--backtrack" => {
            if let Some(value) = value {
                match value.parse::<u64>() {
                    Ok(backtrack) if backtrack <= MAX_BACKTRACK => {}
                    _ => return Err(refusal(args, value_at, REASON_ABOVE_MAX)),
                }
            }
        }
        "--autounmask" => match value {
            None | Some("n") => {}
            _ => return Err(refusal(args, value_at, REASON_NOT_ALLOWED)),
        },
        _ => {}
    }
    if class_actions(class).contains(&long) {
        return Ok(());
    }
    let accepted = ALLOWED
        .iter()
        .find(|(allowed, _)| *allowed == class)
        .map(|(_, names)| *names)
        .unwrap_or(&[]);
    if !accepted.contains(&long) {
        return Err(refusal(args, index, REASON_NOT_ALLOWED));
    }
    Ok(())
}

/// Checks one positional word against the class's kind.
fn check_positional(
    index: usize,
    text: &str,
    class: JobClass,
    args: &[String],
) -> Result<(), InvalidArg> {
    if is_env_assignment(text) {
        return Err(refusal(args, index, REASON_ENV_ASSIGNMENT));
    }
    if is_path(text) {
        return Err(refusal(args, index, REASON_PATH));
    }
    let ok = match class {
        JobClass::Sync => is_repository_name(text),
        JobClass::Unmerge => parse_atom(text).is_some(),
        JobClass::Update
        | JobClass::Mrg
        | JobClass::Depclean
        | JobClass::Select
        | JobClass::Deselect => is_set(text) || parse_atom(text).is_some(),
        JobClass::Sestante(_) => parse_atom(text).is_some(),
    };
    if ok {
        Ok(())
    } else if class == JobClass::Sync {
        Err(refusal(args, index, REASON_REPOSITORY))
    } else {
        Err(refusal(args, index, REASON_POSITIONAL))
    }
}

/// Turns a tokeniser error into the allowlist's reason for that word.
fn refuse_parse_error(args: &[String], error: portage_emerge_args::ParseError) -> InvalidArg {
    use portage_emerge_args::ParseError;
    match error {
        ParseError::Unknown { index, shown } => {
            let reason = known_option_reason(&shown).unwrap_or(REASON_UNKNOWN_OPTION);
            refusal(args, index, reason)
        }
        ParseError::MissingValue { index, long } => {
            let reason = refused_reason(long).unwrap_or(REASON_MISSING_VALUE);
            refusal(args, index, reason)
        }
        ParseError::InvalidChoice { index, long, .. } => {
            let reason = refused_reason(long).unwrap_or(REASON_NOT_ALLOWED);
            refusal(args, index, reason)
        }
    }
}

/// The reason a word the tokeniser did not claim is still known.
fn known_option_reason(shown: &str) -> Option<&'static str> {
    let long = if let Some(rest) = shown.strip_prefix("--") {
        rest.split('=').next().unwrap_or(rest)
    } else {
        let letters = shown.strip_prefix('-')?;
        let letter = letters.chars().next()?;
        let spec = lookup_short(letter)?;
        return Some(if matches!(spec.long, "--jobs" | "--backtrack") {
            REASON_ABOVE_MAX
        } else {
            REASON_NOT_ALLOWED
        });
    };
    let spec = lookup_long(long)?;
    Some(if matches!(spec.long, "--jobs" | "--backtrack") {
        REASON_ABOVE_MAX
    } else {
        REASON_NOT_ALLOWED
    })
}

/// The always-refused reason for a known long option, if it has one.
fn refused_reason(long: &str) -> Option<&'static str> {
    match long {
        "--ask" | "--color" | "--ignore-default-opts" => Some(REASON_SET_BY_AGENT),
        "--root" | "--config-root" | "--sysroot" | "--prefix" => Some(REASON_MOVES_TARGET),
        _ => None,
    }
}

/// A refusal naming the word at `index` exactly as the client sent it.
fn refusal(args: &[String], index: usize, reason: &str) -> InvalidArg {
    InvalidArg {
        index,
        token: args.get(index).cloned().unwrap_or_default(),
        reason: reason.to_owned(),
    }
}

/// `NAME=value` with an uppercase environment-variable name.
fn is_env_assignment(text: &str) -> bool {
    let Some((name, _)) = text.split_once('=') else {
        return false;
    };
    let mut characters = name.chars();
    let Some(first) = characters.next() else {
        return false;
    };
    (first.is_ascii_uppercase() || first == '_')
        && characters.all(|c| c.is_ascii_uppercase() || c.is_ascii_digit() || c == '_')
}

/// A path that could name an ebuild or a binary package.
fn is_path(text: &str) -> bool {
    text.starts_with('/')
        || text.starts_with('.')
        || [".ebuild", ".tbz2", ".xpak", ".gpkg.tar"]
            .iter()
            .any(|suffix| text.ends_with(suffix))
}

/// A set name such as `@world`.
fn is_set(text: &str) -> bool {
    let Some(name) = text.strip_prefix('@') else {
        return false;
    };
    !name.is_empty()
        && name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.'))
}

/// A repository name as `--sync` takes it.
fn is_repository_name(text: &str) -> bool {
    !text.is_empty()
        && text
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-'))
}

/// One admitted option of the `mrg` class.
///
/// The longs mirror the remote block of `mrg.rs::OPTIONS` plus
/// `--getbinpkgonly`; nothing else reaches the binary.
struct MrgOption {
    /// The only accepted spelling; short forms are refused.
    long: &'static str,
    /// Whether the option takes a value.
    takes_value: bool,
    /// How the value is checked; ignored for flags.
    kind: MrgValue,
}

/// How an `mrg` option value is checked.
enum MrgValue {
    /// A client host name: non-empty, without shell syntax.
    Hostname,
    /// An SSH login name: a single non-empty token.
    User,
    /// A TCP port: 1-65535.
    Port,
    /// An absolute path.
    AbsPath,
    /// A non-negative integer.
    Uint,
    /// One free-text value, passed through without per-token checks.
    FreeText,
    /// One of a closed set.
    Choice(&'static [&'static str]),
    /// `server:<path>` or `client:<path>`; edb takes `server:` only.
    Placement {
        /// Whether `client:` is refused.
        server_only: bool,
    },
    /// Whatever the runtime accepts today; the value must be present.
    Loose,
}

/// The closed `mrg` set: `--getbinpkgonly` first, then every `remote_*`
/// long in `mrg.rs::OPTIONS` order.
static MRG_OPTIONS: &[MrgOption] = &[
    MrgOption {
        long: "--getbinpkgonly",
        takes_value: false,
        kind: MrgValue::Loose,
    },
    MrgOption {
        long: "--pretend",
        takes_value: false,
        kind: MrgValue::Loose,
    },
    MrgOption {
        long: "--keep-going",
        takes_value: false,
        kind: MrgValue::Loose,
    },
    MrgOption {
        long: "--update",
        takes_value: false,
        kind: MrgValue::Loose,
    },
    MrgOption {
        long: "--deep",
        takes_value: false,
        kind: MrgValue::Loose,
    },
    MrgOption {
        long: "--newuse",
        takes_value: false,
        kind: MrgValue::Loose,
    },
    MrgOption {
        long: "--oneshot",
        takes_value: false,
        kind: MrgValue::Loose,
    },
    MrgOption {
        long: "--unmerge",
        takes_value: false,
        kind: MrgValue::Loose,
    },
    MrgOption {
        long: "--depclean",
        takes_value: false,
        kind: MrgValue::Loose,
    },
    MrgOption {
        long: "--remote-hostname",
        takes_value: true,
        kind: MrgValue::Hostname,
    },
    MrgOption {
        long: "--remote-user",
        takes_value: true,
        kind: MrgValue::User,
    },
    MrgOption {
        long: "--remote-port",
        takes_value: true,
        kind: MrgValue::Port,
    },
    MrgOption {
        long: "--remote-key-file",
        takes_value: true,
        kind: MrgValue::AbsPath,
    },
    MrgOption {
        long: "--remote-timeout",
        takes_value: true,
        kind: MrgValue::Uint,
    },
    MrgOption {
        long: "--remote-ssh-args",
        takes_value: true,
        kind: MrgValue::FreeText,
    },
    MrgOption {
        long: "--remote-strict-host-key-checking",
        takes_value: true,
        kind: MrgValue::Choice(&["accept-new", "yes", "no"]),
    },
    MrgOption {
        long: "--remote-max-clock-skew",
        takes_value: true,
        kind: MrgValue::Uint,
    },
    MrgOption {
        long: "--remote-root",
        takes_value: true,
        kind: MrgValue::Loose,
    },
    MrgOption {
        long: "--remote-workdir",
        takes_value: true,
        kind: MrgValue::AbsPath,
    },
    MrgOption {
        long: "--remote-transport",
        takes_value: true,
        kind: MrgValue::Choice(&["ssh", "local"]),
    },
    MrgOption {
        long: "--remote-binpkg",
        takes_value: true,
        kind: MrgValue::Loose,
    },
    MrgOption {
        long: "--remote-config-protect",
        takes_value: true,
        kind: MrgValue::Loose,
    },
    MrgOption {
        long: "--remote-config-protect-mask",
        takes_value: true,
        kind: MrgValue::Loose,
    },
    MrgOption {
        long: "--remote-etc-portage",
        takes_value: true,
        kind: MrgValue::Placement { server_only: false },
    },
    MrgOption {
        long: "--remote-vdb",
        takes_value: true,
        kind: MrgValue::Placement { server_only: false },
    },
    MrgOption {
        long: "--remote-edb",
        takes_value: true,
        kind: MrgValue::Placement { server_only: true },
    },
    MrgOption {
        long: "--remote-ledger-dir",
        takes_value: true,
        kind: MrgValue::Loose,
    },
    MrgOption {
        long: "--remote-require-ledger-match",
        takes_value: false,
        kind: MrgValue::Loose,
    },
    MrgOption {
        long: "--remote-portuale-binary",
        takes_value: true,
        kind: MrgValue::AbsPath,
    },
    MrgOption {
        long: "--remote-portuale-dir",
        takes_value: true,
        kind: MrgValue::AbsPath,
    },
    MrgOption {
        long: "--remote-list-installed",
        takes_value: false,
        kind: MrgValue::Loose,
    },
    MrgOption {
        long: "--remote-list-ledger",
        takes_value: false,
        kind: MrgValue::Loose,
    },
];

/// A user-typed word with one of these longs changes the command.
static MRG_CHANGES_COMMAND: &[&str] = &[
    "--unmerge",
    "--depclean",
    "--remote-hostname",
    "--remote-transport",
    "--remote-binpkg",
    "--vdb-backend",
    "--vdb-path",
    "--future-options",
    "--remote-list-installed",
    "--remote-list-ledger",
];

/// The update options, which a short word or `--deep=N` may also spell.
const MRG_SHORT_OPTIONS: &[&str] = &["--update", "--deep", "--newuse", "--oneshot"];

/// What `--unmerge` and `--depclean` cannot be combined with.
const MRG_NOT_WITH_REMOVAL: &[&str] = &[
    "--update",
    "--deep",
    "--newuse",
    "--oneshot",
    "--keep-going",
    "--remote-binpkg",
    "--remote-list-installed",
    "--remote-list-ledger",
];

/// Reads a short word or a `--deep` spelling made of update options only,
/// with the shared option table. Returns the longs and the words used.
fn parse_mrg_short(words: &[String]) -> Option<(Vec<&'static str>, usize)> {
    let first = words.first()?;
    let short = first.starts_with('-') && !first.starts_with("--");
    if !short && first != "--deep" && !first.starts_with("--deep=") {
        return None;
    }
    let tokens = parse_recognized(&words[..words.len().min(2)]).ok()?;
    let mut longs = Vec::new();
    let mut used = 1;
    for token in tokens {
        let Token::Opt {
            spec,
            value,
            index,
            value_index,
        } = token
        else {
            continue;
        };
        if index != 0 {
            continue;
        }
        if !MRG_SHORT_OPTIONS.contains(&spec.long)
            || value.is_some_and(|value| value.parse::<u64>().is_err())
        {
            return None;
        }
        longs.push(spec.long);
        used = used.max(value_index.map_or(1, |at| at + 1));
    }
    (!longs.is_empty()).then_some((longs, used))
}

/// Checks an `mrg` argv against the closed remote-run set.
fn validate_mrg(args: &[String], user_extra: &[usize]) -> Result<Validated, InvalidArg> {
    let mut positionals = Vec::new();
    let mut options = Vec::new();
    let mut getbinpkgonly = false;
    let mut hostname = false;
    let mut other_remote = false;
    // A listing is order-independent: a `--remote-binpkg` before the
    // flag is the same combination as one after it.
    let ledger = mrg_has_option(args, "--remote-list-ledger");
    let listing = ["--remote-list-installed", "--remote-list-ledger"]
        .into_iter()
        .find(|long| mrg_has_option(args, long));
    // Only a resolve run has a preview.
    let no_preview = [
        "--remote-list-installed",
        "--remote-list-ledger",
        "--remote-binpkg",
    ]
    .into_iter()
    .find(|long| mrg_has_option(args, long));
    let unmerge = mrg_has_option(args, "--unmerge");
    let depclean = mrg_has_option(args, "--depclean");
    let removal = unmerge || depclean;
    let mut index = 0;
    while index < args.len() {
        let word = args[index].as_str();
        if !word.starts_with('-') {
            if let Some(listing) = listing {
                return Err(refusal(
                    args,
                    index,
                    &format!("{listing} cannot be combined with target atoms"),
                ));
            }
            // A removal takes atoms, never a set.
            let class = if removal {
                JobClass::Unmerge
            } else {
                JobClass::Mrg
            };
            check_positional(index, word, class, args)?;
            positionals.push(word.to_owned());
            index += 1;
            continue;
        }
        if let Some((longs, used)) = parse_mrg_short(&args[index..]) {
            if removal || ledger {
                return Err(refusal(args, index, REASON_NOT_ALLOWED));
            }
            other_remote = true;
            options.extend(longs.into_iter().map(|long| ValidatedOption {
                long: long.to_owned(),
                index,
            }));
            index += used;
            continue;
        }
        let long = mrg_word_long(word);
        if user_extra.contains(&index)
            && long.is_some_and(|long| MRG_CHANGES_COMMAND.contains(&long))
        {
            return Err(refusal(args, index, REASON_CHANGES_COMMAND));
        }
        if let Some(listing) = listing
            && long
                .is_some_and(|long| lookup_long(long).is_some_and(|spec| spec.kind == Kind::Action))
        {
            let long = long.unwrap_or(word);
            return Err(refusal(
                args,
                index,
                &format!(
                    "{listing} cannot be combined with {long} (remote runs install, not actions)"
                ),
            ));
        }
        let Some(option) = long.and_then(|long| MRG_OPTIONS.iter().find(|row| row.long == long))
        else {
            return Err(refusal(args, index, REASON_NOT_ALLOWED));
        };
        if option.long == "--pretend"
            && let Some(other) = no_preview
        {
            return Err(refusal(
                args,
                index,
                &format!("--pretend cannot be combined with {other}"),
            ));
        }
        if ledger && MRG_SHORT_OPTIONS.contains(&option.long) {
            return Err(refusal(args, index, REASON_NOT_ALLOWED));
        }
        if ledger && option.long == "--remote-list-installed" {
            return Err(refusal(
                args,
                index,
                "--remote-list-ledger cannot be combined with --remote-list-installed",
            ));
        }
        if removal && MRG_NOT_WITH_REMOVAL.contains(&option.long)
            || unmerge && option.long == "--depclean"
        {
            return Err(refusal(args, index, REASON_NOT_ALLOWED));
        }
        if option.long == "--remote-hostname" {
            hostname = true;
        } else if option.long != "--getbinpkgonly" {
            other_remote = true;
        }
        if !option.takes_value {
            if word.contains('=') {
                return Err(refusal(args, index, REASON_NOT_ALLOWED));
            }
            if option.long == "--getbinpkgonly" {
                getbinpkgonly = true;
            }
            options.push(ValidatedOption {
                long: option.long.to_owned(),
                index,
            });
            index += 1;
            continue;
        }
        if let Some(listing) = listing
            && option.long == "--remote-binpkg"
        {
            return Err(refusal(
                args,
                index,
                &format!("{listing} cannot be combined with --remote-binpkg"),
            ));
        }
        let (value, value_at) = match word.split_once('=') {
            Some((_, inline)) => (inline, index),
            None => match args.get(index + 1) {
                Some(next) => (next.as_str(), index + 1),
                None => return Err(refusal(args, index, REASON_MISSING_VALUE)),
            },
        };
        check_mrg_value(MrgValueArgs {
            option,
            value,
            value_at,
            args,
        })?;
        // A server-side database leaves the client none to unmerge from.
        if removal && option.long == "--remote-vdb" && !value.starts_with("client:") {
            return Err(refusal(args, value_at, REASON_NOT_ALLOWED));
        }
        options.push(ValidatedOption {
            long: option.long.to_owned(),
            index,
        });
        index = value_at + 1;
    }
    // A removal is for a client, never for the machine the agent runs on.
    if removal && !hostname {
        return Err(InvalidArg {
            index: 0,
            token: args.first().cloned().unwrap_or_else(|| "mrg".to_owned()),
            reason: REASON_HOSTNAME.to_owned(),
        });
    }
    if unmerge && positionals.is_empty() {
        return Err(InvalidArg {
            index: 0,
            token: args.first().cloned().unwrap_or_else(|| "mrg".to_owned()),
            reason: REASON_ATOM.to_owned(),
        });
    }
    // The listing and a removal install nothing, so the install-semantics
    // flag is unnecessary with them (but accepted alongside).
    if !getbinpkgonly && listing.is_none() && !removal {
        return Err(InvalidArg {
            index: 0,
            token: args.first().cloned().unwrap_or_else(|| "mrg".to_owned()),
            reason: REASON_GETBINPKGONLY.to_owned(),
        });
    }
    if !hostname && other_remote {
        return Err(InvalidArg {
            index: 0,
            token: args.first().cloned().unwrap_or_else(|| "mrg".to_owned()),
            reason: REASON_HOSTNAME.to_owned(),
        });
    }
    let class = if unmerge {
        JobClass::Unmerge
    } else if depclean {
        JobClass::Depclean
    } else {
        JobClass::Mrg
    };
    Ok(Validated {
        class,
        positionals,
        options,
    })
}

/// Whether `wanted` is an option of the argv, not the value of another
/// option (`--remote-ssh-args --remote-list-installed`).
fn mrg_has_option(args: &[String], wanted: &str) -> bool {
    let mut index = 0;
    while index < args.len() {
        let word = args[index].as_str();
        let long = mrg_word_long(word);
        if long == Some(wanted) {
            return true;
        }
        let takes_value = long
            .and_then(|long| MRG_OPTIONS.iter().find(|row| row.long == long))
            .is_some_and(|row| row.takes_value);
        // A separate value word belongs to its option; `--opt=value` is one word.
        index += if takes_value && !word.contains('=') {
            2
        } else {
            1
        };
    }
    false
}

/// The table long a word claims, or `None` for a non-`--long` word.
fn mrg_word_long(word: &str) -> Option<&str> {
    let rest = word.strip_prefix("--")?;
    if rest.is_empty() {
        return None;
    }
    Some(match word.split_once('=') {
        Some((long, _)) => long,
        None => word,
    })
}

/// One `mrg` option value being checked.
struct MrgValueArgs<'a> {
    /// The admitted option the value belongs to.
    option: &'a MrgOption,
    /// The value text, inline or from the next word.
    value: &'a str,
    /// The word the value was read from.
    value_at: usize,
    /// The request's words, for the refused token's exact text.
    args: &'a [String],
}

/// Checks one `mrg` option value by its kind.
fn check_mrg_value(check: MrgValueArgs<'_>) -> Result<(), InvalidArg> {
    let MrgValueArgs {
        option,
        value,
        value_at,
        args,
    } = check;
    let ok = match &option.kind {
        MrgValue::Hostname => is_mrg_hostname(value),
        MrgValue::User => !value.is_empty() && !value.chars().any(|c| c.is_whitespace()),
        MrgValue::Port => value.parse::<u16>().is_ok_and(|port| port > 0),
        MrgValue::AbsPath => value.starts_with('/'),
        MrgValue::Uint => value.parse::<u64>().is_ok(),
        MrgValue::FreeText => !value.is_empty(),
        MrgValue::Choice(choices) => choices.contains(&value),
        MrgValue::Placement { server_only } => match value.split_once(':') {
            Some(("server", path)) => !path.is_empty(),
            Some(("client", path)) => !path.is_empty() && !server_only,
            _ => false,
        },
        MrgValue::Loose => !value.is_empty(),
    };
    if ok {
        Ok(())
    } else {
        Err(refusal(args, value_at, REASON_NOT_ALLOWED))
    }
}

/// A client host name without shell syntax.
///
/// A leading `-` is refused: the runtime passes the host name to ssh bare
/// (no `--`), so such a value would be read as an ssh option.
fn is_mrg_hostname(value: &str) -> bool {
    !value.is_empty()
        && !value.starts_with('-')
        && !value.contains('@')
        && !value.chars().any(|c| {
            c.is_whitespace()
                || matches!(
                    c,
                    ';' | '|'
                        | '&'
                        | '$'
                        | '`'
                        | '"'
                        | '\''
                        | '('
                        | ')'
                        | '<'
                        | '>'
                        | '\\'
                        | '!'
                        | '*'
                        | '?'
                        | '~'
                        | '#'
                )
        })
}

/// One exact option of a sestante applet's table.
pub(crate) struct SestanteOption {
    pub(crate) short: &'static str,
    pub(crate) long: &'static str,
    pub(crate) value: bool,
}

/// The options `revdep-rebuild` may run with; both are read-only.
pub(crate) static REVDEP_REBUILD_OPTIONS: &[SestanteOption] = &[
    SestanteOption {
        short: "-p",
        long: "--pretend",
        value: false,
    },
    SestanteOption {
        short: "-h",
        long: "--help",
        value: false,
    },
    SestanteOption {
        short: "",
        long: "--json",
        value: false,
    },
];

/// The options `qcheck` may run with; `--root`, `--color` and `-u` are absent.
pub(crate) static QCHECK_OPTIONS: &[SestanteOption] = &[
    SestanteOption {
        short: "-A",
        long: "--noafk",
        value: false,
    },
    SestanteOption {
        short: "-B",
        long: "--badonly",
        value: false,
    },
    SestanteOption {
        short: "-H",
        long: "--nohash",
        value: false,
    },
    SestanteOption {
        short: "-T",
        long: "--nomtime",
        value: false,
    },
    SestanteOption {
        short: "-P",
        long: "--skip-protected",
        value: false,
    },
    SestanteOption {
        short: "-p",
        long: "--prelink",
        value: false,
    },
    SestanteOption {
        short: "-v",
        long: "--verbose",
        value: false,
    },
    SestanteOption {
        short: "-q",
        long: "--quiet",
        value: false,
    },
    SestanteOption {
        short: "-C",
        long: "--nocolor",
        value: false,
    },
    SestanteOption {
        short: "-h",
        long: "--help",
        value: false,
    },
    SestanteOption {
        short: "-V",
        long: "--version",
        value: false,
    },
    SestanteOption {
        short: "-F",
        long: "--format",
        value: true,
    },
    SestanteOption {
        short: "-s",
        long: "--skip",
        value: true,
    },
];

/// The options `dispatch-conf` may run with; it takes no config directory.
pub(crate) static DISPATCH_CONF_OPTIONS: &[SestanteOption] = &[
    SestanteOption {
        short: "-h",
        long: "--help",
        value: false,
    },
    SestanteOption {
        short: "",
        long: "--version",
        value: false,
    },
    SestanteOption {
        short: "",
        long: "--list",
        value: false,
    },
    SestanteOption {
        short: "",
        long: "--auto",
        value: false,
    },
    SestanteOption {
        short: "",
        long: "--protect-mask",
        value: true,
    },
    SestanteOption {
        short: "",
        long: "--answers",
        value: true,
    },
];

/// The options `etc-update` may run with; it takes no path to scan, and
/// `--automode` takes `-3`, `-5` or `-7` only.
pub(crate) static ETC_UPDATE_OPTIONS: &[SestanteOption] = &[
    SestanteOption {
        short: "-p",
        long: "--preen",
        value: false,
    },
    SestanteOption {
        short: "-q",
        long: "--quiet",
        value: false,
    },
    SestanteOption {
        short: "-v",
        long: "--verbose",
        value: false,
    },
    SestanteOption {
        short: "-h",
        long: "--help",
        value: false,
    },
    SestanteOption {
        short: "-V",
        long: "--version",
        value: false,
    },
    SestanteOption {
        short: "",
        long: "--automode",
        value: true,
    },
    SestanteOption {
        short: "",
        long: "--protect-mask",
        value: true,
    },
];

/// Checks a sestante applet's words with its own exact-match table.
fn validate_sestante(
    applet: &'static str,
    args: &[String],
    user_extra: &[usize],
) -> Result<Validated, InvalidArg> {
    validate_sestante_with(applet, args, user_extra, sestante_changes_command)
}

/// Whether an option of `applet` changes which command runs.
///
/// Only the four `euse` modes do; a new applet or option must decide here,
/// and a test pins the answer.
pub(crate) fn sestante_changes_command(applet: &str, long: &str) -> bool {
    applet == "euse" && matches!(long, "--enable" | "--disable" | "--remove" | "--prune")
}

/// Checks a sestante applet's words with an injected command-change predicate.
///
/// The predicate is a parameter so a unit test can exercise the refusal branch
/// for an option that today's table does not have.
pub(crate) fn validate_sestante_with(
    applet: &'static str,
    args: &[String],
    user_extra: &[usize],
    changes_command: fn(&str, &str) -> bool,
) -> Result<Validated, InvalidArg> {
    let class = JobClass::Sestante(applet);
    match applet {
        "revdep-rebuild" => validate_revdep_rebuild(args, user_extra, class, changes_command),
        "qcheck" => validate_qcheck(args, user_extra, class, changes_command),
        "dispatch-conf" => validate_config_update(
            args,
            user_extra,
            ConfigUpdate {
                applet,
                class,
                table: DISPATCH_CONF_OPTIONS,
            },
            changes_command,
        ),
        "etc-update" => validate_config_update(
            args,
            user_extra,
            ConfigUpdate {
                applet,
                class,
                table: ETC_UPDATE_OPTIONS,
            },
            changes_command,
        ),
        "euse" | "eix-update" | "eclean-pkg" | "eclean-dist" => {
            write_applets::validate(applet, args, user_extra, changes_command)
        }
        "profile" => write_applets::validate_profile(args, user_extra),
        _ => Err(InvalidArg {
            index: 0,
            token: applet.to_owned(),
            reason: REASON_PROGRAM.to_owned(),
        }),
    }
}

/// `revdep-rebuild` is read-only only with `--pretend`.
fn validate_revdep_rebuild(
    args: &[String],
    user_extra: &[usize],
    class: JobClass,
    changes_command: fn(&str, &str) -> bool,
) -> Result<Validated, InvalidArg> {
    let mut pretend = false;
    let mut help = false;
    let mut options = Vec::new();
    // Scan every word: a leading `--help` must not hide a refused tail that
    // the applet would still receive.
    for (index, word) in args.iter().enumerate() {
        if !word.starts_with('-') {
            return Err(refusal(args, index, REASON_POSITIONAL));
        }
        let Some(option) = REVDEP_REBUILD_OPTIONS
            .iter()
            .find(|option| option.short == word || option.long == word)
        else {
            return Err(refusal(args, index, REASON_NOT_ALLOWED));
        };
        if user_extra.contains(&index) && changes_command("revdep-rebuild", option.long) {
            return Err(refusal(args, index, REASON_CHANGES_COMMAND));
        }
        options.push(ValidatedOption {
            long: option.long.to_owned(),
            index,
        });
        match option.long {
            "--pretend" => pretend = true,
            "--help" => help = true,
            _ => {}
        }
    }
    if !help && !pretend {
        return Err(InvalidArg {
            index: 0,
            token: args
                .first()
                .cloned()
                .unwrap_or_else(|| "revdep-rebuild".to_owned()),
            reason: REASON_PRETEND.to_owned(),
        });
    }
    Ok(Validated {
        class,
        positionals: Vec::new(),
        options,
    })
}

/// The applet a config-update check is for, with its option table.
struct ConfigUpdate {
    applet: &'static str,
    class: JobClass,
    table: &'static [SestanteOption],
}

/// `dispatch-conf` and `etc-update` take their exact options, with a value as
/// the next word, and never a positional: the whole protected tree is scanned.
fn validate_config_update(
    args: &[String],
    user_extra: &[usize],
    update: ConfigUpdate,
    changes_command: fn(&str, &str) -> bool,
) -> Result<Validated, InvalidArg> {
    let mut options = Vec::new();
    let mut index = 0;
    while index < args.len() {
        let word = args[index].as_str();
        if !word.starts_with('-') {
            return Err(refusal(args, index, REASON_POSITIONAL));
        }
        let Some(option) = update.table.iter().find(|option| {
            option.long == word || (!option.short.is_empty() && option.short == word)
        }) else {
            return Err(refusal(args, index, REASON_NOT_ALLOWED));
        };
        if user_extra.contains(&index) && changes_command(update.applet, option.long) {
            return Err(refusal(args, index, REASON_CHANGES_COMMAND));
        }
        options.push(ValidatedOption {
            long: option.long.to_owned(),
            index,
        });
        index += 1;
        if option.value {
            let Some(value) = args.get(index) else {
                return Err(refusal(args, index - 1, REASON_MISSING_VALUE));
            };
            if option.long == "--automode" && !matches!(value.as_str(), "-3" | "-5" | "-7") {
                return Err(refusal(args, index, REASON_NOT_ALLOWED));
            }
            index += 1;
        }
    }
    Ok(Validated {
        class: update.class,
        positionals: Vec::new(),
        options,
    })
}

/// `qcheck` takes its exact options and package atoms, never a bundle.
fn validate_qcheck(
    args: &[String],
    user_extra: &[usize],
    class: JobClass,
    changes_command: fn(&str, &str) -> bool,
) -> Result<Validated, InvalidArg> {
    let mut positionals = Vec::new();
    let mut options = Vec::new();
    let mut index = 0;
    while index < args.len() {
        let word = args[index].as_str();
        if word.starts_with('-') {
            let Some(option) = QCHECK_OPTIONS
                .iter()
                .find(|option| option.short == word || option.long == word)
            else {
                return Err(refusal(args, index, REASON_NOT_ALLOWED));
            };
            if user_extra.contains(&index) && changes_command("qcheck", option.long) {
                return Err(refusal(args, index, REASON_CHANGES_COMMAND));
            }
            options.push(ValidatedOption {
                long: option.long.to_owned(),
                index,
            });
            if option.value {
                if args.get(index + 1).is_none() {
                    return Err(refusal(args, index, REASON_MISSING_VALUE));
                }
                index += 2;
            } else {
                index += 1;
            }
        } else {
            check_positional(index, word, class, args)?;
            positionals.push(word.to_owned());
            index += 1;
        }
    }
    Ok(Validated {
        class,
        positionals,
        options,
    })
}
