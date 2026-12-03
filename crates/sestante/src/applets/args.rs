//! The small option scanner the applets share: short flags that may be
//! combined (`-Iv`), long flags, and values for the flags that take one.

/// Writes the version banner for `-V`/`--version` and returns exit 0 when
/// either was given, in the `applet (sestante) <version>` form the other
/// applets use. The applets ported from portage-utils call this after `-h`,
/// so all of them answer alike.
pub fn write_version(p: &Parsed, applet: &str, out: &mut dyn std::io::Write) -> Option<u8> {
    if !p.version_requested() {
        return None;
    }
    let _ = writeln!(out, "{applet} (sestante) {}", env!("CARGO_PKG_VERSION"));
    Some(0)
}

/// The run's clock in seconds since the epoch: `--now=EPOCH` when given
/// (tests pin it), else the wall clock. Every applet that records a time
/// reads it through here, so a pinned run is deterministic.
pub fn now(p: &Parsed) -> i64 {
    p.value(&["now"])
        .and_then(|s| s.parse::<i64>().ok())
        .unwrap_or_else(|| {
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_secs() as i64)
                .unwrap_or(0)
        })
}

/// The scanned command line.
#[derive(Debug, Default)]
pub struct Parsed {
    /// `(name, value)`: a short flag by its letter, a long one without
    /// the dashes. Repeats are kept, so `-SS` gives two `S`.
    pub opts: Vec<(String, Option<String>)>,
    /// What is not an option, in order.
    pub pos: Vec<String>,
}

impl Parsed {
    /// How many times any of `names` was given.
    pub fn count(&self, names: &[&str]) -> usize {
        self.opts
            .iter()
            .filter(|(n, _)| names.contains(&n.as_str()))
            .count()
    }

    /// Whether any of `names` was given.
    pub fn has(&self, names: &[&str]) -> bool {
        self.count(names) > 0
    }

    /// Whether `-V`/`--version` was given. The applets ported from
    /// portage-utils answer it with [`write_version`].
    pub fn version_requested(&self) -> bool {
        self.has(&["V", "version"])
    }

    /// The value of the last of `names` given.
    pub fn value(&self, names: &[&str]) -> Option<&str> {
        self.opts
            .iter()
            .rev()
            .find(|(n, _)| names.contains(&n.as_str()))
            .and_then(|(_, v)| v.as_deref())
    }

    /// The first option not in `known`, written as typed.
    pub fn unknown(&self, known: &[&str]) -> Option<String> {
        self.opts
            .iter()
            .find(|(n, _)| !known.contains(&n.as_str()))
            .map(|(n, _)| {
                if n.len() == 1 {
                    format!("-{n}")
                } else {
                    format!("--{n}")
                }
            })
    }
}

/// Scans `args`. `with_value` names the flags that take a value.
///
/// # Errors
/// A flag that needs a value has none.
pub fn parse(args: &[String], with_value: &[&str]) -> Result<Parsed, String> {
    let mut p = Parsed::default();
    let mut it = args.iter();
    while let Some(a) = it.next() {
        if a == "--" {
            p.pos.extend(it.by_ref().cloned());
        } else if let Some(long) = a.strip_prefix("--") {
            let (name, inline) = match long.split_once('=') {
                Some((n, v)) => (n, Some(v.to_string())),
                None => (long, None),
            };
            let value = if with_value.contains(&name) {
                Some(
                    inline
                        .or_else(|| it.next().cloned())
                        .ok_or(format!("--{name} needs a value"))?,
                )
            } else {
                None
            };
            p.opts.push((name.to_string(), value));
        } else if a.len() > 1 && a.starts_with('-') {
            let chars = a[1..].char_indices();
            for (i, c) in chars {
                let name = c.to_string();
                if with_value.contains(&name.as_str()) {
                    let tail = &a[1 + i + c.len_utf8()..];
                    let v = if tail.is_empty() {
                        it.next().cloned().ok_or(format!("-{c} needs a value"))?
                    } else {
                        tail.to_string()
                    };
                    p.opts.push((name, Some(v)));
                    break;
                }
                p.opts.push((name, None));
            }
        } else {
            p.pos.push(a.clone());
        }
    }
    Ok(p)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn s(v: &[&str]) -> Vec<String> {
        v.iter().map(|x| x.to_string()).collect()
    }

    #[test]
    fn combined_shorts_repeat_and_values_attach() {
        let p = parse(
            &s(&["-ISSv", "-Fx%y", "a", "--format", "z", "--", "-q"]),
            &["F", "format"],
        )
        .unwrap();
        assert_eq!(p.count(&["S"]), 2);
        assert!(p.has(&["I"]) && p.has(&["v"]));
        assert_eq!(p.value(&["F", "format"]), Some("z"));
        assert_eq!(p.pos, s(&["a", "-q"]));
    }

    #[test]
    fn missing_value_and_unknown_flag() {
        assert!(parse(&s(&["-F"]), &["F"]).is_err());
        let p = parse(&s(&["-Iz", "--bogus"]), &[]).unwrap();
        assert_eq!(p.unknown(&["I"]), Some("-z".to_string()));
    }
}
