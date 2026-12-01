//! Writing a package `Manifest` in the byte format Portage reads: hashing a
//! file with a named hash list, one line per entry, sorted rendering and an
//! atomic write that skips identical bytes.
// Portage: manifest.py, Manifest2Entry.__str__, write

use crate::DistfileDigests;
use std::collections::BTreeMap;
use std::io::Read;
use std::path::Path;

/// Entry types of a package-directory `Manifest`, in the order Portage
/// writes them (`AUX < DIST < EBUILD < MISC`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum EntryType {
    Aux,
    Dist,
    Ebuild,
    Misc,
}

impl EntryType {
    fn tag(self) -> &'static str {
        match self {
            EntryType::Aux => "AUX",
            EntryType::Dist => "DIST",
            EntryType::Ebuild => "EBUILD",
            EntryType::Misc => "MISC",
        }
    }

    fn from_tag(tag: &str) -> Option<Self> {
        [Self::Aux, Self::Dist, Self::Ebuild, Self::Misc]
            .into_iter()
            .find(|t| t.tag() == tag)
    }
}

/// Hashes `path` with each name in `hashes` (`BLAKE2B`, `SHA512`); any
/// other name is an error naming it.
pub fn hash_file(path: &Path, hashes: &[String]) -> Result<DistfileDigests, String> {
    use blake2::Digest as _;
    for name in hashes {
        if !matches!(name.as_str(), "BLAKE2B" | "SHA512") {
            return Err(format!(
                "unsupported Manifest hash {name:?}: portuale computes only BLAKE2B and SHA512"
            ));
        }
    }
    let mut file = std::fs::File::open(path).map_err(|e| format!("{}: {e}", path.display()))?;
    let mut blake2b = blake2::Blake2b512::new();
    let mut sha512 = sha2::Sha512::new();
    let mut size = 0u64;
    let mut buffer = [0u8; 64 * 1024];
    loop {
        let n = file
            .read(&mut buffer)
            .map_err(|e| format!("{}: {e}", path.display()))?;
        if n == 0 {
            break;
        }
        size += n as u64;
        blake2b.update(&buffer[..n]);
        sha512.update(&buffer[..n]);
    }
    let (blake2b, sha512) = (blake2b.finalize(), sha512.finalize());
    let mut out = std::collections::HashMap::new();
    for name in hashes {
        let hex = match name.as_str() {
            "BLAKE2B" => crate::to_hex(&blake2b),
            _ => crate::to_hex(&sha512),
        };
        out.insert(name.clone(), hex);
    }
    Ok(DistfileDigests { size, hashes: out })
}

/// `TYPE name size HASH hex ...`: size first, hash names sorted.
pub fn entry_line(kind: EntryType, name: &str, digests: &DistfileDigests) -> String {
    let mut names: Vec<&String> = digests.hashes.keys().collect();
    names.sort();
    let mut line = format!("{} {name} {}", kind.tag(), digests.size);
    for hash in names {
        line.push_str(&format!(" {hash} {}", digests.hashes[hash]));
    }
    line
}

/// The entries of one `Manifest`, kept sorted by type then name.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct ManifestEntries {
    pub map: BTreeMap<(EntryType, String), DistfileDigests>,
}

impl ManifestEntries {
    /// Reads a package `Manifest`; a missing file is empty. A line whose
    /// tag is not `AUX DIST EBUILD MISC` is refused, naming it, rather than
    /// silently dropped.
    pub fn read(path: &Path) -> Result<Self, String> {
        let text = match std::fs::read_to_string(path) {
            Ok(text) => text,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Self::default()),
            Err(e) => return Err(format!("{}: {e}", path.display())),
        };
        let mut entries = Self::default();
        for (number, line) in text.lines().enumerate() {
            let parts: Vec<&str> = line.split_whitespace().collect();
            if parts.is_empty() {
                continue;
            }
            let bad = || {
                format!(
                    "{}:{}: cannot keep Manifest line {line:?} (only AUX, DIST, EBUILD and MISC entries are written)",
                    path.display(),
                    number + 1
                )
            };
            let kind = EntryType::from_tag(parts[0]).ok_or_else(bad)?;
            let size = parts
                .get(2)
                .and_then(|s| s.parse::<u64>().ok())
                .ok_or_else(bad)?;
            let hashes = parts[3..]
                .chunks(2)
                .filter(|pair| pair.len() == 2)
                .map(|pair| (pair[0].to_string(), pair[1].to_string()))
                .collect();
            entries.map.insert(
                (kind, parts[1].to_string()),
                DistfileDigests { size, hashes },
            );
        }
        Ok(entries)
    }

    /// One line per entry, `\n` after each; empty when there are none.
    pub fn render(&self) -> String {
        self.map
            .iter()
            .map(|((kind, name), digests)| entry_line(*kind, name, digests) + "\n")
            .collect()
    }
}

