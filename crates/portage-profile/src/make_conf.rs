//! make.conf-style parsing: logical lines, shell tokens, variable substitution.

use crate::*;

/// Split `text` into logical lines, joining continuations (trailing `\`)
/// and lines inside an unclosed quote. Quote characters are kept for
/// `parse_kv_line` to strip.
pub(crate) fn logical_lines(text: &str) -> Vec<String> {
    logical_lines_numbered(text)
        .into_iter()
        .map(|(_, line)| line)
        .collect()
}

/// [`logical_lines`] paired with each line's 1-based starting line number.
fn logical_lines_numbered(text: &str) -> Vec<(usize, String)> {
    let mut out: Vec<(usize, String)> = Vec::new();
    let mut cur = String::new();
    let mut quote: Option<char> = None;
    // The previous line ended in a `\` that continues an unquoted word.
    let mut word_bs = false;
    let mut start_lineno = 1;
    for (idx, raw) in text.lines().enumerate() {
        // A full-line `#` comment outside any continuation is skipped whole;
        // without this a `#` in prose (e.g. `Don't`) would open a bogus
        // quote swallowing the rest of the file.
        if quote.is_none() && cur.is_empty() && raw.trim_start().starts_with('#') {
            continue;
        }
        if cur.is_empty() {
            start_lineno = idx + 1;
        }
        let mut line = raw;
        let ends_with_escape = line.ends_with('\\') && !line.ends_with("\\\\");
        let mut cont = false;
        if !cur.is_empty() {
            // A newline inside a quote is part of the value: `varexpand`
            // drops it after a `\` and reads it as a space otherwise.
            let kept_backslash = word_bs && cur.ends_with('\\');
            cur.push(if quote.is_some() || kept_backslash {
                '\n'
            } else {
                ' '
            });
        }
        word_bs = false;
        let mut prev = ' ';
        let mut escaped = false;
        for (idx, c) in line.char_indices() {
            match quote {
                Some('"') if !escaped && c == '\\' => {
                    escaped = true;
                    prev = c;
                    continue;
                }
                Some('"') if escaped => {
                    escaped = false;
                    prev = c;
                    continue;
                }
                Some(q) => {
                    if c == q {
                        quote = None;
                    }
                }
                None => {
                    if c == '"' || c == '\'' {
                        quote = Some(c);
                    } else if c == '#' && prev.is_whitespace() {
                        // Inline comment: drop from here to end of line.
                        cur.push_str(line[..idx].trim_end());
                        line = "";
                        break;
                    }
                }
            }
            prev = c;
        }
        // A trailing `\` continues the line only outside a quote; inside one
        // it is kept for the next line (see above).
        if quote.is_none() && ends_with_escape && !line.is_empty() {
            // Glued to a word (`a\`), the pair stays for `shlex_token`,
            // which turns it into a space; after a space it just vanishes.
            word_bs = !line[..line.len() - 1].ends_with(char::is_whitespace)
                && !line[..line.len() - 1].is_empty();
            if !word_bs {
                line = &line[..line.len() - 1];
            }
            cont = true;
        }
        cur.push_str(line);
        if quote.is_none() && !cont {
            out.push((start_lineno, std::mem::take(&mut cur)));
        }
    }
    if !cur.is_empty() {
        out.push((start_lineno, cur));
    }
    out
}

struct ShlexToken {
    value: String,
    end: usize,
    unclosed: bool,
}

