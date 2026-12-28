//! Who may talk to the agent, and what a `run` request may execute.
//!
//! [`Authorizer`] is the peer check for the Unix socket. Its associated
//! [`Authorizer::Peer`] is whatever the transport can observe about a
//! connection before reading a request; [`UnixPeerAuthorizer`] uses
//! `SO_PEERCRED`. v0 admits a Unix peer when its **uid is 0** or its
//! **effective gid is `ponte`**, resolved once at start. `SO_PEERCRED` exposes
//! only the peer's effective gid, not its supplementary groups, so a non-root
//! client must have `ponte` as its effective gid (the ponte service's `User=`
//! and `Group=`, or `sg ponte`). When the group cannot be resolved only root is
//! admitted.
//!
//! The TCP transport has no `Authorizer`: the mutual-TLS handshake is the
//! authorization. A peer without a client certificate signed by the configured
//! CA never gets past the handshake, so no request from it is read.
//!
//! [`Validator`] is the argv check for `run`. [`AllowlistValidator`] parses
//! the request with the shared `emerge` parser and applies a closed allowlist
//! per applet and job class, so an admitted peer can only ask for the command
//! the agent was built to run. When the administrator enables it, the same
//! validator also admits one root-shell vector, `<EPREFIX>/bin/bash -l`.

use std::ffi::{CString, OsStr};
use std::path::{Path, PathBuf};

use portuale_agent_proto::{InvalidArg, RunRequest, Validated, rule_name, validate_argv};
use tokio::net::UnixStream;

use crate::allowlist_file::RuleSet;

/// Why a config update is refused without the flag.
const REASON_NEEDS_ROOT_SHELL: &str = "needs --allow-root-shell: its editor key is a root shell";
/// Why `profile set` is refused without the flag.
const REASON_PROFILE_SET: &str = "needs --allow-root-shell: the profile decides what root builds";
/// The refusal for a class or option the allowlist file removed.
const REASON_DISABLED_BY_FILE: &str = "disabled by the allowlist file";

/// Decides whether a newly accepted peer may send requests.
///
/// `Peer` is the transport's view of the connection. Only the Unix server uses
/// this trait, with [`UnixStream`]; the TLS server is authorized by its
/// handshake and has no `Authorizer`.
pub trait Authorizer: Send + Sync + 'static {
    /// What the transport knows about the peer when the connection is accepted.
    type Peer;

    /// Admit the peer, or return the reason it is refused.
    fn authorize(&self, peer: &Self::Peer) -> Result<(), String>;
}

/// Checks a `run` request's argument vector before anything is executed.
pub trait Validator: Send + Sync + 'static {
    /// Accept the request, or name the token the allowlist refuses.
    fn validate(&self, request: &RunRequest) -> Result<(), InvalidArg>;

    /// Whether this validator applies the closed argv allowlist.
    ///
    /// The TCP listener refuses to start unless this is true, so a validator
    /// that accepts every request can never back a network listener.
    fn is_allowlist(&self) -> bool {
        false
    }

    /// Whether an accepted request writes the root-shell audit line.
    ///
    /// Defaults to false, so validators that never admit a root shell need no
    /// method of their own. The server uses it for the audit line.
    fn is_root_shell(&self, _request: &RunRequest) -> bool {
        false
    }
}

/// Checks a request with the shared parser and the closed allowlist.
///
/// The program words at the front of the request's `argv` are split off first;
/// [`InvalidArg::index`] comes back relative to the request's `argv`. A
/// program is accepted only from the agent's own bin directory, so a peer
/// cannot point a job at a script it owns.
#[derive(Clone, Debug)]
pub struct AllowlistValidator {
    /// The lexically normalised trusted bin directory, or `""` if it cannot
    /// be one.
    bin_dir: String,
    /// The root shell program `<EPREFIX>/bin/bash`, or `None` when the
    /// validator was built without a checked prefix.
    root_shell_program: Option<String>,
    /// Whether the root shell was enabled on the command line.
    root_shell: bool,
    /// The rows and options the built-in allowlist keeps.
    rules: RuleSet,
}

impl Default for AllowlistValidator {
    /// Refuse every job when `EPREFIX` is bad, so a test or a caller that did
    /// not go through the startup check cannot run against a relative prefix.
    fn default() -> Self {
        Self::from_env().unwrap_or_else(|_| Self::with_bin_dir(""))
    }
}

