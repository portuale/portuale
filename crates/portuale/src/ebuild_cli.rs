//! The `ebuild` command line: parsing, the per-command route and the
//! refusals that apply before anything runs. Pure: nothing here touches
//! the filesystem.
// Portage: bin/ebuild, doebuild.py

use crate::ebuild_merge;
use crate::ebuild_options::{self, Kind};
use crate::ebuild_package;
use crate::ebuild_phases::{self, ShellBackend};
use crate::ebuild_unmerge;

/// A parsed `ebuild <file> <command>...` invocation.
#[derive(Debug, PartialEq)]
pub(crate) struct Cli {
    pub(crate) ebuild_file: String,
    pub(crate) commands: Vec<String>,
    pub(crate) shell: ShellBackend,
    pub(crate) debug: bool,
    pub(crate) force: bool,
    pub(crate) skip_manifest: bool,
}

/// A refusal: the text to print on stderr and the exit code.
pub(crate) type Refusal = (String, u8);

/// How one command is carried out.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Route {
    Phase,
    Standalone,
    Merge,
    Qmerge,
    Unmerge,
    Package,
    Clean,
    Help,
    Instprep,
    Fetch,
    Fetchall,
    Nofetch,
    Digest,
    Refused(&'static str),
}

const RPM_REFUSAL: &str = "ebuild: rpm is not supported by portuale (no rpmbuild integration); use \"package\" for a binary package";
const DEPEND_REFUSAL: &str = "ebuild: depend is an internal command (Portage's own bin/ebuild cannot run it); use \"emerge --regen\" to write metadata";
const CLEANRM_REFUSAL: &str = "ebuild: cleanrm is not supported by portuale (prerm/postrm/unmerge keep no separate scratch directory); use \"clean\"";

/// The route of `cmd`, which must be one of `ebuild_options::COMMANDS`.
pub(crate) fn route(cmd: &str) -> Route {
    if ebuild_phases::is_phase_command(cmd) {
        return Route::Phase;
    }
    if ebuild_phases::is_standalone_phase_command(cmd) {
        return Route::Standalone;
    }
    if ebuild_merge::is_merge_command(cmd) {
        return Route::Merge;
    }
    if ebuild_merge::is_qmerge_command(cmd) {
        return Route::Qmerge;
    }
    if ebuild_unmerge::is_unmerge_command(cmd) {
        return Route::Unmerge;
    }
    if ebuild_package::is_package_command(cmd) {
        return Route::Package;
    }
    match cmd {
        "clean" => Route::Clean,
        "help" => Route::Help,
        "instprep" => Route::Instprep,
        "fetch" => Route::Fetch,
        "fetchall" => Route::Fetchall,
        "nofetch" => Route::Nofetch,
        "digest" | "manifest" => Route::Digest,
        "rpm" => Route::Refused(RPM_REFUSAL),
        "depend" => Route::Refused(DEPEND_REFUSAL),
        _ => Route::Refused(CLEANRM_REFUSAL),
    }
}

/// Whether the metadata and `REQUIRED_USE` gate applies to `cmd`. Portage
/// skips it for the commands that never need a buildable configuration.
// Portage: doebuild.py:1116-1146, 1959-1963
pub(crate) fn gate_applies(cmd: &str) -> bool {
    !matches!(
        cmd,
        "clean" | "cleanrm" | "help" | "digest" | "manifest" | "nofetch"
    )
}

/// Whether `cmd` works inside a per-package build directory. The others
/// need no `PORTAGE_TMPDIR` handling.
// Portage: doebuild.py:786-795
pub(crate) fn command_needs_builddir(cmd: &str) -> bool {
    !matches!(
        cmd,
        "clean"
            | "cleanrm"
            | "depend"
            | "digest"
            | "fetch"
            | "fetchall"
            | "help"
            | "manifest"
            | "nofetch"
    )
}