/// Writes `text` to `path` through a temporary file and a rename (mode
/// 0644). Returns `false` and writes nothing when `path` already holds
/// exactly these bytes.
pub fn write_if_changed(path: &Path, text: &str) -> Result<bool, String> {
    if std::fs::read(path).is_ok_and(|old| old == text.as_bytes()) {
        return Ok(false);
    }
    let tmp = path.with_extension("portuale-tmp");
    let result = std::fs::write(&tmp, text)
        .and_then(|()| {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&tmp, std::fs::Permissions::from_mode(0o644))
        })
        .and_then(|()| std::fs::rename(&tmp, path));
    if let Err(e) = result {
        let _ = std::fs::remove_file(&tmp);
        return Err(format!("{}: {e}", path.display()));
    }
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn digests(size: u64, pairs: &[(&str, &str)]) -> DistfileDigests {
        DistfileDigests {
            size,
            hashes: pairs
                .iter()
                .map(|(k, v)| (k.to_string(), v.to_string()))
                .collect(),
        }
    }

    /// Portage `Manifest2Entry.__str__` (manifest.py:91-95) and `write`
    /// (:258-260): hash names sorted, entries sorted by type then name.
    #[test]
    fn render_sorts_types_names_and_hash_names() {
        let mut entries = ManifestEntries::default();
        let d = digests(3, &[("SHA512", "bb"), ("BLAKE2B", "aa")]);
        entries
            .map
            .insert((EntryType::Misc, "metadata.xml".into()), d.clone());
        entries
            .map
            .insert((EntryType::Dist, "z.tar".into()), d.clone());
        entries
            .map
            .insert((EntryType::Dist, "a.tar".into()), d.clone());
        entries.map.insert((EntryType::Aux, "p.patch".into()), d);
        assert_eq!(
            entries.render(),
            "AUX p.patch 3 BLAKE2B aa SHA512 bb\n\
             DIST a.tar 3 BLAKE2B aa SHA512 bb\n\
             DIST z.tar 3 BLAKE2B aa SHA512 bb\n\
             MISC metadata.xml 3 BLAKE2B aa SHA512 bb\n"
        );
    }

    #[test]
    fn render_of_an_empty_set_is_empty() {
        assert_eq!(ManifestEntries::default().render(), "");
    }

    /// `printf 'hello' | b2sum` / `sha512sum`.
    #[test]
    fn hash_file_matches_known_digests() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("f");
        std::fs::write(&file, "hello").unwrap();
        let got = hash_file(&file, &["BLAKE2B".into(), "SHA512".into()]).unwrap();
        assert_eq!(got.size, 5);
        assert_eq!(
            got.hashes["BLAKE2B"],
            "e4cfa39a3d37be31c59609e807970799caa68a19bfaa15135f165085e01d41a65ba1e1b146aeb6bd0092b49eac214c103ccfa3a365954bbbe52f74a2b3620c94"
        );
        assert_eq!(
            got.hashes["SHA512"],
            "9b71d224bd62f3785d96d46ad3ea3d73319bfbc2890caadae2dff72519673ca72323c3d99ba5c11d7c7acc6e14b8c5da0c4663475c2e5c3adef46f73bcdec043"
        );
    }

    #[test]
    fn unsupported_hash_name_is_an_error_naming_it() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("f");
        std::fs::write(&file, "x").unwrap();
        let err = hash_file(&file, &["WHIRLPOOL".into()]).unwrap_err();
        assert!(err.contains("WHIRLPOOL"), "{err}");
    }

    #[test]
    fn write_if_changed_skips_identical_bytes() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("Manifest");
        assert!(write_if_changed(&path, "DIST a 1\n").unwrap());
        assert!(!write_if_changed(&path, "DIST a 1\n").unwrap());
        assert!(write_if_changed(&path, "DIST a 2\n").unwrap());
    }

    #[test]
    fn write_leaves_no_temp_file_on_error() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("missing-dir/Manifest");
        assert!(write_if_changed(&path, "x\n").is_err());
        assert!(std::fs::read_dir(dir.path()).unwrap().next().is_none());
    }

    #[test]
    fn read_refuses_a_foreign_tag_naming_the_line() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("Manifest");
        std::fs::write(&path, "DIST a 1 SHA512 aa\nDATA x 1 SHA512 bb\n").unwrap();
        let err = ManifestEntries::read(&path).unwrap_err();
        assert!(err.contains(":2:") && err.contains("DATA x 1"), "{err}");
    }

    #[test]
    fn read_round_trips_what_render_wrote() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("Manifest");
        let mut entries = ManifestEntries::default();
        entries.map.insert(
            (EntryType::Dist, "a".into()),
            digests(1, &[("SHA512", "aa")]),
        );
        std::fs::write(&path, entries.render()).unwrap();
        assert_eq!(ManifestEntries::read(&path).unwrap(), entries);
    }
}
