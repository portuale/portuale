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

/// Hashes `path` with each name in `hashes` (any of
/// [`crate::MANIFEST_HASH_NAMES`], case-insensitive); any other name
/// warns on stderr and is dropped, never refused.
// Portage: manifest.py:147-170, repository/config.py:1631-1650
pub fn hash_file(path: &Path, hashes: &[String]) -> Result<DistfileDigests, String> {
    let mut wanted: Vec<(String, crate::ManifestHasher)> = Vec::new();
    for name in hashes {
        match crate::canonical_manifest_hash(name) {
            Some(canonical) => {
                if wanted.iter().any(|(have, _)| have == canonical) {
                    continue;
                }
                // Only table names reach here, so the hasher always exists.
                if let Some(hasher) = crate::ManifestHasher::new(canonical) {
                    wanted.push((canonical.to_string(), hasher));
                }
            }
            // Portage intersects the request with its valid keys instead
            // of refusing it, so `digest` stays rc 0 on unknown names.
            None => eprintln!("!!! warning: unsupported Manifest hash {name:?}; skipping it"),
        }
    }
    let mut file = std::fs::File::open(path).map_err(|e| format!("{}: {e}", path.display()))?;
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
        for (_, hasher) in &mut wanted {
            hasher.update(&buffer[..n]);
        }
    }
    let mut out = std::collections::HashMap::new();
    for (canonical, hasher) in wanted {
        out.insert(canonical, hasher.finalize());
    }
    Ok(DistfileDigests { size, hashes: out })
}

/// One Manifest line, `TAG path size HASH hex ...`; the pairs render in
/// the order given (callers pass them sorted by name). `path` is written
/// as given, so a caller with escapable names escapes first.
pub fn entry_line(tag: &str, path: &str, size: u64, hashes: &[(String, String)]) -> String {
    let mut line = format!("{tag} {path} {size}");
    for (hash, value) in hashes {
        line.push_str(&format!(" {hash} {value}"));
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
            .map(|((kind, name), digests)| {
                let mut pairs: Vec<(String, String)> = digests
                    .hashes
                    .iter()
                    .map(|(hash, value)| (hash.clone(), value.clone()))
                    .collect();
                pairs.sort();
                entry_line(kind.tag(), name, digests.size, &pairs) + "\n"
            })
            .collect()
    }
}

/// The hashes named by `manifest-hashes` in `metadata/layout.conf`:
/// upper case, sorted, deduplicated, unknown names dropped. Falls back
/// to BLAKE2B and SHA512 when the file names none.
pub fn layout_hashes(repo: &Path) -> Vec<String> {
    let text = std::fs::read_to_string(repo.join("metadata/layout.conf")).unwrap_or_default();
    let mut v: Vec<String> = text
        .lines()
        .find_map(|l| {
            let (k, val) = l.split_once('=')?;
            (k.trim() == "manifest-hashes").then(|| val.to_string())
        })
        .map(|val| {
            val.split_whitespace()
                .map(str::to_uppercase)
                .filter(|n| crate::canonical_manifest_hash(n).is_some())
                .collect()
        })
        .unwrap_or_default();
    if v.is_empty() {
        v = ["BLAKE2B", "SHA512"].map(String::from).to_vec();
    }
    v.sort();
    v.dedup();
    v
}

/// Writes `bytes` to `path` through a temporary file in the same
/// directory and a rename (mode 0644).
pub fn write_atomic(path: &Path, bytes: &[u8]) -> Result<(), String> {
    let dir = path.parent().ok_or("no parent directory")?;
    let name = path
        .file_name()
        .map_or_else(String::new, |n| n.to_string_lossy().into_owned());
    let tmp = dir.join(format!(".{name}.tmp{}", std::process::id()));
    let result = std::fs::write(&tmp, bytes)
        .and_then(|()| {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&tmp, std::fs::Permissions::from_mode(0o644))
        })
        .and_then(|()| std::fs::rename(&tmp, path));
    if let Err(e) = result {
        let _ = std::fs::remove_file(&tmp);
        return Err(format!("{}: {e}", path.display()));
    }
    Ok(())
}