/// Whether the unsupported-EAPI refusal applies: every route that reaches
/// Portage's `doebuild_environment`. Unmerging a package with a corrupt
/// EAPI must keep working.
// Portage: doebuild.py:599-602
pub(crate) fn eapi_gate_applies(cmd: &str) -> bool {
    !matches!(route(cmd), Route::Unmerge | Route::Refused(_))
}

/// The environment variable carrying extra default `ebuild` options.
const DEFAULT_OPTS_ENV: &str = "EBUILD_DEFAULT_OPTS";

/// Prepends the `EBUILD_DEFAULT_OPTS` tokens before `argv`, split the way
/// Portage splits them; on repeats the explicit argv wins (it parses last).
/// A raw `--ignore-default-opts` drops the variable outright: Portage reads
/// the flag from the first parse only, so one inside the variable cannot
/// suppress itself. A variable-held `--version` is absorbed the same way:
/// Portage checks it between the two parses, so it never fires from the
/// variable. Single pass: the result is parsed once, never re-expanded.
// Portage: bin/ebuild (the two `parse_known_args` calls, version check
// between them)
pub(crate) fn prepend_default_opts(argv: &[String]) -> Vec<String> {
    let var = std::env::var(DEFAULT_OPTS_ENV).unwrap_or_default();
    prepend_default_opts_from(argv, &var)
}

/// The pure core of [`prepend_default_opts`]: `var` is the variable's raw
/// value, so tests pin the rule without touching the process environment.
fn prepend_default_opts_from(argv: &[String], var: &str) -> Vec<String> {
    if argv.iter().any(|arg| arg == "--ignore-default-opts") {
        return argv.to_vec();
    }
    let mut out: Vec<String> = split_default_opts(var)
        .into_iter()
        .filter(|token| token != "--version")
        .collect();
    out.extend(argv.iter().cloned());
    out
}

/// Splits `EBUILD_DEFAULT_OPTS` like POSIX shell words: blanks separate,
/// single quotes are literal, double quotes and backslash escape. An
/// unterminated quote consumes the rest (Portage would traceback; the stray
/// token then fails the normal refusal order instead).
fn split_default_opts(var: &str) -> Vec<String> {
    let mut words: Vec<String> = Vec::new();
    let mut current = String::new();
    let mut in_word = false;
    let mut chars = var.chars();
    while let Some(c) = chars.next() {
        match c {
            ' ' | '\t' | '\n' | '\r' => {
                if in_word {
                    words.push(std::mem::take(&mut current));
                    in_word = false;
                }
            }
            '\'' => {
                in_word = true;
                loop {
                    match chars.next() {
                        None | Some('\'') => break,
                        Some(c) => current.push(c),
                    }
                }
            }
            '"' => {
                in_word = true;
                loop {
                    match chars.next() {
                        None | Some('"') => break,
                        Some('\\') => match chars.next() {
                            Some(n) if matches!(n, '$' | '`' | '"' | '\\' | '\n') => {
                                current.push(n);
                            }
                            Some(n) => {
                                current.push('\\');
                                current.push(n);
                            }
                            None => current.push('\\'),
                        },
                        Some(c) => current.push(c),
                    }
                }
            }
            '\\' => {
                in_word = true;
                match chars.next() {
                    Some('\n') => {}
                    Some(n) => current.push(n),
                    None => current.push('\\'),
                }
            }
            _ => {
                in_word = true;
                current.push(c);
            }
        }
    }
    if in_word {
        words.push(current);
    }
    words
}

