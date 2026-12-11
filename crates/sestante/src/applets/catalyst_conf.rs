//! `catalyst.conf` of catalyst 4.2.0: a TOML file whose keys are limited to a
//! fixed list. Missing keys take the program's defaults.

use toml_edit::{DocumentMut, Item, Value};

/// `(key, default)`; `None` means the key has no default. From
/// `valid_config_file_values` and `confdefaults` in `catalyst/defaults.py`.
pub const KEYS: &[(&str, Option<&str>)] = &[
    ("binhost", Some("")),
    ("compression_mode", Some("lbzip2")),
    ("digest_format", Some("linux")),
    ("digests", None),
    ("distcc_hosts", None),
    ("distdir", Some("/var/cache/distfiles")),
    ("envscript", None),
    ("envvars", None),
    ("jobs", None),
    ("jobserver-fifo", None),
    ("load-average", None),
    ("options", Some("")),
    ("port_logdir", None),
    ("repo_basedir", Some("/var/db/repos")),
    ("repo_name", Some("gentoo")),
    (
        "repo_openpgp_key_path",
        Some("/usr/share/openpgp-keys/gentoo-release.asc"),
    ),
    ("repos_storedir", Some("%(storedir)s/repos")),
    ("sharedir", Some("/usr/share/catalyst")),
    ("storedir", Some("/var/tmp/catalyst")),
    ("target_distdir", Some("/var/cache/distfiles")),
    ("target_logdir", Some("/var/log/portuale")),
    ("target_pkgdir", Some("/var/cache/binpkgs")),
    ("var_tmpfs_portage", None),
];

/// The `(key, value)` pairs of one configuration file.
pub type Layer = Vec<(String, String)>;

/// The effective configuration.
pub struct Conf {
    /// `(key, value, from_file)` for every key that has a value.
    pub values: Vec<(String, String, bool)>,
}

impl Conf {
    pub fn get(&self, key: &str) -> Option<&str> {
        self.values
            .iter()
            .find(|(k, ..)| k == key)
            .map(|(_, v, _)| v.as_str())
    }

    /// Whether the `options` list holds `name`.
    pub fn has_option(&self, name: &str) -> bool {
        self.get("options")
            .is_some_and(|o| o.split_whitespace().any(|w| w == name))
    }
}

fn show(v: &Value) -> String {
    match v {
        Value::String(s) => s.value().clone(),
        Value::Array(a) => a.iter().map(show).collect::<Vec<_>>().join(" "),
        other => other.to_string().trim().to_string(),
    }
}

/// Replaces `%(name)s` in the string values, up to four levels deep.
fn substitute(values: &mut [(String, String, bool)]) {
    for _ in 0..4 {
        let snap: Vec<(String, String)> = values
            .iter()
            .map(|(k, v, _)| (k.clone(), v.clone()))
            .collect();
        for (_, v, _) in values.iter_mut() {
            for (k, val) in &snap {
                *v = v.replace(&format!("%({k})s"), val);
            }
        }
    }
}

/// The line a top-level key is written on (0 when it cannot be found).
fn line_of_key(text: &str, key: &str) -> usize {
    text.lines()
        .position(|l| {
            l.strip_prefix(key)
                .is_some_and(|r| r.trim_start().starts_with('='))
        })
        .map_or(0, |i| i + 1)
}

/// One layer: the keys of one file. `Err` is `(line, message)` findings; an
/// unknown key is an error, as in catalyst.
pub fn read(text: &str) -> Result<Layer, Vec<(usize, String)>> {
    let doc: DocumentMut = text.parse().map_err(|e: toml_edit::TomlError| {
        let line = e.span().map_or(0, |s| {
            text[..s.start.min(text.len())].matches('\n').count() + 1
        });
        vec![(line, e.message().to_string())]
    })?;
    let mut bad = Vec::new();
    let mut file = Vec::new();
    for (k, item) in doc.iter() {
        let line = line_of_key(text, k);
        if !KEYS.iter().any(|(n, _)| *n == k) {
            bad.push((line, format!("unknown option '{k}'")));
        } else if let Item::Value(v) = item {
            file.push((k.to_string(), show(v)));
        } else {
            bad.push((line, format!("'{k}' must be a plain value or a list")));
        }
    }
    if bad.is_empty() { Ok(file) } else { Err(bad) }
}

/// The effective configuration: later layers win, then the defaults.
pub fn build(layers: &[Layer]) -> Conf {
    let mut values = Vec::new();
    for (k, default) in KEYS {
        let from_file = layers
            .iter()
            .rev()
            .find_map(|l| l.iter().find(|(n, _)| n == k));
        if let Some((_, v)) = from_file {
            values.push(((*k).to_string(), v.clone(), true));
        } else if let Some(d) = default {
            values.push(((*k).to_string(), (*d).to_string(), false));
        }
    }
    substitute(&mut values);
    Conf { values }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn file_values_defaults_and_substitution() {
        let l =
            read("storedir = \"/srv/cat\"\noptions = [\"autoresume\", \"pkgcache\"]\n").unwrap();
        let c = build(&[l]);
        assert_eq!(c.get("storedir"), Some("/srv/cat"));
        assert_eq!(c.get("repos_storedir"), Some("/srv/cat/repos"));
        assert!(c.has_option("pkgcache") && !c.has_option("ccache"));
        assert_eq!(c.get("jobs"), None);
    }

    #[test]
    fn unknown_keys_and_syntax_errors_carry_lines() {
        let e = read("storedir = \"/a\"\nbogus = 1\n").err().unwrap();
        assert_eq!(e, vec![(2, "unknown option 'bogus'".to_string())]);
        assert_eq!(read("a = \n").err().unwrap()[0].0, 1);
    }
}