impl AllowlistValidator {
    /// Build the validator from the agent's `EPREFIX`.
    ///
    /// # Errors
    ///
    /// Returns the [`checked_eprefix`] error when `EPREFIX` is relative.
    pub fn from_env() -> Result<Self, String> {
        let prefix = checked_eprefix(std::env::var_os("EPREFIX").as_deref())?;
        Ok(Self::with_prefix(prefix))
    }

    /// Build a validator for a checked `EPREFIX`.
    ///
    /// The trusted programs live in `<prefix>/usr/bin`; the root shell, when
    /// enabled, is `<prefix>/bin/bash`. The prefix is kept apart from the bin
    /// directory because the root shell is not in it.
    #[must_use]
    pub fn with_prefix(prefix: impl AsRef<Path>) -> Self {
        let prefix = prefix.as_ref();
        let mut validator = Self::with_bin_dir(prefix.join("usr/bin"));
        validator.root_shell_program =
            lexical_normalize(&prefix.join("bin/bash").to_string_lossy());
        validator
    }

    /// Build a validator whose trusted programs live in `bin_dir`.
    ///
    /// Tests use this to model an `EPREFIX` tree; the default reads the
    /// agent's own environment. A validator built this way has no root shell
    /// path, so enabling one there still refuses every program.
    pub fn with_bin_dir(bin_dir: impl Into<PathBuf>) -> Self {
        let text = bin_dir.into().to_string_lossy().into_owned();
        Self {
            bin_dir: lexical_normalize(&text).unwrap_or_default(),
            root_shell_program: None,
            root_shell: false,
            rules: RuleSet::built_in(),
        }
    }

    /// Admit the one root-shell vector, `<EPREFIX>/bin/bash -l`.
    ///
    /// The flag is the only consent: the allowlist file cannot turn it on, and
    /// the request cannot add a word.
    #[must_use]
    pub fn with_root_shell(mut self, enabled: bool) -> Self {
        self.root_shell = enabled;
        self
    }

    /// Keep only `rules`, which a file may have narrowed.
    #[must_use]
    pub fn with_rules(mut self, rules: RuleSet) -> Self {
        self.rules = rules;
        self
    }

    /// Apply the kept rows and the options each row keeps.
    fn check_rules(
        &self,
        request: &RunRequest,
        validated: &Validated,
        program_words: usize,
    ) -> Result<(), InvalidArg> {
        let rule = rule_name(validated.class);
        if !self.rules.keeps(rule) {
            return Err(InvalidArg {
                index: 0,
                token: request.argv.first().cloned().unwrap_or_default(),
                reason: REASON_DISABLED_BY_FILE.to_owned(),
            });
        }
        for option in &validated.options {
            if self.rules.keeps_option(rule, &option.long) == Some(false) {
                let index = option.index + program_words;
                return Err(InvalidArg {
                    index,
                    token: request
                        .argv
                        .get(index)
                        .cloned()
                        .unwrap_or_else(|| option.long.clone()),
                    reason: REASON_DISABLED_BY_FILE.to_owned(),
                });
            }
        }
        Ok(())
    }
}

impl AllowlistValidator {
    /// Whether the job writes the audit line: `dispatch-conf`, `etc-update`
    /// or `profile set`.
    fn runs_audited_applet(&self, request: &RunRequest) -> bool {
        split_program(&request.argv, &self.bin_dir).is_ok_and(|(applet, program_words)| {
            is_config_update(applet) || is_profile_set(applet, &request.argv[program_words..])
        })
    }
}

/// Whether the words ask `profile` to change the profile.
fn is_profile_set(applet: &str, args: &[String]) -> bool {
    applet == "profile" && args.first().is_some_and(|word| word == "set")
}

/// Whether the applet is one of the two config-file update programs.
fn is_config_update(applet: &str) -> bool {
    matches!(applet, "dispatch-conf" | "etc-update")
}

/// The trusted `EPREFIX` root: `/` when unset or empty, and the lexically
/// normalised absolute path otherwise.
///
/// # Errors
///
/// A relative prefix is refused, naming `EPREFIX`: it would resolve against
/// the directory a job runs in instead of naming the agent's own tree.
pub fn checked_eprefix(eprefix: Option<&OsStr>) -> Result<PathBuf, String> {
    let Some(prefix) = eprefix.filter(|value| !value.is_empty()) else {
        return Ok(PathBuf::from("/"));
    };
    let text = prefix.to_string_lossy();
    lexical_normalize(&text)
        .map(PathBuf::from)
        .ok_or_else(|| format!("EPREFIX must be an absolute path, not {text}"))
}

impl Validator for AllowlistValidator {
    fn is_allowlist(&self) -> bool {
        true
    }

