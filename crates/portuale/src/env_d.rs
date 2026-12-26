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
    for (line, text) in logical_lines(text) {
        match parse_env_d_line(&text) {
            Ok(Some((key, value))) => {
                vars.insert(key, value);
            }
            Ok(None) => {}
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

/// Split env.d text into logical lines: comments and continuations removed,
/// newlines inside unclosed quotes preserved. Pair each with its 1-based
/// starting line.
fn logical_lines(text: &str) -> Vec<(usize, String)> {
    let normalized = text.replace("\r\n", "\n");
    let mut lines = Vec::new();
    let mut buf = String::new();
    let mut start = 1;
    let mut line = 1;
    let mut quote: Option<char> = None;
    let mut comment = false;
    let mut chars = normalized.chars().peekable();
    while let Some(c) = chars.next() {
        if comment {
            if c == '\n' {
                comment = false;
                start = finish_line(&mut lines, &mut buf, start, &mut line);
            }
            continue;
        }
        let mut append = true;
        match (quote, c) {
            (Some(q), _) if c == q => quote = None,
            (Some('"'), '\\') | (None, '\\') => {
                push_escape(c, &mut chars, &mut line, &mut buf);
                append = false;
            }
            (Some(_), _) => {}
            (None, '\'' | '"') => quote = Some(c),
            (None, '#') => {
                comment = true;
                append = false;
            }
            (None, '\n') => {
                start = finish_line(&mut lines, &mut buf, start, &mut line);
                append = false;
            }
            (None, _) => {}
        }
        if append {
            if c == '\n' {
                line += 1;
            }
            buf.push(c);
        }
    }
    if quote.is_some() || !buf.is_empty() {
        lines.push((start, buf));
    }
    lines
}

/// Keep a backslash pair for `parse_value`, or drop it when it continues
/// the physical line.
fn push_escape(
    c: char,
    chars: &mut std::iter::Peekable<std::str::Chars<'_>>,
    line: &mut usize,
    buf: &mut String,
) {
    match chars.peek().copied() {
        Some('\n') => {
            chars.next();
            *line += 1;
        }
        Some(next) => {
            chars.next();
            buf.push(c);
            buf.push(next);
        }
        None => buf.push(c),
    }
}

/// Close the current logical line and return the next line's starting number.
fn finish_line(
    lines: &mut Vec<(usize, String)>,
    buf: &mut String,
    start: usize,
    line: &mut usize,
) -> usize {
    lines.push((start, std::mem::take(buf)));
    *line += 1;
    *line
}

/// One logical line: optional `export`, a variable name, `=`, and a value
/// built from quoted and bare parts.
fn parse_env_d_line(line: &str) -> Result<Option<(String, String)>, String> {
    let mut line = line.trim_start();
    if line.is_empty() {
        return Ok(None);
    }
    if let Some(after) = line.strip_prefix("export")
        && after.chars().next().is_some_and(char::is_whitespace)
    {
        line = after.trim_start();
    }
    if line.is_empty() {
        return Err("expected KEY=value assignment".to_string());
    }

    let ws = line.find(char::is_whitespace).unwrap_or(line.len());
    let token = &line[..ws];
    let (key, rhs) = if let Some(eq) = token.find('=') {
        (&token[..eq], &line[eq + 1..])
    } else {
        let after = line[ws..].trim_start();
        let Some(rhs) = after.strip_prefix('=') else {
            let shown = after.split_whitespace().next().unwrap_or(token);
            return Err(format!("Invalid token '{shown}' (not '=')"));
        };
        (token, rhs)
    };

    let mut chars = key.chars();
    let valid_key = chars
        .next()
        .is_some_and(|c| c.is_ascii_alphabetic() || c == '_')
        && chars.all(|c| c.is_ascii_alphanumeric() || c == '_');
    if !valid_key {
        return Err(format!("Invalid variable name '{key}'"));
    }

    let rhs = rhs.trim_start();
    let (value, end) = parse_value(rhs)?;
    let tail = rhs[end..].trim_start();
    if !tail.is_empty() {
        let word = tail.split_whitespace().next().unwrap_or(tail);
        return Err(format!("Invalid token '{word}' (not '=')"));
    }
    Ok(Some((key.to_string(), value)))
}

/// Parse the value word at the start of `raw`, applying shell quote and
/// backslash rules. Returns the value and how many bytes it consumed.
fn parse_value(raw: &str) -> Result<(String, usize), String> {
    let mut out = String::new();
    let mut quote: Option<char> = None;
    let mut chars = raw.char_indices().peekable();
    let mut end = raw.len();
    while let Some((pos, c)) = chars.next() {
        match (quote, c) {
            (Some('\''), '\'') | (Some('"'), '"') => quote = None,
            (Some('\''), _) => out.push(c),
            (Some('"'), '\\') => match chars.next() {
                Some((_, next)) if matches!(next, '$' | '`' | '"' | '\\') => out.push(next),
                Some((_, '\n')) => {}
                Some((_, next)) => {
                    out.push('\\');
                    out.push(next);
                }
                None => {
                    end = pos + c.len_utf8();
                    break;
                }
            },
            (Some('"'), _) => out.push(c),
            (None, c) if c.is_whitespace() || c == '#' || c == ';' => {
                end = pos;
                break;
            }
            (None, '\'' | '"') => quote = Some(c),
            (None, '\\') => match chars.next() {
                Some((_, '\n')) => {}
                Some((_, next)) => out.push(next),
                None => {
                    end = pos + c.len_utf8();
                    break;
                }
            },
            (None, other) => out.push(other),
            (Some(_), _) => {}
        }
    }
    if quote.is_some() {
        return Err("No closing quotation".to_string());
    }
    Ok((out, end))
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
        let (vars, errors) = parse_env_d("A=1 B=2\nC=\"x\";D=y\n1BAD=2\n");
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
