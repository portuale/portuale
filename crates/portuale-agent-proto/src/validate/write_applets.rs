//! The applets that write: `euse`, `eix-update`, the two `eclean`s and
//! `profile`.
//!
//! No admitted option takes a path or moves the target system, and every
//! word is matched whole: no bundles and no `--option=value`. After `--`,
//! which only `euse` takes, every word is a USE flag.

use super::{
    JobClass, REASON_CHANGES_COMMAND, REASON_MISSING_VALUE, REASON_NOT_ALLOWED, REASON_POSITIONAL,
    SestanteOption, Validated, ValidatedOption, check_positional, refusal,
};
use crate::InvalidArg;

const REASON_NEEDS_MODE: &str = "needs -E, -D, -R or -P";
const REASON_NEEDS_PACKAGE: &str = "needs --package";
const REASON_NEEDS_FLAG: &str = "needs a USE flag";
const REASON_FLAG: &str = "not a USE flag";

/// A row of an option table.
const fn row(short: &'static str, long: &'static str, value: bool) -> SestanteOption {
    SestanteOption { short, long, value }
}

/// The options `euse` may run with: one mode, one package, `--pretend`.
static EUSE: &[SestanteOption] = &[
    row("-E", "--enable", false),
    row("-D", "--disable", false),
    row("-R", "--remove", false),
    row("-P", "--prune", false),
    row("-p", "--package", true),
    row("", "--pretend", false),
    row("", "--json", false),
];

/// The options `eix-update` may run with; `-o` writes to any path.
static EIX_UPDATE: &[SestanteOption] = &[row("-q", "--quiet", false)];

/// The options of `eclean-pkg`; `-e` reads any path.
static ECLEAN_PKG: &[SestanteOption] = &[
    row("-p", "--pretend", false),
    row("-d", "--deep", false),
    row("-n", "--package-names", false),
    row("-t", "--time-limit", true),
    row("-q", "--quiet", false),
    row("-D", "--destructive", false),
    row("-C", "--nocolor", false),
    row("-i", "--ignore-failure", false),
];

/// The options of `eclean-dist`. Its `-i` would ask before each file, which
/// sestante never does.
static ECLEAN_DIST: &[SestanteOption] = &[
    row("-p", "--pretend", false),
    row("-d", "--deep", false),
    row("-n", "--package-names", false),
    row("-t", "--time-limit", true),
    row("-q", "--quiet", false),
    row("-D", "--destructive", false),
    row("-C", "--nocolor", false),
    row("-s", "--size-limit", true),
    row("-f", "--fetch-restricted", false),
];

fn table(applet: &str) -> &'static [SestanteOption] {
    match applet {
        "euse" => EUSE,
        "eix-update" => EIX_UPDATE,
        "eclean-pkg" => ECLEAN_PKG,
        "eclean-dist" => ECLEAN_DIST,
        _ => &[],
    }
}

/// The long option names `applet` accepts.
pub(super) fn options(applet: &str) -> Vec<&'static str> {
    table(applet).iter().map(|option| option.long).collect()
}

/// Checks the words of one of the writing applets.
pub(super) fn validate(
    applet: &'static str,
    args: &[String],
    user_extra: &[usize],
    changes_command: fn(&str, &str) -> bool,
) -> Result<Validated, InvalidArg> {
    let table = table(applet);
    let mut positionals = Vec::new();
    let mut options = Vec::new();
    let (mut mode, mut package) = (false, false);
    // Set by `--`: the applet then reads no more options.
    let mut flags_only = false;
    let mut index = 0;
    while index < args.len() {
        let word = args[index].as_str();
        if applet == "euse" && word == "--" && !flags_only {
            flags_only = true;
            index += 1;
            continue;
        }
        if flags_only || !word.starts_with('-') {
            if applet != "euse" {
                return Err(refusal(args, index, REASON_NOT_ALLOWED));
            }
            // A `-flag` word turns the flag off; before `--` the applet
            // would read it as options.
            let flag = if flags_only {
                word.strip_prefix('-').unwrap_or(word)
            } else {
                word
            };
            if !is_use_flag(flag) {
                return Err(refusal(args, index, REASON_FLAG));
            }
            positionals.push(word.to_owned());
            index += 1;
            continue;
        }
        let Some(option) = table.iter().find(|option| {
            option.long == word || (!option.short.is_empty() && option.short == word)
        }) else {
            return Err(refusal(args, index, REASON_NOT_ALLOWED));
        };
        if user_extra.contains(&index) && changes_command(applet, option.long) {
            return Err(refusal(args, index, REASON_CHANGES_COMMAND));
        }
        // `euse` keeps the last mode and package; a second one is refused.
        let seen = match option.long {
            "--enable" | "--disable" | "--remove" | "--prune" => Some(&mut mode),
            "--package" => Some(&mut package),
            _ => None,
        };
        if let Some(seen) = seen
            && std::mem::replace(seen, true)
        {
            return Err(refusal(args, index, REASON_NOT_ALLOWED));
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
            check_value(option.long, value, index, args)?;
            index += 1;
        }
    }
    if applet == "euse" {
        // Without a package `euse` would write `make.conf`.
        let missing = [
            (mode, REASON_NEEDS_MODE),
            (package, REASON_NEEDS_PACKAGE),
            (!positionals.is_empty(), REASON_NEEDS_FLAG),
        ]
        .into_iter()
        .find(|(present, _)| !present);
        if let Some((_, reason)) = missing {
            return Err(InvalidArg {
                index: 0,
                token: args.first().cloned().unwrap_or_else(|| applet.to_owned()),
                reason: reason.to_owned(),
            });
        }
    }
    Ok(Validated {
        class: JobClass::Sestante(applet),
        positionals,
        options,
    })
}