/// Tokenize a `KEY=VALUE` right-hand side with POSIX-shlex semantics
/// (quote removal, backslash handling), stopping at unquoted whitespace
/// or `#`. `end` is the byte offset where the token stopped; `unclosed`
/// is true when a quote is still open at the end of `raw`.
// Portage: portage.util.getconfig (shlex lexer)
fn shlex_token(raw: &str) -> ShlexToken {
    const WHITESPACE: [char; 4] = [' ', '\t', '\r', '\n'];
    let chars: Vec<char> = raw.chars().collect();
    let mut out = String::new();
    let mut pos = 0;
    while pos < chars.len() && WHITESPACE.contains(&chars[pos]) {
        pos += 1;
    }
    let mut quote: Option<char> = None;
    while pos < chars.len() {
        let current = chars[pos];
        match quote {
            Some(q) => {
                if current == q {
                    quote = None;
                    pos += 1;
                } else if q == '"' && current == '\\' && pos + 1 < chars.len() {
                    // Inside `"`, only the quote and the escape character
                    // itself consume the backslash.
                    let next = chars[pos + 1];
                    if next == '\\' || next == '"' {
                        out.push(next);
                    } else {
                        out.push('\\');
                        out.push(next);
                    }
                    pos += 2;
                } else {
                    out.push(current);
                    pos += 1;
                }
            }
            None => {
                if WHITESPACE.contains(&current) || current == '#' {
                    break;
                }
                if current == '"' || current == '\'' {
                    quote = Some(current);
                    pos += 1;
                } else if current == '\\' {
                    if pos + 1 < chars.len() {
                        // Portage: an escaped newline in a bare word reads as a space.
                        out.push(if chars[pos + 1] == '\n' {
                            ' '
                        } else {
                            chars[pos + 1]
                        });
                        pos += 2;
                    } else {
                        out.push('\\');
                        pos += 1;
                    }
                } else {
                    out.push(current);
                    pos += 1;
                }
            }
        }
    }
    let end = chars[..pos].iter().map(|c| c.len_utf8()).sum();
    ShlexToken {
        value: out,
        end,
        unclosed: quote.is_some(),
    }
}

/// Expand `${VAR}`/`$VAR` in a [`shlex_token`]-processed value: config
/// names set earlier win, else the process environment, else empty.
/// Malformed references expand to empty without warning.
// Portage: portage/util/__init__.py, varexpand
pub(crate) fn substitute(value: &str, scalars: &HashMap<String, String>) -> String {
    portage_util::varexpand(value, |name| {
        scalars
            .get(name)
            .cloned()
            .or_else(|| std::env::var(name).ok())
    })
}

enum ConfLine<'a> {
    Skip,
    Source(String),
    Assign(&'a str, String),
}

/// Classify one logical `getconfig` line: comment/blank, `source <path>`,
/// or `[export] KEY=value`. Rejects unclosed quotes, invalid variable
/// names, and trailing tokens after the value with a short cause string.
// Portage: portage/util/__init__.py, getconfig
fn parse_conf_line(line: &str) -> Result<ConfLine<'_>, String> {
    let mut line = line.trim();
    if line.is_empty() || line.starts_with('#') {
        return Ok(ConfLine::Skip);
    }
    if let Some(rest) = line.strip_prefix("export")
        && rest.starts_with(char::is_whitespace)
    {
        line = rest.trim_start();
    }
    if let Some(rest) = line.strip_prefix("source")
        && rest.starts_with(char::is_whitespace)
    {
        let rhs = rest.trim_start();
        let tok = shlex_token(rhs);
        if tok.unclosed {
            return Err("No closing quotation".to_string());
        }
        if tok.value.is_empty() {
            return Err("source without a file name".to_string());
        }
        check_token_tail(rhs, tok.end)?;
        return Ok(ConfLine::Source(tok.value));
    }
    let Some(eq) = line.find('=') else {
        return Err(match line.split_whitespace().nth(1) {
            Some(word) => format!("Invalid token '{word}' (not '=')"),
            None => "expected KEY=value assignment".to_string(),
        });
    };
    let key = line[..eq].trim();
    let mut key_chars = key.chars();
    let valid_key = key_chars
        .next()
        .is_some_and(|c| c.is_ascii_alphabetic() || c == '_')
        && key_chars.all(|c| c.is_ascii_alphanumeric() || c == '_');
    if !valid_key {
        return Err(format!("Invalid variable name '{key}'"));
    }
    let rhs = &line[eq + 1..];
    let tok = shlex_token(rhs);
    if tok.unclosed {
        return Err("No closing quotation".to_string());
    }
    check_token_tail(rhs, tok.end)?;
    Ok(ConfLine::Assign(key, tok.value))
}

