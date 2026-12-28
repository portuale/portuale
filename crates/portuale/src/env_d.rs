//! Parsing and collating `/etc/env.d` files, shared by the merge-time
//! `env_update` and sestante's `env-update`.

use std::collections::{BTreeMap, BTreeSet};

pub const SPACE_SEPARATED_KEYS: &[&str] = &["CONFIG_PROTECT", "CONFIG_PROTECT_MASK"];
pub const COLON_SEPARATED_KEYS: &[&str] = &[
    "ADA_INCLUDE_PATH",
    "ADA_OBJECTS_PATH",
    "CLASSPATH",
    "INFODIR",
    "INFOPATH",
    "KDEDIRS",
    "LDPATH",
    "MANPATH",
    "PATH",
    "PKG_CONFIG_PATH",
    "PYTHONPATH",
    "ROOTPATH",
];

/// One line of an env.d file that could not be parsed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EnvDError {
    pub line: usize,
    pub message: String,
}

/// The merged view of many parsed env.d files.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct EnvDCollation {
    pub env: BTreeMap<String, String>,
    pub space_separated: BTreeMap<String, Vec<String>>,
    pub colon_separated: BTreeMap<String, Vec<String>>,
}

/// At least 3 chars, starting with two digits, not a dotfile/backup.
// Portage: lib/portage/util/env_update.py, env_update
pub fn is_env_d_filename(name: &str) -> bool {
    let bytes = name.as_bytes();
    name.len() >= 3
        && bytes[0].is_ascii_digit()
        && bytes[1].is_ascii_digit()
        && !name.starts_with('.')
        && !name.ends_with('~')
        && !name.ends_with(".bak")
}

/// Parse one env.d file into assignments (a repeated key keeps the last
/// value) and the rejected lines.
pub fn parse_env_d(text: &str) -> (BTreeMap<String, String>, Vec<EnvDError>) {
    let mut vars = BTreeMap::new();
    let mut errors = Vec::new();
    for (line, parsed) in portage_profile::literal_assignments(text) {
        match parsed {
            Ok((key, value)) => {
                vars.insert(key, value);
            }
            Err(message) => errors.push(EnvDError { line, message }),
        }
    }
    (vars, errors)
}

/// Union the assignments in file order: declared `SPACE_SEPARATED`/
/// `COLON_SEPARATED` keys accumulate their values, other keys are scalars.
pub fn collate_env_d(files: &[BTreeMap<String, String>]) -> EnvDCollation {
    let (space_keys, colon_keys) = declared_keys(files);
    let space_separated = collate_lists(files, &space_keys, true);
    let colon_only: BTreeSet<String> = colon_keys.difference(&space_keys).cloned().collect();
    let colon_separated = collate_lists(files, &colon_only, false);

    let mut consumed: BTreeSet<String> = space_keys;
    consumed.extend(colon_keys);
    consumed.insert("SPACE_SEPARATED".to_string());
    consumed.insert("COLON_SEPARATED".to_string());

    let mut env = BTreeMap::new();
    for (key, list) in &space_separated {
        if !list.is_empty() {
            env.insert(key.clone(), list.join(" "));
        }
    }
    for (key, list) in &colon_separated {
        if !list.is_empty() {
            env.insert(key.clone(), list.join(":"));
        }
    }
    for file in files {
        for (key, value) in file {
            if !consumed.contains(key) {
                env.insert(key.clone(), value.clone());
            }
        }
    }
    EnvDCollation {
        env,
        space_separated,
        colon_separated,
    }
}

/// The default cumulative keys plus every key a file declares.
fn declared_keys(files: &[BTreeMap<String, String>]) -> (BTreeSet<String>, BTreeSet<String>) {
    let mut space: BTreeSet<String> = SPACE_SEPARATED_KEYS
        .iter()
        .map(|k| (*k).to_string())
        .collect();
    let mut colon: BTreeSet<String> = COLON_SEPARATED_KEYS
        .iter()
        .map(|k| (*k).to_string())
        .collect();
    for file in files {
        if let Some(value) = file.get("SPACE_SEPARATED") {
            space.extend(value.split_whitespace().map(String::from));
        }
        if let Some(value) = file.get("COLON_SEPARATED") {
            colon.extend(value.split_whitespace().map(String::from));
        }
    }
    (space, colon)
}