    fn is_root_shell(&self, request: &RunRequest) -> bool {
        self.root_shell
            && (self
                .root_shell_program
                .as_deref()
                .is_some_and(|program| is_root_shell_argv(request, program))
                || self.runs_audited_applet(request))
    }

    fn validate(&self, request: &RunRequest) -> Result<(), InvalidArg> {
        // The fixed vector is checked before `split_program`: the root shell is
        // not in the trusted bin directory, so the normal path would refuse it
        // at the program word even when the administrator asked for it.
        if self.root_shell
            && let Some(program) = self.root_shell_program.as_deref()
            && names_program(request, program)
        {
            return check_root_shell_argv(request, program);
        }
        let (applet, program_words) = split_program(&request.argv, &self.bin_dir)?;
        if !self.root_shell && is_config_update(applet) {
            return Err(InvalidArg {
                index: 0,
                token: request.argv.first().cloned().unwrap_or_default(),
                reason: REASON_NEEDS_ROOT_SHELL.to_owned(),
            });
        }
        let args = &request.argv[program_words..];
        if !self.root_shell && is_profile_set(applet, args) {
            return Err(InvalidArg {
                index: 0,
                token: request.argv.first().cloned().unwrap_or_default(),
                reason: REASON_PROFILE_SET.to_owned(),
            });
        }
        let user_extra: Vec<usize> = request
            .user_extra
            .as_deref()
            .unwrap_or_default()
            .iter()
            .filter_map(|index| index.checked_sub(program_words))
            .filter(|index| *index < args.len())
            .collect();
        validate_argv(applet, args, &user_extra)
            .map_err(|refused| shifted(refused, program_words, request.argv.len()))
            .and_then(|validated| self.check_rules(request, &validated, program_words))
    }
}

/// Whether the request's program word is `program`, compared lexically.
fn names_program(request: &RunRequest, program: &str) -> bool {
    let word = request.argv.first().map(String::as_str).unwrap_or("");
    lexical_normalize(word).as_deref() == Some(program)
}

/// Whether the request is exactly the root shell vector `[program, "-l"]`.
fn is_root_shell_argv(request: &RunRequest, program: &str) -> bool {
    request.argv.len() == 2 && request.argv[1] == "-l" && names_program(request, program)
}

/// Accept exactly `[program, "-l"]`; refuse every other word at its index.
fn check_root_shell_argv(request: &RunRequest, program: &str) -> Result<(), InvalidArg> {
    let refused = |index: usize| InvalidArg {
        index,
        token: request
            .argv
            .get(index)
            .cloned()
            .unwrap_or_else(|| program.to_owned()),
        reason: "the root shell takes only -l".to_owned(),
    };
    match request.argv.get(1).map(String::as_str) {
        None => Err(refused(0)),
        Some("-l") if request.argv.len() == 2 => Ok(()),
        Some("-l") => Err(refused(2)),
        Some(_) => Err(refused(1)),
    }
}

/// Move a refusal from the words after the program to the request's `argv`.
fn shifted(mut refused: InvalidArg, program_words: usize, argv_len: usize) -> InvalidArg {
    let last = argv_len.saturating_sub(1);
    refused.index = (refused.index + program_words).min(last);
    refused
}

/// The applet name and the number of program words at the front of `argv`.
///
/// `bin_dir` is already lexically normalised; comparison is lexical, never
/// through the filesystem, because the program may not exist at validation
/// time.
fn split_program(argv: &[String], bin_dir: &str) -> Result<(&'static str, usize), InvalidArg> {
    let program = argv.first().map(String::as_str).unwrap_or("");
    let refused = || InvalidArg {
        index: 0,
        token: program.to_owned(),
        reason: "program not allowed".to_owned(),
    };
    let Some(normalized) = lexical_normalize(program) else {
        return Err(refused());
    };
    let at = |name: &str| bin_program(bin_dir, name);
    if normalized == at("emerge") {
        Ok(("emerge", 1))
    } else if normalized == at("mrg") {
        Ok(("mrg", 1))
    } else if normalized == at("portuale") {
        if argv.get(1).map(String::as_str) == Some("emerge") {
            Ok(("emerge", 2))
        } else if argv.get(1).map(String::as_str) == Some("mrg") {
            Ok(("mrg", 2))
        } else {
            Err(refused())
        }
    } else if normalized == at("sestante") {
        match argv.get(1).map(String::as_str) {
            Some("revdep-rebuild") => Ok(("revdep-rebuild", 2)),
            Some("qcheck") => Ok(("qcheck", 2)),
            Some("dispatch-conf") => Ok(("dispatch-conf", 2)),
            Some("etc-update") => Ok(("etc-update", 2)),
            Some("euse") => Ok(("euse", 2)),
            Some("eix-update") => Ok(("eix-update", 2)),
            Some("eclean-pkg") => Ok(("eclean-pkg", 2)),
            Some("eclean-dist") => Ok(("eclean-dist", 2)),
            Some("profile") => Ok(("profile", 2)),
            _ => Err(refused()),
        }
    } else if normalized == at("revdep-rebuild") {
        Ok(("revdep-rebuild", 1))
    } else if normalized == at("qcheck") {
        Ok(("qcheck", 1))
    } else if normalized == at("dispatch-conf") {
        Ok(("dispatch-conf", 1))
    } else if normalized == at("etc-update") {
        Ok(("etc-update", 1))
    } else if normalized == at("euse") {
        Ok(("euse", 1))
    } else if normalized == at("eix-update") {
        Ok(("eix-update", 1))
    } else if normalized == at("eclean-pkg") {
        Ok(("eclean-pkg", 1))
    } else if normalized == at("eclean-dist") {
        Ok(("eclean-dist", 1))
    } else if normalized == at("profile") {
        Ok(("profile", 1))
    } else {
        Err(refused())
    }
}

