//! The optional allowlist file: a built-in table that a file may narrow.
//!
//! The file can only remove a row of the built-in table or narrow the options
//! a row keeps; it can never add a class or an option. An unknown rule, a
//! repeated rule, an option the row does not accept, a symlink, another owner
//! or a group- or world-writable file stops the agent before it takes a
//! socket.

use std::path::Path;

use portuale_agent_proto::{RULES, rule_options};

/// Where the agent looks for the file when `--allowlist` is not given.
pub const DEFAULT_PATH: &str = "/etc/portuale-agent/allowlist";

/// The rows the built-in allowlist keeps, and the options each row keeps.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RuleSet {
    rows: Vec<KeptRule>,
}

/// One kept row; `options` is `None` when the row keeps all of them.
#[derive(Debug, Clone, PartialEq, Eq)]
struct KeptRule {
    rule: &'static str,
    options: Option<Vec<&'static str>>,
}

impl RuleSet {
    /// Every row of the built-in table, with all of its options.
    pub fn built_in() -> Self {
        Self {
            rows: RULES
                .iter()
                .map(|rule| KeptRule {
                    rule,
                    options: None,
                })
                .collect(),
        }
    }

    /// Whether `rule` is kept.
    pub fn keeps(&self, rule: &str) -> bool {
        self.rows.iter().any(|kept| kept.rule == rule)
    }

    /// Whether the kept row `rule` accepts `option`; `None` when it is not kept.
    pub fn keeps_option(&self, rule: &str, option: &str) -> Option<bool> {
        let kept = self.rows.iter().find(|kept| kept.rule == rule)?;
        Some(match &kept.options {
            None => true,
            Some(options) => options.contains(&option),
        })
    }
}

/// The rules for this start: the explicit file, else the default file when it
/// exists, else the built-in table.
///
/// # Errors
///
/// Returns the [`load`] error for an explicit file or for an existing default
/// file, and a message naming the default file when it cannot be examined.
pub fn load_for_startup(
    explicit: Option<&Path>,
    default: &Path,
    expected_uid: u32,
) -> Result<RuleSet, String> {
    if let Some(path) = explicit {
        return load(path, expected_uid);
    }
    match std::fs::symlink_metadata(default) {
        Ok(_) => load(default, expected_uid),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(RuleSet::built_in()),
        Err(error) => Err(format!("{}: {error}", default.display())),
    }
}

/// Read a narrowing allowlist file.
///
/// One rule per line: a name from [`RULES`], then the long options the row
/// keeps, or no options to keep all of them. Blank lines and `#` comments are
/// ignored.
///
/// # Errors
///
/// Returns a message naming the file and line for an unknown or repeated rule
/// and for an option the rule does not accept, and a message naming the file
/// when it is not a regular file, has another owner or is group- or
/// world-writable.
pub fn load(path: &Path, expected_uid: u32) -> Result<RuleSet, String> {
    use std::os::unix::fs::MetadataExt;

    let metadata =
        std::fs::symlink_metadata(path).map_err(|error| format!("{}: {error}", path.display()))?;
    if !metadata.file_type().is_file() {
        return Err(format!(
            "{}: not a regular file (a symlink is refused)",
            path.display()
        ));
    }
    if metadata.uid() != expected_uid {
        return Err(format!(
            "{}: owned by uid {}, expected uid {expected_uid}",
            path.display(),
            metadata.uid()
        ));
    }
    let mode = metadata.mode() & 0o777;
    if mode & 0o022 != 0 {
        return Err(format!(
            "{}: mode {mode:04o} is writable by group or others (use 0644)",
            path.display()
        ));
    }
    let text =
        std::fs::read_to_string(path).map_err(|error| format!("{}: {error}", path.display()))?;
    parse(path, &text)
}

/// Parse the file's text, naming the file and line on an error.
fn parse(path: &Path, text: &str) -> Result<RuleSet, String> {
    let mut rows: Vec<KeptRule> = Vec::new();
    for (number, raw) in text.lines().enumerate() {
        let line = number + 1;
        let content = raw.split('#').next().unwrap_or("").trim();
        if content.is_empty() {
            continue;
        }
        let words: Vec<&str> = content.split_whitespace().collect();
        let (rule, options) = split_rule(path, line, &words)?;
        if rows.iter().any(|kept| kept.rule == rule) {
            return Err(format!(
                "{}:{line}: rule {rule} appears twice",
                path.display()
            ));
        }
        rows.push(KeptRule { rule, options });
    }
    Ok(RuleSet { rows })
}

/// Split one line into its canonical rule name and kept options.
fn split_rule(
    path: &Path,
    line: usize,
    words: &[&str],
) -> Result<(&'static str, Option<Vec<&'static str>>), String> {
    let mut name = words[0].to_owned();
    let mut at = 1;
    if words[0] == "emerge"
        && let Some(second) = words.get(1)
    {
        name = format!("emerge {second}");
        at = 2;
    }
    let rule = RULES
        .iter()
        .copied()
        .find(|known| *known == name.as_str())
        .ok_or_else(|| format!("{}:{line}: unknown rule {name}", path.display()))?;
    let accepted = rule_options(rule);
    let mut options = Vec::new();
    for word in &words[at..] {
        let Some(option) = accepted.iter().copied().find(|option| option == word) else {
            return Err(format!(
                "{}:{line}: rule {rule} does not accept {word}",
                path.display()
            ));
        };
        if !options.contains(&option) {
            options.push(option);
        }
    }
    let options = (!options.is_empty()).then_some(options);
    Ok((rule, options))
}