/// `profile show`, `profile list` or `profile set TARGET`, and nothing else:
/// no option, so no `--force` and no `--root`.
pub(super) fn validate_profile(
    args: &[String],
    user_extra: &[usize],
) -> Result<Validated, InvalidArg> {
    let takes = match args.first().map(String::as_str) {
        Some("show" | "list") => 1,
        Some("set") => 2,
        Some(_) => return Err(refusal(args, 0, REASON_NOT_ALLOWED)),
        None => {
            return Err(InvalidArg {
                index: 0,
                token: "profile".to_owned(),
                reason: REASON_NOT_ALLOWED.to_owned(),
            });
        }
    };
    if takes == 2 {
        // A word the user added must not turn the job into a write.
        if user_extra.contains(&0) {
            return Err(refusal(args, 0, REASON_CHANGES_COMMAND));
        }
        let Some(target) = args.get(1) else {
            return Err(refusal(args, 0, REASON_MISSING_VALUE));
        };
        if !is_profile_target(target) {
            return Err(refusal(args, 1, REASON_NOT_ALLOWED));
        }
    }
    if args.len() > takes {
        return Err(refusal(args, takes, REASON_NOT_ALLOWED));
    }
    Ok(Validated {
        class: JobClass::Sestante("profile"),
        positionals: args.to_vec(),
        options: Vec::new(),
    })
}

/// A number of `profile list`, or `[repo:]name`.
fn is_profile_target(word: &str) -> bool {
    let (repo, name) = match word.split_once(':') {
        Some((repo, name)) => (Some(repo), name),
        None => (None, word),
    };
    let repo_ok = repo.is_none_or(|repo| {
        !repo.is_empty()
            && repo
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-'))
    });
    repo_ok
        && name
            .bytes()
            .next()
            .is_some_and(|b| b.is_ascii_alphanumeric())
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"_./+-".contains(&b))
        && !name.contains("..")
}

/// Checks the value word of `long`.
fn check_value(long: &str, value: &str, index: usize, args: &[String]) -> Result<(), InvalidArg> {
    let ok = match long {
        // A blocker parses as an atom but names no package to edit.
        "--package" if !value.starts_with('!') => {
            return check_positional(index, value, JobClass::Sestante("euse"), args);
        }
        "--package" => return Err(refusal(args, index, REASON_POSITIONAL)),
        "--time-limit" => value
            .strip_suffix(['y', 'm', 'w', 'd', 'h', 'Y', 'M', 'W', 'D', 'H'])
            .is_some_and(is_number),
        "--size-limit" => is_number(
            value
                .strip_suffix(['G', 'M', 'K', 'B', 'g', 'm', 'k', 'b'])
                .unwrap_or(value),
        ),
        _ => false,
    };
    if ok {
        Ok(())
    } else {
        Err(refusal(args, index, REASON_NOT_ALLOWED))
    }
}

/// ASCII digits only.
fn is_number(text: &str) -> bool {
    !text.is_empty() && text.bytes().all(|byte| byte.is_ascii_digit())
}

/// `[A-Za-z0-9][A-Za-z0-9+_@-]*`, the name of a USE flag.
fn is_use_flag(word: &str) -> bool {
    let start = |byte: u8| byte.is_ascii_alphanumeric();
    word.bytes().next().is_some_and(start)
        && word
            .bytes()
            .all(|byte| start(byte) || matches!(byte, b'+' | b'_' | b'@' | b'-'))
}