/// Writes `text` to `path` through [`write_atomic`]. Returns `false` and
/// writes nothing when `path` already holds exactly these bytes.
pub fn write_if_changed(path: &Path, text: &str) -> Result<bool, String> {
    if std::fs::read(path).is_ok_and(|old| old == text.as_bytes()) {
        return Ok(false);
    }
    write_atomic(path, text.as_bytes())?;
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

    /// Literals from `printf 'hello' | b2sum` (also `sha512sum`, the old
    /// two), `printf 'hello' | md5sum` (also `sha1sum`, `sha256sum`), and
    /// `printf 'hello' | python3 -c 'import hashlib,sys;
    /// print(hashlib.new(sys.argv[1], sys.stdin.buffer.read()).hexdigest())'
    /// blake2s` (also `ripemd160`, `sha3_256`, `sha3_512` -- identical to
    /// Portage's `perform_checksum`), plus Portage's own
    /// `perform_checksum('WHIRLPOOL')` on a file holding `hello`
    /// (WHIRLPOOL, which host `hashlib` lacks; `LLM/evidence/02.941`).
    #[test]
    fn hash_file_matches_known_digests() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("f");
        std::fs::write(&file, "hello").unwrap();
        let got = hash_file(
            &file,
            &crate::MANIFEST_HASH_NAMES
                .iter()
                .map(|s| s.to_string())
                .collect::<Vec<_>>(),
        )
        .unwrap();
        assert_eq!(got.size, 5);
        let case: &[(&str, &str)] = &[
            (
                "BLAKE2B",
                "e4cfa39a3d37be31c59609e807970799caa68a19bfaa15135f165085e01d41a65ba1e1b146aeb6bd0092b49eac214c103ccfa3a365954bbbe52f74a2b3620c94",
            ),
            (
                "BLAKE2S",
                "19213bacc58dee6dbde3ceb9a47cbb330b3d86f8cca8997eb00be456f140ca25",
            ),
            ("MD5", "5d41402abc4b2a76b9719d911017c592"),
            ("RMD160", "108f07b8382412612c048d07d13f814118445acd"),
            ("SHA1", "aaf4c61ddcc5e8a2dabede0f3b482cd9aea9434d"),
            (
                "SHA256",
                "2cf24dba5fb0a30e26e83b2ac5b9e29e1b161e5c1fa7425e73043362938b9824",
            ),
            (
                "SHA3_256",
                "3338be694f50c5f338814986cdf0686453a888b84f424d792af4b9202398f392",
            ),
            (
                "SHA3_512",
                "75d527c368f2efe848ecf6b073a36767800805e9eef2b1857d5f984f036eb6df891d75f72d9b154518c1cd58835286d1da9a38deba3de98b5a53e5ed78a84976",
            ),
            (
                "SHA512",
                "9b71d224bd62f3785d96d46ad3ea3d73319bfbc2890caadae2dff72519673ca72323c3d99ba5c11d7c7acc6e14b8c5da0c4663475c2e5c3adef46f73bcdec043",
            ),
            (
                "WHIRLPOOL",
                "0a25f55d7308eca6b9567a7ed3bd1b46327f0f1ffdc804dd8bb5af40e88d78b88df0d002a89e2fdbd5876c523f1b67bc44e9f87047598e7548298ea1c81cfd73",
            ),
        ];
        assert_eq!(got.hashes.len(), crate::MANIFEST_HASH_NAMES.len());
        for (name, hex) in case {
            assert_eq!(&got.hashes[*name], hex, "{name}");
        }
    }

    /// Portage drops a `manifest-hashes` name outside its valid keys with
    /// a warning, never a refusal (`LLM/evidence/02.941`: the `FOO256`
    /// run wrote the remaining hashes, rc 0).
    #[test]
    fn unsupported_hash_name_is_warned_and_dropped_never_refused() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("f");
        std::fs::write(&file, "hello").unwrap();
        let got = hash_file(&file, &["BLAKE2B".into(), "FOO256".into()]).unwrap();
        assert_eq!(got.size, 5);
        assert!(got.hashes.contains_key("BLAKE2B"));
        assert!(!got.hashes.contains_key("FOO256"));
        // Only unknown names: size with no hashes, still `Ok`.
        let got = hash_file(&file, &["FOO256".into()]).unwrap();
        assert_eq!(got.size, 5);
        assert!(got.hashes.is_empty());
        // Lowercase input is canonicalized to the uppercase key.
        let got = hash_file(&file, &["sha256".into()]).unwrap();
        assert_eq!(
            got.hashes["SHA256"],
            "2cf24dba5fb0a30e26e83b2ac5b9e29e1b161e5c1fa7425e73043362938b9824"
        );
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
    fn write_atomic_keeps_bytes_verbatim_and_leaves_no_temp_file() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("Manifest.gz");
        // Not valid UTF-8 on purpose: the writer takes bytes, not text.
        let bytes: &[u8] = &[0x1f, 0x8b, 0x08, 0xff, 0xfe];
        write_atomic(&path, bytes).unwrap();
        assert_eq!(std::fs::read(&path).unwrap(), bytes);
        assert_eq!(
            std::fs::read_dir(dir.path()).unwrap().count(),
            1,
            "temp file left behind"
        );
        write_atomic(&path, b"v2").unwrap();
        assert_eq!(std::fs::read(&path).unwrap(), b"v2");
    }

    #[test]
    fn layout_hashes_defaults_and_reads_layout_conf() {
        let dir = tempfile::tempdir().unwrap();
        let repo = dir.path();
        assert_eq!(layout_hashes(repo), vec!["BLAKE2B", "SHA512"]);
        std::fs::create_dir_all(repo.join("metadata")).unwrap();
        std::fs::write(repo.join("metadata/layout.conf"), "masters =\n").unwrap();
        assert_eq!(layout_hashes(repo), vec!["BLAKE2B", "SHA512"]);
        std::fs::write(
            repo.join("metadata/layout.conf"),
            "masters =\nmanifest-hashes = sha512 md5 FOO256\n",
        )
        .unwrap();
        assert_eq!(layout_hashes(repo), vec!["MD5", "SHA512"]);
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