#[cfg(test)]
mod tests {
    use super::{load, load_for_startup};

    use std::io::Write;
    use std::os::unix::fs::PermissionsExt;
    use std::path::{Path, PathBuf};

    use portuale_agent_proto::{ALLOWLIST_EXAMPLES, RunRequest};

    use crate::auth::{AllowlistValidator, Validator};

    /// A short-lived rule file with the given mode and the test user as owner.
    struct RuleFile {
        path: PathBuf,
    }

    impl RuleFile {
        fn new(name: &str, mode: u32, text: &str) -> Self {
            let path = std::env::temp_dir().join(format!(
                "portuale-agent-rules-{}-{name}",
                std::process::id()
            ));
            let mut file = std::fs::File::create(&path).unwrap();
            file.write_all(text.as_bytes()).unwrap();
            std::fs::set_permissions(&path, std::fs::Permissions::from_mode(mode)).unwrap();
            Self { path }
        }

        fn path(&self) -> &Path {
            &self.path
        }
    }

    impl Drop for RuleFile {
        fn drop(&mut self) {
            let _ = std::fs::remove_file(&self.path);
        }
    }

    fn own_uid() -> u32 {
        // SAFETY: `geteuid` takes no arguments and always succeeds.
        unsafe { libc::geteuid() }
    }

    #[test]
    fn unknown_rule_refuses_to_start() {
        let file = RuleFile::new("unknown-rule", 0o644, "emerge frobnicate\n");
        let error = load(file.path(), own_uid()).unwrap_err();
        assert!(
            error.contains(&file.path().display().to_string()),
            "the error must name the file: {error}"
        );
        assert!(
            error.contains(":1"),
            "the error must name the line: {error}"
        );
    }

    #[test]
    fn group_writable_file_is_refused() {
        let file = RuleFile::new("group-writable", 0o664, "qcheck\n");
        let error = load(file.path(), own_uid()).unwrap_err();
        assert!(
            error.contains(&file.path().display().to_string()),
            "the error must name the file: {error}"
        );
        assert!(
            error.contains("group") || error.contains("0664"),
            "the error must name the mode rule: {error}"
        );

        std::fs::set_permissions(file.path(), std::fs::Permissions::from_mode(0o644)).unwrap();
        let rules = load(file.path(), own_uid()).unwrap();
        assert!(rules.keeps("qcheck"));
    }

    #[test]
    fn unknown_option_in_a_row_refuses_to_start() {
        for option in ["--depclean", "--allow-root-shell"] {
            let name = option.trim_start_matches('-');
            let file = RuleFile::new(name, 0o644, &format!("emerge update {option}\n"));
            let error = load(file.path(), own_uid()).unwrap_err();
            assert!(
                error.contains(&file.path().display().to_string()),
                "the error must name the file: {error}"
            );
            assert!(
                error.contains(":1"),
                "the error must name the line: {error}"
            );
            assert!(
                error.contains(option),
                "the error must name the option: {error}"
            );
        }
    }

    #[test]
    fn a_row_without_options_keeps_all_options() {
        let file = RuleFile::new("all-options", 0o644, "emerge update\n");
        let rules = load(file.path(), own_uid()).unwrap();
        assert!(rules.keeps("emerge update"));
        for option in portuale_agent_proto::rule_options("emerge update") {
            assert_eq!(
                rules.keeps_option("emerge update", option),
                Some(true),
                "{option}"
            );
        }
        assert_eq!(rules.keeps_option("emerge unmerge", "--pretend"), None);
    }

    #[test]
    fn comments_and_blank_lines_are_ignored() {
        let text = "# a comment\n\nemerge update\n# another\nqcheck # trailing\n";
        let file = RuleFile::new("comments", 0o644, text);
        let rules = load(file.path(), own_uid()).unwrap();
        assert!(rules.keeps("emerge update"));
        assert!(rules.keeps("qcheck"));
        assert!(!rules.keeps("emerge sync"));
    }

    #[test]
    fn explicit_file_must_exist() {
        let missing = std::env::temp_dir().join(format!(
            "portuale-agent-rules-{}-explicit-missing",
            std::process::id()
        ));
        let _ = std::fs::remove_file(&missing);
        let error = load(&missing, own_uid()).unwrap_err();
        assert!(
            error.contains(&missing.display().to_string()),
            "the error must name the file: {error}"
        );
    }

    #[test]
    fn no_file_keeps_the_built_in_table() {
        let missing = std::env::temp_dir().join(format!(
            "portuale-agent-rules-{}-default-missing",
            std::process::id()
        ));
        let _ = std::fs::remove_file(&missing);
        let rules = load_for_startup(None, &missing, own_uid()).unwrap();
        let validator = AllowlistValidator::with_bin_dir("/usr/bin")
            .with_rules(rules)
            .with_root_shell(true);
        for (applet, words) in ALLOWLIST_EXAMPLES {
            let mut argv = vec![format!("/usr/bin/{applet}")];
            argv.extend(words.iter().map(|word| (*word).to_owned()));
            validator
                .validate(&RunRequest {
                    argv,
                    user_extra: None,
                    cols: 160,
                    rows: 48,
                    env_allow: None,
                })
                .unwrap_or_else(|error| panic!("{applet} {words:?}: {error:?}"));
        }
    }
}