/// The lexical form of an absolute path, or `None` when it is relative.
///
/// Collapses `.`, `..` and duplicate slashes without touching the filesystem.
fn lexical_normalize(path: &str) -> Option<String> {
    if !path.starts_with('/') {
        return None;
    }
    let mut parts: Vec<&str> = Vec::new();
    for part in path.split('/') {
        match part {
            "" | "." => {}
            ".." => {
                parts.pop();
            }
            other => parts.push(other),
        }
    }
    Some(format!("/{}", parts.join("/")))
}

/// One trusted program path, given a normalised bin directory.
fn bin_program(bin_dir: &str, name: &str) -> String {
    if bin_dir.is_empty() {
        String::new()
    } else if bin_dir == "/" {
        format!("/{name}")
    } else {
        format!("{bin_dir}/{name}")
    }
}

/// Accepts every argument vector. Tests of the socket and runner use it.
#[cfg(test)]
#[derive(Clone, Copy, Debug, Default)]
pub struct PermissiveValidator;

#[cfg(test)]
impl Validator for PermissiveValidator {
    fn is_allowlist(&self) -> bool {
        false
    }

    fn validate(&self, _request: &RunRequest) -> Result<(), InvalidArg> {
        Ok(())
    }
}

/// Admits a Unix peer that is root or whose effective group is the one
/// resolved at start.
///
/// The group is either a name looked up with `getgrnam` or, when the spec is
/// all digits, a gid used as given (tests run without a `ponte` group). A spec
/// that names no group admits only root and says so once, when it is
/// constructed.
pub struct UnixPeerAuthorizer {
    /// The admitted gid, or `None` when the group does not exist.
    group: Option<u32>,
    /// The group the constructor was given, for the refusal message.
    group_spec: String,
}

impl UnixPeerAuthorizer {
    /// Resolve `spec` as a group name or a numeric gid.
    pub fn new(spec: &str) -> Self {
        let group = match spec.parse::<u32>() {
            Ok(gid) => Some(gid),
            Err(_) => group_gid(spec),
        };
        if group.is_none() {
            eprintln!("portuale-agent: group {spec} does not exist; only root is admitted");
        }
        Self {
            group,
            group_spec: spec.to_owned(),
        }
    }
}

impl Authorizer for UnixPeerAuthorizer {
    type Peer = UnixStream;

    fn authorize(&self, peer: &UnixStream) -> Result<(), String> {
        match peer.peer_cred() {
            Ok(credentials) if admitted(credentials.uid(), credentials.gid(), self.group) => Ok(()),
            Ok(credentials) => Err(match self.group {
                Some(_) => format!(
                    "peer uid {} gid {} is neither root nor group {}",
                    credentials.uid(),
                    credentials.gid(),
                    self.group_spec
                ),
                None => format!(
                    "peer uid {} is not root and group {} does not exist",
                    credentials.uid(),
                    self.group_spec
                ),
            }),
            Err(error) => Err(format!("cannot read the peer's credentials: {error}")),
        }
    }
}

/// Whether a peer's effective credentials may use the socket.
///
/// Root is always admitted; everyone else needs `group` as the effective gid,
/// because `SO_PEERCRED` does not report supplementary groups.
fn admitted(uid: u32, gid: u32, group: Option<u32>) -> bool {
    uid == 0 || group == Some(gid)
}