/// After a value or source token, only whitespace and a `#` comment may follow.
fn check_token_tail(rhs: &str, end: usize) -> Result<(), String> {
    let tail = rhs[end..].trim_start();
    if tail.is_empty() || tail.starts_with('#') {
        return Ok(());
    }
    let word = tail.split_whitespace().next().unwrap_or(tail);
    Err(format!("Invalid token '{word}' (not '=')"))
}

/// A variable name and its value.
pub type Assignment = (String, String);

/// The assignments of an env.d file, in order, each with its starting line
/// number or the reason why the line is not one. Values are not expanded.
// Portage: portage/util/__init__.py, getconfig (expand=False)
pub fn literal_assignments(text: &str) -> Vec<(usize, Result<Assignment, String>)> {
    logical_lines_numbered(text)
        .into_iter()
        .filter_map(|(number, line)| {
            let parsed = match parse_conf_line(&line) {
                Ok(ConfLine::Skip) => return None,
                // Without expansion nothing else drops a line continuation.
                Ok(ConfLine::Assign(key, value)) => {
                    Ok((key.to_string(), value.replace("\\\n", "")))
                }
                Ok(ConfLine::Source(path)) => Err(format!("Invalid token '{path}' (not '=')")),
                Err(why) => Err(why),
            };
            Some((number, parsed))
        })
        .collect()
}

/// Parse one `KEY=value` or `export KEY=value` line, returning the
/// shlex-tokenized value. `None` for comments, blanks, or non-assignments.
pub(crate) fn parse_kv_line(line: &str) -> Option<(&str, String)> {
    match parse_conf_line(line).ok()? {
        ConfLine::Assign(key, value) => Some((key, value)),
        _ => None,
    }
}

fn conf_line_error(path: &Path, line: usize, detail: String) -> Error {
    Error::ConfigSyntax {
        path: path.display().to_string(),
        line,
        detail,
    }
}

fn missing_source_error(path: &Path, line: usize, sourced: &str) -> Error {
    conf_line_error(path, line, format!("{sourced}: No such file or directory"))
}

/// Resolve a `source` path. Absolute paths try `config_root` chroot-style
/// first, then the literal host path (which Portage always opens); relative
/// paths resolve against the sourcing file's directory.
fn resolve_source_path(sourced: &Path, parent: &Path, config_root: &Path) -> Option<PathBuf> {
    if sourced.is_absolute() {
        let chrooted = config_root.join(sourced.strip_prefix("/").unwrap_or(sourced));
        if chrooted.exists() {
            return Some(chrooted);
        }
        return sourced.exists().then(|| sourced.to_path_buf());
    }
    let joined = parent.join(sourced);
    joined.exists().then_some(joined)
}

/// Process one make.conf-style file, following `source <path>` directives
/// (absolute paths try `config_root` chroot-style, then the literal path).
/// A syntax error or missing sourced file aborts with file and line;
/// cycles are visited once.
pub(crate) fn process_make_conf_file(
    path: &Path,
    config_root: &Path,
    scalars: &mut HashMap<String, String>,
    config: &mut Config,
    visited_sources: &mut HashSet<PathBuf>,
) -> Result<(), Error> {
    let canon = match path.canonicalize() {
        Ok(c) => c,
        Err(_) => return Ok(()),
    };
    if !visited_sources.insert(canon.clone()) {
        return Ok(());
    }
    let text = fs::read_to_string(&canon).map_err(|e| Error::ReadFile {
        path: canon.display().to_string(),
        source: e,
    })?;
    let parent = canon.parent().unwrap_or_else(|| Path::new("/"));
    for (line_no, line) in logical_lines_numbered(&text) {
        let parsed =
            parse_conf_line(&line).map_err(|detail| conf_line_error(&canon, line_no, detail))?;
        match parsed {
            ConfLine::Skip => {}
            ConfLine::Source(sourced) => {
                let sourced = substitute(&sourced, scalars);
                let resolved = resolve_source_path(Path::new(&sourced), parent, config_root)
                    .ok_or_else(|| missing_source_error(&canon, line_no, &sourced))?;
                process_make_conf_file(&resolved, config_root, scalars, config, visited_sources)?;
            }
            ConfLine::Assign(key, raw_value) => {
                apply_make_conf_assignment(key, &raw_value, scalars, config);
            }
        }
    }
    Ok(())
}

