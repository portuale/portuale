// The `$PKGDIR` directory-scan fallback (Portage: `bintree._populate_local`).
// Every other binary-package path here is `<pkgdir>/Packages`-index driven,
// so a `gpkg`/`xpak` *listed in an index* already resolves. When `$PKGDIR`
// holds binpkg *files* but no `Packages`, each file's own embedded metadata
// is read instead, with a per-format reader (`read_gpkg_metadata` for
// `.gpkg.tar`, `read_xpak_metadata` for `.tbz2`/`.xpak`). The scan output
// becomes `portage_profile::Config::scanned_binpkgs`, never written back
// to `Packages`.

use portage_util::TempDir;

mod digest;
mod extract;
mod gpg;
mod index_write;
mod inner;
mod local_index;
mod manifest;
mod metadata;
mod outer;
mod xpak_write;

#[cfg(test)]
mod tests;

pub use digest::*;
pub use extract::*;
pub use gpg::*;
pub use index_write::*;
pub use inner::*;
pub use local_index::*;
pub use manifest::*;
pub use metadata::*;
pub use outer::*;
pub use xpak_write::*;

/// A merged file's extended attributes: same-device rename keeps every
/// xattr; cross-device copy carries them only under `FEATURES=xattr`,
/// minus `PORTAGE_XATTR_EXCLUDE`.
/// Portage: lib/portage/util/movefile.py, movefile
#[derive(Debug, Clone, Default)]
pub struct XattrPolicy {
    /// Whether `FEATURES` carries `xattr`.
    pub enabled: bool,
    /// `PORTAGE_XATTR_EXCLUDE` patterns.
    pub exclude: String,
}

use std::collections::HashMap;

use std::fs;

use std::io::Read;

use std::path::{Path, PathBuf};

use std::process::{Command, Stdio};

/// Why reading one binpkg file failed: `Invalid` (not a valid/usable
/// binpkg; the scan warns and skips the file) or `Fatal` (the read
/// itself failed; the scan aborts).
// Portage: `bintree._populate_local`'s caller.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BinpkgError {
    /// The scan warns and drops the file.
    Invalid(String),
    /// The scan stops with the message.
    Fatal(String),
}

impl BinpkgError {
    /// The message, without the class.
    pub fn message(&self) -> &str {
        match self {
            BinpkgError::Invalid(message) | BinpkgError::Fatal(message) => message,
        }
    }
}

impl std::fmt::Display for BinpkgError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.message())
    }
}

/// Existing `Result<_, String>` callers (the merge path, `--info`) keep
/// working through `?`; only the populate scan inspects the class.
impl From<BinpkgError> for String {
    fn from(error: BinpkgError) -> String {
        error.to_string()
    }
}

/// The `.tar<ext>` suffixes map to a compression method, paired with
/// that method's decompress argv (`{JOBS}` -> `0` means all cores).
// Portage: `gpkg.gpkg.ext_list`, `util/compression_probe._compressors`.
fn gpkg_compressions() -> &'static [(&'static str, &'static [&'static str])] {
    &[
        (".gz", &["gzip", "-dc"]),
        (".bz2", &["bzip2", "-dc"]),
        (".lz4", &["lz4", "-dc"]),
        (".lz", &["lzip", "-dc"]),
        (".lzo", &["lzop", "-dc"]),
        (".xz", &["xz", "-T0", "-dc"]),
        (".zst", &["zstd", "-dc", "--long=31"]),
    ]
}

/// Given an inner member's basename, return `Some(None)` for exactly
/// `<want>.tar`, `Some(Some(decompress_argv))` for `<want>.tar<ext>`
/// with a known `ext`, or `None` if it names something else.
// Portage: `gpkg._extract_filename_compression`.
pub fn classify_inner_member(
    want: &str,
    member_basename: &str,
) -> Option<Option<&'static [&'static str]>> {
    let plain = format!("{want}.tar");
    if member_basename == plain {
        return Some(None);
    }
    for (ext, argv) in gpkg_compressions() {
        if member_basename == format!("{plain}{ext}") {
            return Some(Some(*argv));
        }
    }
    None
}

/// A private directory, always newly made, removed when the guard drops.
struct ScratchDir(tempfile::TempDir);

impl ScratchDir {
    fn new(tag: &str) -> Result<Self, String> {
        Self::make(&std::env::temp_dir(), &format!("portuale-{tag}-"))
    }
    /// A staging directory inside `parent`: same filesystem, so moving
    /// entries out of it into `parent` is a rename. The dot prefix keeps
    /// it out of the moved entries' way; the guard removes it however the
    /// unpack goes.
    fn new_in(parent: &Path, tag: &str) -> Result<Self, String> {
        Self::make(parent, &format!(".portuale-{tag}-"))
    }
    fn make(parent: &Path, prefix: &str) -> Result<Self, String> {
        use std::os::unix::fs::PermissionsExt as _;
        tempfile::Builder::new()
            .prefix(prefix)
            .permissions(fs::Permissions::from_mode(0o700))
            .tempdir_in(parent)
            .map(Self)
            .map_err(|e| format!("{}: {e}", parent.display()))
    }
    fn path(&self) -> &Path {
        self.0.path()
    }
}

#[cfg(test)]
mod scratch_dir_tests {
    use super::*;

    /// The scratch holds a package's files, so no other user may enter it.
    #[test]
    fn a_scratch_dir_is_private() {
        use std::os::unix::fs::PermissionsExt;
        let dir = ScratchDir::new("mode-probe").unwrap();
        let mode = fs::metadata(dir.path()).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o700);
    }
}