fn collate_lists(
    files: &[BTreeMap<String, String>],
    keys: &BTreeSet<String>,
    space_separated: bool,
) -> BTreeMap<String, Vec<String>> {
    let mut out = BTreeMap::new();
    for key in keys {
        let mut list = Vec::new();
        for file in files {
            if let Some(value) = file.get(key) {
                let items: Vec<&str> = if space_separated {
                    value.split_whitespace().collect()
                } else {
                    value.split(':').collect()
                };
                for item in items {
                    if !item.is_empty() && !list.iter().any(|existing| existing == item) {
                        list.push(item.to_string());
                    }
                }
            }
        }
        out.insert(key.clone(), list);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parsed(text: &str) -> BTreeMap<String, String> {
        let (vars, errors) = parse_env_d(text);
        assert!(errors.is_empty(), "{errors:?}");
        vars
    }

    #[test]
    fn parse_env_d_handles_quoted_and_bare_values() {
        let vars = parsed("LDPATH=\"/usr/lib/foo\"\nFOO=bar\n");
        assert_eq!(vars["LDPATH"], "/usr/lib/foo");
        assert_eq!(vars["FOO"], "bar");
        assert!(parsed("# a comment\n").is_empty());
        assert!(parsed("").is_empty());
    }

    #[test]
    fn parse_env_d_handles_export_continuations_quotes_and_comments() {
        let vars = parsed(concat!(
            "export EDITOR=\"vi\"\n",
            "export PATH=/opt/bin\n",
            "LDPATH=\"/opt/a:\\\n/opt/b\"\n",
            "MANPATH=\"/m1\n/m2\"\n",
            "Q=\"say \\\"hi\\\"\"\n",
            "R=a\\ b\n",
            "S=\"x'y\"\n",
            "T=$'\\n'\n",
            "V=\"a\"\"b\"\n",
            "W=a\"b c\"\n",
            "  # comment\n",
            "X=1#no\n",
            "Y=${HOME}/y\n",
            "Z='a \\\nb'\n",
        ));
        assert_eq!(vars["EDITOR"], "vi");
        assert_eq!(vars["PATH"], "/opt/bin");
        assert_eq!(vars["LDPATH"], "/opt/a:/opt/b");
        assert_eq!(vars["MANPATH"], "/m1\n/m2");
        assert_eq!(vars["Q"], "say \"hi\"");
        assert_eq!(vars["R"], "a b");
        assert_eq!(vars["S"], "x'y");
        assert_eq!(vars["T"], "$\\n");
        assert_eq!(vars["V"], "ab");
        assert_eq!(vars["W"], "ab c");
        assert_eq!(vars["X"], "1");
        assert_eq!(vars["Y"], "${HOME}/y");
        assert_eq!(vars["Z"], "a \\\nb");
        assert!(!vars.contains_key("comment"));
    }

    #[test]
    fn parse_env_d_reports_invalid_lines_with_their_line_number() {
        let (_, errors) = parse_env_d("GOOD=1\ncontent of x/f\nA=\"unterminated\n");
        assert_eq!(errors.len(), 2, "{errors:?}");
        assert_eq!(errors[0].line, 2);
        assert_eq!(errors[0].message, "Invalid token 'of' (not '=')");
        assert_eq!(errors[1].line, 3);
        assert_eq!(errors[1].message, "No closing quotation");
    }

    #[test]
    fn parse_env_d_rejects_trailing_tokens_and_bad_names() {
        let (vars, errors) = parse_env_d("A=1 B=2\nC=\"x\" D=y\n1BAD=2\n");
        assert!(vars.is_empty());
        assert_eq!(errors.len(), 3, "{errors:?}");
        assert_eq!(errors[0].line, 1);
        assert!(errors[0].message.starts_with("Invalid token"));
        assert_eq!(errors[1].line, 2);
        assert!(errors[1].message.starts_with("Invalid token"));
        assert_eq!(errors[2].line, 3);
        assert_eq!(errors[2].message, "Invalid variable name '1BAD'");
    }

    #[test]
    fn parse_env_d_keeps_valid_lines_after_an_invalid_one() {
        let (vars, errors) = parse_env_d("BAD LINE\nGOOD=1\n");
        assert_eq!(errors.len(), 1);
        assert_eq!(vars["GOOD"], "1");
    }

    #[test]
    fn collate_env_d_honours_declared_colon_and_space_keys() {
        let files = vec![
            parsed(
                "COLON_SEPARATED=\"XDG_DATA_DIRS\"\nXDG_DATA_DIRS=\"/usr/share\"\nSPACE_SEPARATED=\"FOOFLAGS\"\nFOOFLAGS=\"a\"\n",
            ),
            parsed("XDG_DATA_DIRS=\"/opt/share\"\nFOOFLAGS=\"b\"\n"),
        ];
        let collated = collate_env_d(&files);
        assert_eq!(collated.env["XDG_DATA_DIRS"], "/usr/share:/opt/share");
        assert_eq!(collated.env["FOOFLAGS"], "a b");
        assert!(!collated.env.contains_key("COLON_SEPARATED"));
        assert!(!collated.env.contains_key("SPACE_SEPARATED"));
    }

    #[test]
    fn collate_env_d_defaults_stack_and_scalars_take_the_last_file() {
        let files = vec![
            parsed("PATH=\"/usr/bin:/a\"\nCONFIG_PROTECT=\"/opt/x /opt/y\"\nEDITOR=vi\n"),
            parsed("PATH=\"/a:/b\"\nCONFIG_PROTECT=\"/opt/y /opt/z\"\nEDITOR=nano\n"),
        ];
        let collated = collate_env_d(&files);
        assert_eq!(collated.env["PATH"], "/usr/bin:/a:/b");
        assert_eq!(collated.env["CONFIG_PROTECT"], "/opt/x /opt/y /opt/z");
        assert_eq!(collated.env["EDITOR"], "nano");
        assert_eq!(collated.colon_separated["LDPATH"], Vec::<String>::new());
    }

    #[test]
    fn collate_env_d_applies_a_later_declaration_to_earlier_files() {
        let files = vec![
            parsed("XDG_DATA_DIRS=\"/usr/share\"\n"),
            parsed("COLON_SEPARATED=\"XDG_DATA_DIRS\"\nXDG_DATA_DIRS=\"/opt/share\"\n"),
        ];
        let collated = collate_env_d(&files);
        assert_eq!(collated.env["XDG_DATA_DIRS"], "/usr/share:/opt/share");
    }

    #[test]
    fn is_env_d_filename_matches_portage_filter() {
        assert!(is_env_d_filename("50-foo"));
        assert!(is_env_d_filename("99profile"));
        assert!(!is_env_d_filename("foo"));
        assert!(!is_env_d_filename("5-foo"));
        assert!(!is_env_d_filename(".50-foo"));
        assert!(!is_env_d_filename("50-foo~"));
        assert!(!is_env_d_filename("50-foo.bak"));
    }
}