/// Parses `args` (without the program name) and refuses everything that
/// can be refused before a command runs, in this order: option, missing
/// arguments, unknown command, refused command, `config` exclusivity,
/// `--skip-manifest` with `digest`/`manifest`. Callers pass the
/// [`prepend_default_opts`] result, so environment defaults are included.
pub(crate) fn parse_cli(args: &[String]) -> Result<Cli, Refusal> {
    let mut cli = Cli {
        ebuild_file: String::new(),
        commands: Vec::new(),
        shell: ShellBackend::default(),
        debug: false,
        force: false,
        skip_manifest: false,
    };
    let mut have_file = false;
    let mut i = 0;
    while i < args.len() {
        let arg = args[i].as_str();
        if arg == "--shell" || arg.starts_with("--shell=") {
            let value = if let Some(v) = arg.strip_prefix("--shell=") {
                v
            } else if i + 1 < args.len() {
                i += 1;
                args[i].as_str()
            } else {
                return Err(("ebuild: option '--shell' requires a value".into(), 2));
            };
            cli.shell = match value {
                "brush" => ShellBackend::Brush,
                "bash" => ShellBackend::Bash,
                other => {
                    return Err((
                        format!("ebuild: --shell: {other:?} is not \"bash\" or \"brush\""),
                        1,
                    ));
                }
            };
        } else if arg.starts_with('-') {
            if arg == "--version" {
                return Err((
                    "ebuild: --version is not supported: portuale ebuild reports no Portage version"
                        .into(),
                    1,
                ));
            }
            match ebuild_options::lookup_option(arg) {
                Some(Kind::Value) => {
                    // `--opt=value` is inline; `--opt value` skips the next token.
                    if !arg.contains('=') && i + 1 < args.len() {
                        i += 1;
                    }
                }
                Some(Kind::Boolean) => match arg {
                    "--debug" => cli.debug = true,
                    "--force" => cli.force = true,
                    "--skip-manifest" => cli.skip_manifest = true,
                    _ => {}
                },
                None => return Err((format!("ebuild: unrecognized option {arg:?}"), 1)),
            }
        } else if !have_file {
            if !arg.ends_with(".ebuild") {
                return Err((format!("ebuild: {arg:?}: does not end with \".ebuild\""), 1));
            }
            cli.ebuild_file = arg.to_string();
            have_file = true;
        } else {
            cli.commands.push(arg.to_string());
        }
        i += 1;
    }
    if !have_file || cli.commands.is_empty() {
        return Err(("ebuild: missing required args".into(), 2));
    }
    validate_commands(&cli)?;
    Ok(cli)
}