/// Apply one make.conf assignment to `scalars`, `config`, and the conf layers.
fn apply_make_conf_assignment(
    key: &str,
    raw_value: &str,
    scalars: &mut HashMap<String, String>,
    config: &mut Config,
) {
    let value = substitute(raw_value, scalars);
    note_incremental(config, key, &value);
    note_higher(config, key);
    record_accept_raw_layer(config, AcceptRawLayer::Conf, key, &value);
    match key {
        "USE" => {
            apply_use_incremental(&value, &mut config.use_flags);
            config.conf_use_tokens.push(value.clone());
        }
        "ACCEPT_KEYWORDS" => apply_incremental(&value, &mut config.accept_keywords),
        "USE_EXPAND" => apply_incremental(&value, &mut config.use_expand),
        "USE_EXPAND_UNPREFIXED" => apply_incremental(&value, &mut config.use_expand_unprefixed),
        "USE_EXPAND_IMPLICIT" => apply_incremental(&value, &mut config.use_expand_implicit),
        "IUSE_IMPLICIT" => apply_incremental(&value, &mut config.iuse_implicit),
        "USE_EXPAND_HIDDEN" => apply_incremental(&value, &mut config.use_expand_hidden),
        _ => {}
    }
    scalars.insert(key.to_string(), value);
}

/// Read one `/etc/portage/env/<name>` file as ordered `(KEY, value)`
/// pairs, expanding `source` lines in place and accepting `export`.
/// `${VAR}` in values stays literal for the caller to substitute. A
/// missing file yields an empty list (the caller warns); a syntax error
/// or missing `source` inside it is an error naming the file and line.
pub(crate) fn read_env_file_kv(
    path: &Path,
    config_root: &Path,
    scalars: &HashMap<String, String>,
    visited: &mut HashSet<PathBuf>,
) -> Result<Vec<(String, String)>, Error> {
    let Ok(canon) = path.canonicalize() else {
        return Ok(Vec::new());
    };
    if !visited.insert(canon.clone()) {
        return Ok(Vec::new());
    }
    let Ok(text) = fs::read_to_string(&canon) else {
        return Ok(Vec::new());
    };
    let parent = canon.parent().unwrap_or_else(|| Path::new("/"));
    let mut out: Vec<(String, String)> = Vec::new();
    for (line_no, line) in logical_lines_numbered(&text) {
        let parsed =
            parse_conf_line(&line).map_err(|detail| conf_line_error(&canon, line_no, detail))?;
        match parsed {
            ConfLine::Skip => {}
            ConfLine::Source(sourced) => {
                let sourced = substitute(&sourced, scalars);
                let resolved = resolve_source_path(Path::new(&sourced), parent, config_root)
                    .ok_or_else(|| missing_source_error(&canon, line_no, &sourced))?;
                out.extend(read_env_file_kv(&resolved, config_root, scalars, visited)?);
            }
            ConfLine::Assign(key, raw_value) => out.push((key.to_string(), raw_value)),
        }
    }
    Ok(out)
}

/// Expand one `package.env` entry's env files in order, threading each
/// assignment into the expand map for later lines. Per-package values
/// never flow back into the global map.
pub(crate) fn expand_package_env_files(
    env_dir: &Path,
    files: &[String],
    config_root: &Path,
    scalars: &HashMap<String, String>,
) -> Result<Vec<(String, String)>, Error> {
    let mut map = scalars.clone();
    let mut out = Vec::new();
    for name in files {
        let mut visited = HashSet::new();
        let pairs = read_env_file_kv(&env_dir.join(name), config_root, &map, &mut visited)?;
        for (key, raw_value) in pairs {
            let value = substitute(&raw_value, &map);
            map.insert(key.clone(), value.clone());
            out.push((key, value));
        }
    }
    Ok(out)
}
