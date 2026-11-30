//! The catalyst 4.2.0 spec reader: `key: value` lines, continuation lines,
//! `%(name)s` substitution and `none`.

/// One spec key.
pub struct Entry {
    pub key: String,
    pub tokens: Vec<String>,
    /// The value was the single word `none`.
    pub none: bool,
    pub line: usize,
}

/// A finding of the reader: `(is_error, line, message)`.
pub type Finding = (bool, usize, String);

#[derive(Default)]
pub struct Spec {
    pub entries: Vec<Entry>,
}

impl Spec {
    pub fn entry(&self, key: &str) -> Option<&Entry> {
        self.entries.iter().find(|e| e.key == key)
    }

    /// The value as one string; `None` when absent or set to `none`.
    pub fn text(&self, key: &str) -> Option<String> {
        self.entry(key)
            .filter(|e| !e.none)
            .map(|e| e.tokens.join(" "))
    }
}

/// Replaces `%(name)s` with an earlier single-word value and `%%` with `%`.
fn substitute(v: &str, spec: &Spec) -> Result<String, String> {
    let mut out = String::new();
    let mut it = v.chars().peekable();
    while let Some(c) = it.next() {
        if c != '%' {
            out.push(c);
            continue;
        }
        match it.next() {
            Some('%') => out.push('%'),
            Some('(') => {
                let name: String = it.by_ref().take_while(|&c| c != ')').collect();
                if it.next() != Some('s') {
                    return Err(format!("bad substitution after %({name})"));
                }
                match spec.entry(&name) {
                    Some(e) if e.tokens.len() == 1 => out.push_str(&e.tokens[0]),
                    Some(_) => return Err(format!("%({name})s names a list of words")),
                    None => return Err(format!("%({name})s names a key not set before")),
                }
            }
            _ => return Err("a lone % (write %% for a percent sign)".to_string()),
        }
    }
    Ok(out)
}

/// Reads a spec. A line with `:` starts a key (the text before the first `:`
/// is the key, spaces included); any other line continues the key before it.
pub fn parse(text: &str) -> (Spec, Vec<Finding>) {
    let mut spec = Spec::default();
    let mut found = Vec::new();
    let mut cur: Option<usize> = None;
    for (i, raw) in text.lines().enumerate() {
        let n = i + 1;
        let line = raw.split('#').next().unwrap_or("").trim();
        if line.is_empty() {
            continue;
        }
        if let Some((k, v)) = line.split_once(':') {
            let v = v.trim().trim_matches('"');
            let value = match substitute(v, &spec) {
                Ok(s) => s,
                Err(e) => {
                    found.push((true, n, e));
                    v.to_string()
                }
            };
            let tokens: Vec<String> = value.split_whitespace().map(str::to_string).collect();
            let entry = Entry {
                key: k.to_string(),
                tokens,
                none: false,
                line: n,
            };
            if let Some(old) = spec.entries.iter().position(|e| e.key == k) {
                found.push((
                    false,
                    n,
                    format!("key {k} is set again, the last value wins"),
                ));
                spec.entries.remove(old);
            }
            spec.entries.push(entry);
            cur = Some(spec.entries.len() - 1);
        } else if let Some(c) = cur {
            spec.entries[c]
                .tokens
                .extend(line.split_whitespace().map(str::to_string));
        } else {
            found.push((true, n, "a line with no key before it".to_string()));
        }
    }
    let mut kept = Vec::new();
    for mut e in spec.entries {
        if e.tokens.is_empty() {
            found.push((
                false,
                e.line,
                format!("no value set for key {}; it is dropped", e.key),
            ));
            continue;
        }
        e.none = e.tokens.len() == 1 && e.tokens[0].eq_ignore_ascii_case("none");
        kept.push(e);
    }
    spec.entries = kept;
    (spec, found)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn continuation_substitution_none_and_empty() {
        let (s, f) = parse("a: 1\n  2 # note\nb: %(a)s\nc: x\nd:\ne: None\nc: y\nf: %(c)s\n");
        assert_eq!(s.text("a").as_deref(), Some("1 2"));
        assert_eq!(s.text("c").as_deref(), Some("y"));
        assert_eq!(s.text("f").as_deref(), Some("y"));
        assert!(s.entry("d").is_none());
        assert!(s.entry("e").is_some_and(|e| e.none));
        let found: Vec<(bool, usize)> = f.iter().map(|x| (x.0, x.1)).collect();
        // b names a list (error), d is empty (warning), c is set again (warning).
        assert_eq!(found, [(true, 3), (false, 7), (false, 5)]);
    }

    #[test]
    fn first_line_without_key_is_an_error() {
        let (_, f) = parse("oops\n");
        assert_eq!(
            f,
            vec![(true, 1, "a line with no key before it".to_string())]
        );
    }
}