/// The whole-list checks: nothing runs when any command is refused.
fn validate_commands(cli: &Cli) -> Result<(), Refusal> {
    for cmd in &cli.commands {
        if !ebuild_options::is_valid_command(cmd) {
            return Err((
                format!("ebuild: {cmd:?} is not one of the valid ebuild commands"),
                1,
            ));
        }
    }
    for cmd in &cli.commands {
        if let Route::Refused(text) = route(cmd) {
            return Err((text.to_string(), 1));
        }
    }
    // `config` configures an installed package: combined with build
    // phases it would run before the install it depends on.
    // Portage: bin/ebuild:216-220
    let combinable = |c: &str| matches!(c, "clean" | "digest" | "manifest");
    if cli.commands.iter().any(|c| c == "config")
        && cli.commands.iter().any(|c| c != "config" && !combinable(c))
    {
        return Err((
            "ebuild: \"config\" must not be called with any other phase".into(),
            1,
        ));
    }
    if cli.skip_manifest && cli.commands.iter().any(|c| route(c) == Route::Digest) {
        return Err((
            "ebuild: --skip-manifest has no meaning with digest/manifest; use --force to replace entries"
                .into(),
            1,
        ));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(strs: &[&str]) -> Vec<String> {
        strs.iter().map(|s| s.to_string()).collect()
    }

    fn refusal(strs: &[&str]) -> Refusal {
        parse_cli(&args(strs)).expect_err("must be refused")
    }

    fn with_var(var: &str, strs: &[&str]) -> Vec<String> {
        prepend_default_opts_from(&args(strs), var)
    }

    #[test]
    fn default_opts_are_prepended() {
        let argv = with_var("--force", &["foo-1.0.ebuild", "clean"]);
        assert_eq!(argv[0], "--force");
        assert!(parse_cli(&argv).unwrap().force);
        // Spaces split, quotes strip: both tokens take effect.
        let argv = with_var("--force \"--skip-manifest\"", &["foo-1.0.ebuild", "fetch"]);
        let cli = parse_cli(&argv).unwrap();
        assert!(cli.force && cli.skip_manifest);
        // An empty variable leaves the argv untouched.
        let plain = args(&["foo-1.0.ebuild", "clean"]);
        assert_eq!(prepend_default_opts_from(&plain, ""), plain);
        assert_eq!(prepend_default_opts_from(&plain, "   "), plain);
    }

    #[test]
    fn ignore_flag_drops_them() {
        let argv = with_var(
            "--force",
            &["--ignore-default-opts", "foo-1.0.ebuild", "fetch"],
        );
        assert!(!parse_cli(&argv).unwrap().force);
        // The flag is found anywhere in the raw argv, not just first.
        let argv = with_var(
            "--force",
            &["foo-1.0.ebuild", "--ignore-default-opts", "fetch"],
        );
        assert!(!parse_cli(&argv).unwrap().force);
    }

    #[test]
    fn explicit_opt_wins_over_default() {
        // Prepended, so the explicit argv parses last and wins.
        let argv = with_var(
            "--shell brush",
            &["--shell=bash", "foo-1.0.ebuild", "clean"],
        );
        assert_eq!(parse_cli(&argv).unwrap().shell, ShellBackend::Bash);
    }

    #[test]
    fn bad_default_opt_refused_by_name() {
        // D9 order kept: the option refusal fires before any
        // filename/command check, even for a variable-held token.
        let argv = with_var("--bogus-opt-xyz", &["foo-1.0.ebuild", "digest"]);
        let (text, code) = parse_cli(&argv).expect_err("a var-held bad option must be refused");
        assert_eq!(code, 1);
        assert!(text.contains("unrecognized option"), "{text}");
        assert!(text.contains("--bogus-opt-xyz"), "{text}");
    }

    #[test]
    fn default_opts_help_inside_variable_fires() {
        // Pins the beyond-S0 call: a variable-held --help fires, mirroring
        // ebuild::run (prepend, then the help check on the combined argv).
        // The local predicate must match ebuild::wants_help exactly.
        fn help_would_fire(argv: &[String]) -> bool {
            argv.iter().any(|arg| arg == "--help" || arg == "-h")
        }
        let argv = with_var("--help", &["foo-1.0.ebuild", "clean"]);
        assert!(help_would_fire(&argv));
        // Control: without the variable the same raw argv fires no help.
        let plain = args(&["foo-1.0.ebuild", "clean"]);
        let unvarred = prepend_default_opts_from(&plain, "");
        assert_eq!(unvarred, plain);
        assert!(!help_would_fire(&unvarred));
    }

    #[test]
    fn default_opts_never_reexpand() {
        // A variable-held --version never fires; --version stays decided
        // by the outer argv alone (Portage checks it between its parses).
        let argv = with_var("--version", &["foo-1.0.ebuild", "clean"]);
        assert_eq!(parse_cli(&argv).unwrap().commands, ["clean"]);
        // A variable-held --ignore-default-opts does not self-suppress:
        // the drop decision reads the raw argv only.
        let argv = with_var(
            "--ignore-default-opts --skip-manifest",
            &["foo-1.0.ebuild", "fetch"],
        );
        assert!(parse_cli(&argv).unwrap().skip_manifest);
        // The real entry reads the variable once and parses the combined
        // argv once: no recursion, so setting the variable twice cannot
        // double-expand.
        static ENV_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());
        let _guard = ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let saved = std::env::var("EBUILD_DEFAULT_OPTS").ok();
        // SAFETY: env mutation is unsafe on edition 2024; this serial
        // test scopes every write behind `ENV_LOCK` (held by `_guard`)
        // and restores the previous value before returning.
        unsafe {
            std::env::set_var("EBUILD_DEFAULT_OPTS", "--force");
        }
        let argv = prepend_default_opts(&args(&["foo-1.0.ebuild", "clean"]));
        assert!(parse_cli(&argv).unwrap().force);
        let argv =
            prepend_default_opts(&args(&["--ignore-default-opts", "foo-1.0.ebuild", "clean"]));
        assert!(!parse_cli(&argv).unwrap().force);
        unsafe {
            match saved {
                Some(v) => std::env::set_var("EBUILD_DEFAULT_OPTS", v),
                None => std::env::remove_var("EBUILD_DEFAULT_OPTS"),
            }
        }
    }

    #[test]
    fn accepts_multiple_commands_in_order() {
        let cli = parse_cli(&args(&["foo-1.0.ebuild", "clean", "compile", "install"])).unwrap();
        assert_eq!(cli.commands, ["clean", "compile", "install"]);
    }

    #[test]
    fn accepts_a_boolean_option_and_records_force() {
        let cli = parse_cli(&args(&["--force", "foo-1.0.ebuild", "clean"])).unwrap();
        assert!(cli.force && !cli.skip_manifest);
    }

    #[test]
    fn accepts_a_value_option_without_misreading_its_value() {
        let cli = parse_cli(&args(&["--color", "y", "foo-1.0.ebuild", "clean"])).unwrap();
        assert_eq!(cli.ebuild_file, "foo-1.0.ebuild");
        let cli = parse_cli(&args(&["--color=y", "foo-1.0.ebuild", "clean"])).unwrap();
        assert_eq!(cli.commands, ["clean"]);
    }

    #[test]
    fn accepts_shell_bash_and_shell_brush() {
        let cli = parse_cli(&args(&["--shell", "brush", "foo-1.0.ebuild", "clean"])).unwrap();
        assert_eq!(cli.shell, ShellBackend::Brush);
        let cli = parse_cli(&args(&["--shell=bash", "foo-1.0.ebuild", "clean"])).unwrap();
        assert_eq!(cli.shell, ShellBackend::Bash);
    }

    #[test]
    fn rejects_an_invalid_or_missing_shell_value() {
        assert_eq!(refusal(&["--shell", "zsh", "foo-1.0.ebuild", "clean"]).1, 1);
        assert_eq!(refusal(&["--shell"]).1, 2);
    }

    #[test]
    fn rejects_an_unrecognized_option() {
        assert_eq!(
            refusal(&["--not-a-real-option", "foo-1.0.ebuild", "clean"]).1,
            1
        );
    }

    #[test]
    fn rejects_a_filename_not_ending_in_dot_ebuild() {
        assert_eq!(refusal(&["foo-1.0.tar.gz", "merge"]).1, 1);
    }

    #[test]
    fn rejects_an_unrecognized_command() {
        assert_eq!(refusal(&["foo-1.0.ebuild", "not-a-real-phase"]).1, 1);
    }

    #[test]
    fn rejects_missing_file_or_command() {
        assert_eq!(refusal(&[]).1, 2);
        assert_eq!(refusal(&["foo-1.0.ebuild"]).1, 2);
    }

    #[test]
    fn version_is_refused_by_name() {
        let (text, code) = refusal(&["--version", "foo-1.0.ebuild", "clean"]);
        assert_eq!(code, 1);
        assert!(text.starts_with("ebuild: --version is not supported"));
    }

    #[test]
    fn rpm_is_refused_by_name() {
        assert_eq!(
            refusal(&["foo-1.0.ebuild", "rpm"]),
            (RPM_REFUSAL.to_string(), 1)
        );
    }

    #[test]
    fn depend_is_refused_by_name() {
        assert_eq!(
            refusal(&["foo-1.0.ebuild", "depend"]),
            (DEPEND_REFUSAL.to_string(), 1)
        );
    }

    #[test]
    fn cleanrm_is_refused_by_name() {
        assert_eq!(
            refusal(&["foo-1.0.ebuild", "cleanrm"]),
            (CLEANRM_REFUSAL.to_string(), 1)
        );
    }

    #[test]
    fn one_refused_command_refuses_the_whole_list() {
        assert_eq!(
            refusal(&["foo-1.0.ebuild", "compile", "rpm"]).0,
            RPM_REFUSAL
        );
    }

    #[test]
    fn config_refuses_other_phases() {
        assert_eq!(
            refusal(&["foo-1.0.ebuild", "config", "compile"]).0,
            "ebuild: \"config\" must not be called with any other phase"
        );
    }

    #[test]
    fn config_allows_clean_digest_manifest() {
        for other in ["clean", "digest", "manifest"] {
            parse_cli(&args(&["foo-1.0.ebuild", "config", other])).unwrap();
        }
    }

    #[test]
    fn skip_manifest_with_digest_is_refused() {
        let (text, code) = refusal(&["--skip-manifest", "foo-1.0.ebuild", "manifest"]);
        assert_eq!(code, 1);
        assert!(text.contains("--skip-manifest has no meaning"));
        parse_cli(&args(&["--skip-manifest", "foo-1.0.ebuild", "fetch"])).unwrap();
    }

    #[test]
    fn force_is_ignored_for_other_commands() {
        let cli = parse_cli(&args(&["--force", "foo-1.0.ebuild", "compile"])).unwrap();
        assert!(cli.force);
        assert_eq!(route("compile"), Route::Phase);
    }

    #[test]
    fn refusal_order_is_pinned() {
        // Option before command, unknown command before refused command,
        // refused command before `config` exclusivity and `--skip-manifest`.
        assert!(
            refusal(&["--version", "x-1.ebuild", "bogus"])
                .0
                .contains("--version")
        );
        assert!(
            refusal(&["x-1.ebuild", "bogus", "rpm"])
                .0
                .contains("not one of the valid")
        );
        assert_eq!(
            refusal(&["x-1.ebuild", "config", "compile", "rpm"]).0,
            RPM_REFUSAL
        );
        assert_eq!(
            refusal(&["--skip-manifest", "x-1.ebuild", "digest", "rpm"]).0,
            RPM_REFUSAL
        );
        assert!(
            refusal(&[
                "--skip-manifest",
                "x-1.ebuild",
                "config",
                "compile",
                "digest"
            ])
            .0
            .contains("\"config\"")
        );
    }

    #[test]
    fn gate_applies_matches_portage_exemptions() {
        for cmd in ["clean", "cleanrm", "help", "digest", "manifest", "nofetch"] {
            assert!(!gate_applies(cmd), "{cmd}");
        }
        for cmd in ["fetch", "fetchall", "compile", "prerm", "merge", "instprep"] {
            assert!(gate_applies(cmd), "{cmd}");
        }
    }

    #[test]
    fn builddir_exemptions_match_portage() {
        for cmd in [
            "clean", "cleanrm", "depend", "digest", "fetch", "fetchall", "help", "manifest",
            "nofetch",
        ] {
            assert!(!command_needs_builddir(cmd), "{cmd}");
        }
        for cmd in ["compile", "prerm", "merge", "instprep", "unmerge"] {
            assert!(command_needs_builddir(cmd), "{cmd}");
        }
    }

    #[test]
    fn unsupported_eapi_gate_covers_every_runnable_route() {
        for cmd in ebuild_options::COMMANDS {
            let expected = !matches!(route(cmd), Route::Unmerge | Route::Refused(_));
            assert_eq!(eapi_gate_applies(cmd), expected, "{cmd}");
        }
        assert!(eapi_gate_applies("fetch") && eapi_gate_applies("digest"));
        assert!(!eapi_gate_applies("unmerge") && !eapi_gate_applies("rpm"));
    }
}