/// The gid of `name`, or `None` when no such group exists.
fn group_gid(name: &str) -> Option<u32> {
    let name = CString::new(name).ok()?;
    // SAFETY: `name` is a valid NUL-terminated string; `entry`, the scratch
    // buffer and `result` stay alive for the call.
    unsafe {
        let mut entry: libc::group = std::mem::zeroed();
        let mut result: *mut libc::group = std::ptr::null_mut();
        let mut bufsize = libc::sysconf(libc::_SC_GETGR_R_SIZE_MAX);
        if bufsize <= 0 {
            bufsize = 16384;
        }
        let mut buffer = vec![0u8; bufsize as usize];
        let code = libc::getgrnam_r(
            name.as_ptr(),
            &mut entry,
            buffer.as_mut_ptr() as *mut libc::c_char,
            buffer.len(),
            &mut result,
        );
        if code == 0 && !result.is_null() {
            Some((*result).gr_gid)
        } else {
            None
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{AllowlistValidator, Validator, admitted, checked_eprefix, lexical_normalize};

    use std::ffi::OsStr;
    use std::io::Write;
    use std::os::unix::fs::PermissionsExt;
    use std::path::PathBuf;

    use portuale_agent_proto::RunRequest;

    use crate::allowlist_file::{self, RuleSet};

    const PONTE: u32 = 556;

    /// A short-lived rule file with the test user as owner.
    struct RuleFile {
        path: PathBuf,
    }

    impl RuleFile {
        fn new(name: &str, text: &str) -> Self {
            let path = std::env::temp_dir().join(format!(
                "portuale-agent-auth-rules-{}-{name}",
                std::process::id()
            ));
            let mut file = std::fs::File::create(&path).unwrap();
            file.write_all(text.as_bytes()).unwrap();
            std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o644)).unwrap();
            Self { path }
        }
    }

    impl Drop for RuleFile {
        fn drop(&mut self) {
            let _ = std::fs::remove_file(&self.path);
        }
    }

    fn rules(name: &str, text: &str) -> RuleSet {
        let file = RuleFile::new(name, text);
        // SAFETY: `geteuid` takes no arguments and always succeeds.
        allowlist_file::load(&file.path, unsafe { libc::geteuid() }).unwrap()
    }

    fn validator() -> AllowlistValidator {
        AllowlistValidator::with_bin_dir("/usr/bin")
    }

    fn request(argv: &[&str], user_extra: Option<Vec<usize>>) -> RunRequest {
        RunRequest {
            argv: argv.iter().map(|word| (*word).to_owned()).collect(),
            user_extra,
            cols: 160,
            rows: 48,
            env_allow: None,
        }
    }

    /// The reported index is the request's `argv` position, not the position
    /// inside the words after the program.
    #[test]
    fn index_counts_from_args_not_argv() {
        let refused = validator()
            .validate(&request(
                &[
                    "/usr/bin/portuale",
                    "emerge",
                    "-p",
                    "--frobnicate",
                    "sys-apps/portage",
                ],
                None,
            ))
            .unwrap_err();
        assert_eq!(refused.index, 3);
        assert_eq!(refused.token, "--frobnicate");

        let refused = validator()
            .validate(&request(
                &["/usr/bin/emerge", "-p", "--frobnicate", "sys-apps/portage"],
                None,
            ))
            .unwrap_err();
        assert_eq!(refused.index, 2);
        assert_eq!(refused.token, "--frobnicate");
    }

    /// A user token keeps its index after the program words are shifted away.
    #[test]
    fn user_extra_is_shifted_with_the_program_words() {
        let refused = validator()
            .validate(&request(
                &[
                    "/usr/bin/portuale",
                    "emerge",
                    "-p",
                    "--sync",
                    "sys-apps/portage",
                ],
                Some(vec![3]),
            ))
            .unwrap_err();
        assert_eq!(refused.index, 3);
        assert_eq!(refused.token, "--sync");
        assert_eq!(refused.reason, "changes the command");
    }

    /// The program word itself is checked before the arguments.
    #[test]
    fn refuses_a_program_that_is_not_the_agent_s() {
        for program in [
            "/bin/sh",
            "/tmp/evil/emerge",
            "/usr/bin/../tmp/evil/emerge",
            "/usr/local/bin/emerge",
            "emerge",
            "./emerge",
        ] {
            let refused = validator()
                .validate(&request(&[program, "sys-apps/portage"], None))
                .unwrap_err();
            assert_eq!(refused.index, 0, "{program}");
            assert_eq!(refused.token, program, "{program}");
            assert_eq!(refused.reason, "program not allowed", "{program}");
        }
    }

    /// The `mrg` program path is checked like `emerge`'s: only the agent's
    /// own bin directory admits it.
    #[test]
    fn refuses_an_mrg_program_outside_the_trusted_bin_directory() {
        validator()
            .validate(&request(
                &[
                    "/usr/bin/mrg",
                    "--getbinpkgonly",
                    "--remote-hostname",
                    "localtest",
                ],
                None,
            ))
            .unwrap();
        for program in ["mrg", "./mrg", "/tmp/evil/mrg"] {
            let refused = validator()
                .validate(&request(&[program, "--getbinpkgonly"], None))
                .unwrap_err();
            assert_eq!(refused.index, 0, "{program}");
            assert_eq!(refused.token, program, "{program}");
            assert_eq!(refused.reason, "program not allowed", "{program}");
        }
    }

    /// Lexical normalisation, not the filesystem, decides the trusted path.
    #[test]
    fn program_paths_are_normalised_lexically() {
        assert_eq!(
            lexical_normalize("/usr/bin/./emerge").as_deref(),
            Some("/usr/bin/emerge")
        );
        assert_eq!(
            lexical_normalize("//usr///bin//emerge").as_deref(),
            Some("/usr/bin/emerge")
        );
        assert_eq!(
            lexical_normalize("/usr/bin/../tmp/evil/emerge").as_deref(),
            Some("/usr/tmp/evil/emerge")
        );
        assert_eq!(lexical_normalize("emerge"), None);
        assert_eq!(lexical_normalize(""), None);

        for program in ["/usr/bin/./emerge", "//usr///bin//emerge"] {
            validator()
                .validate(&request(&[program, "-p", "@world"], None))
                .unwrap_or_else(|error| panic!("{program}: {error:?}"));
        }
    }

    /// The program must come from the agent's own bin directory, including an
    /// `EPREFIX` tree.
    #[test]
    fn accepts_programs_only_from_the_trusted_bin_directory() {
        let prefixed = AllowlistValidator::with_bin_dir("/prefix/usr/bin");
        prefixed
            .validate(&request(
                &["/prefix/usr/bin/portuale", "emerge", "-puDN", "@world"],
                None,
            ))
            .unwrap();
        prefixed
            .validate(&request(&["/prefix/usr/bin/qcheck", "-q"], None))
            .unwrap();
        let refused = prefixed
            .validate(&request(&["/usr/bin/emerge", "-p", "@world"], None))
            .unwrap_err();
        assert_eq!(refused.reason, "program not allowed");
    }

    /// The root shell is off by default: its fixed vector is refused at the
    /// program word like any other unknown path.
    #[test]
    fn root_shell_without_the_flag_is_not_allowed() {
        let validator = AllowlistValidator::with_prefix("/prefix");
        let shell = request(&["/prefix/bin/bash", "-l"], None);
        assert!(!validator.is_root_shell(&shell));
        let refused = validator.validate(&shell).unwrap_err();
        assert_eq!(refused.index, 0);
        assert_eq!(refused.token, "/prefix/bin/bash");
        assert_eq!(refused.reason, "program not allowed");
    }

    /// With the flag the root shell is one fixed vector; every other word is
    /// refused at its own index.
    #[test]
    fn root_shell_argv_is_fixed() {
        let validator = AllowlistValidator::with_prefix("/prefix").with_root_shell(true);
        let shell = request(&["/prefix/bin/bash", "-l"], None);
        validator.validate(&shell).unwrap();
        assert!(validator.is_root_shell(&shell));
        assert!(!validator.is_root_shell(&request(&["/prefix/bin/bash", "-c", "id"], None)));

        // The trusted path is compared lexically, like every program path.
        validator
            .validate(&request(&["//prefix//bin/bash", "-l"], None))
            .unwrap();

        for (argv, index) in [
            (vec!["/prefix/bin/bash", "-c", "id"], 1),
            (vec!["/prefix/bin/sh", "-l"], 0),
            (vec!["/prefix/bin/bash", "-l", "x"], 2),
            (vec!["/prefix/bin/bash"], 0),
        ] {
            let refused = validator.validate(&request(&argv, None)).unwrap_err();
            assert_eq!(refused.index, index, "{argv:?}");
            assert_eq!(refused.token, argv[index], "{argv:?}");
        }
    }

    /// The allowed forms pass through the real entry point.
    #[test]
    fn allowlist_validator_accepts_an_allowed_job() {
        validator()
            .validate(&request(
                &["/usr/bin/portuale", "emerge", "-puDN", "@world"],
                None,
            ))
            .unwrap();
        validator()
            .validate(&request(&["/usr/bin/sestante", "qcheck", "-q"], None))
            .unwrap();
        validator()
            .validate(&request(&["/usr/bin/emerge", "-p", "@world"], None))
            .unwrap();
    }

    /// The positive twin of the captured refusal in `LLM/evidence/02.995`:
    /// config updates are admitted as `sestante` applets, and only without a
    /// config directory.
    #[test]
    fn allowlist_validator_admits_the_config_update_applets() {
        let validator = validator().with_root_shell(true);
        for argv in [
            ["/usr/bin/sestante", "dispatch-conf", "--auto"].as_slice(),
            &["/usr/bin/sestante", "dispatch-conf", "--answers", "u"],
            &["/usr/bin/sestante", "etc-update", "--automode", "-5"],
            &["/usr/bin/etc-update", "-p"],
        ] {
            validator.validate(&request(argv, None)).unwrap();
        }
        let refused = validator
            .validate(&request(
                &["/usr/bin/sestante", "dispatch-conf", "/etc/portage"],
                None,
            ))
            .unwrap_err();
        assert_eq!(refused.index, 2);
        assert_eq!(refused.token, "/etc/portage");
    }

    /// The writing applets are admitted under both program spellings and need
    /// no root shell.
    #[test]
    fn allowlist_validator_admits_the_writing_applets() {
        for words in [
            &["euse", "-E", "-p", "dev-lang/python", "sqlite"][..],
            &["eix-update", "-q"],
            &["eclean-pkg", "-p"],
            &["eclean-dist", "-p"],
        ] {
            let multicall = [&["/usr/bin/sestante"], words].concat();
            validator().validate(&request(&multicall, None)).unwrap();
            let program = format!("/usr/bin/{}", words[0]);
            let link = [&[program.as_str()], &words[1..]].concat();
            validator().validate(&request(&link, None)).unwrap();
        }
        let refused = validator()
            .validate(&request(
                &["/usr/bin/sestante", "eix-update", "-o", "/etc/passwd"],
                None,
            ))
            .unwrap_err();
        assert_eq!((refused.index, refused.token.as_str()), (2, "-o"));
    }

    /// `profile show` and `list` are reads; `set` needs the root shell flag.
    #[test]
    fn profile_set_needs_the_root_shell_flag() {
        for action in ["show", "list"] {
            let read = request(&["/usr/bin/sestante", "profile", action], None);
            validator().validate(&read).unwrap();
        }
        let set = request(&["/usr/bin/sestante", "profile", "set", "1"], None);
        let refused = validator().validate(&set).unwrap_err();
        assert_eq!(refused.index, 0);
        assert!(refused.reason.contains("--allow-root-shell"));
        let allowed = validator().with_root_shell(true);
        allowed.validate(&set).unwrap();
        let forced = request(&["/usr/bin/profile", "set", "--force", "1"], None);
        let refused = allowed.validate(&forced).unwrap_err();
        assert_eq!((refused.index, refused.token.as_str()), (2, "--force"));
    }

    /// `profile set` writes the audit line; the reads do not.
    #[test]
    fn profile_set_is_audited() {
        let allowed = validator().with_root_shell(true);
        for program in [&["/usr/bin/sestante", "profile"][..], &["/usr/bin/profile"]] {
            let set = [program, &["set", "1"]].concat();
            assert!(allowed.is_root_shell(&request(&set, None)), "{set:?}");
            for action in ["show", "list"] {
                let read = [program, &[action]].concat();
                assert!(!allowed.is_root_shell(&request(&read, None)), "{read:?}");
            }
        }
    }

    /// Without the flag the two applets are refused at the program word, and
    /// with it they count as root-shell starts for the audit line.
    #[test]
    fn config_update_needs_the_root_shell_flag() {
        let update = request(&["/usr/bin/sestante", "dispatch-conf", "--auto"], None);
        let refused = validator().validate(&update).unwrap_err();
        assert_eq!(refused.index, 0);
        assert!(refused.reason.contains("--allow-root-shell"));
        let allowed = validator().with_root_shell(true);
        allowed.validate(&update).unwrap();
        assert!(allowed.is_root_shell(&update));
        let query = request(&["/usr/bin/sestante", "qcheck", "-q"], None);
        assert!(!allowed.is_root_shell(&query));
    }

    /// The file can remove a whole row, and a class it removes is refused at
    /// the program word.
    #[test]
    fn file_narrows_the_table() {
        let narrowed = validator().with_rules(rules("file-narrows", "emerge update\n"));
        let refused = narrowed
            .validate(&request(
                &["/usr/bin/emerge", "--depclean", "sys-apps/portage"],
                None,
            ))
            .unwrap_err();
        assert_eq!(refused.index, 0);
        assert_eq!(refused.token, "/usr/bin/emerge");
        assert_eq!(refused.reason, "disabled by the allowlist file");
        narrowed
            .validate(&request(
                &["/usr/bin/emerge", "-p", "sys-apps/portage"],
                None,
            ))
            .unwrap();
    }

    /// Dropping the emerge removal rules also stops remote removals.
    #[test]
    fn file_dropping_emerge_removals_stops_mrg_removals() {
        let narrowed = validator().with_rules(rules("file-drops-removals", "mrg\n"));
        for words in [
            [
                "/usr/bin/mrg",
                "--unmerge",
                "--remote-hostname",
                "h",
                "dev-libs/a",
            ]
            .as_slice(),
            &["/usr/bin/mrg", "--depclean", "--remote-hostname", "h"],
        ] {
            let refused = narrowed.validate(&request(words, None)).unwrap_err();
            assert_eq!(refused.index, 0);
            assert_eq!(refused.reason, "disabled by the allowlist file");
        }
        narrowed
            .validate(&request(
                &["/usr/bin/mrg", "--getbinpkgonly", "--remote-hostname", "h"],
                None,
            ))
            .unwrap();
    }

    /// An option the row lists is kept, including its short spelling.
    #[test]
    fn option_narrowing_keeps_a_listed_option() {
        let narrowed =
            validator().with_rules(rules("option-keeps", "emerge update --pretend --verbose\n"));
        narrowed
            .validate(&request(
                &["/usr/bin/emerge", "-pv", "sys-apps/portage"],
                None,
            ))
            .unwrap();
    }

    /// An option the row does not list is refused at its own word.
    #[test]
    fn option_narrowing_refuses_an_unlisted_option() {
        let narrowed = validator().with_rules(rules(
            "option-refuses",
            "emerge update --pretend --verbose\n",
        ));
        let refused = narrowed
            .validate(&request(
                &["/usr/bin/emerge", "-p", "--deep", "sys-apps/portage"],
                None,
            ))
            .unwrap_err();
        assert_eq!(refused.index, 2);
        assert_eq!(refused.token, "--deep");
        assert_eq!(refused.reason, "disabled by the allowlist file");
    }

    #[test]
    fn root_is_admitted_whatever_its_effective_group() {
        assert!(admitted(0, 0, Some(PONTE)));
        assert!(admitted(0, 1000, Some(PONTE)));
        assert!(
            admitted(0, 0, None),
            "root is admitted without a ponte group"
        );
    }

    #[test]
    fn a_non_root_peer_with_the_ponte_gid_is_admitted() {
        assert!(admitted(1000, PONTE, Some(PONTE)));
    }

    #[test]
    fn a_non_root_peer_with_another_gid_is_refused() {
        assert!(!admitted(1000, 100, Some(PONTE)));
        assert!(!admitted(1000, PONTE, None), "no group means only root");
    }

    /// A relative prefix would resolve against the job's working directory, so
    /// it must stop the agent instead of silently refusing every job.
    #[test]
    fn relative_eprefix_refuses_to_start() {
        let error = checked_eprefix(Some(OsStr::new("rel"))).unwrap_err();
        assert!(error.contains("EPREFIX"), "{error}");
    }

    /// Unset and empty both mean the real root, so the bin directory is the
    /// system one.
    #[test]
    fn empty_eprefix_is_root() {
        for prefix in [None, Some(OsStr::new(""))] {
            let root = checked_eprefix(prefix).unwrap();
            assert_eq!(root, PathBuf::from("/"));
            assert_eq!(root.join("usr/bin"), PathBuf::from("/usr/bin"));
        }
    }

    /// An absolute prefix is kept, lexically normalised, and joined with the
    /// agent's bin directory.
    #[test]
    fn absolute_eprefix_joins() {
        let prefix = checked_eprefix(Some(OsStr::new("/opt/gentoo"))).unwrap();
        assert_eq!(prefix, PathBuf::from("/opt/gentoo"));
        assert_eq!(prefix.join("usr/bin"), PathBuf::from("/opt/gentoo/usr/bin"));

        let prefix = checked_eprefix(Some(OsStr::new("/opt/gentoo/../g"))).unwrap();
        assert_eq!(prefix, PathBuf::from("/opt/g"));
    }
}
