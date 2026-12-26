//! Keeping the image's hard links on the merged filesystem.

use crate::ebuild_merge::*;
use std::collections::HashMap;
use std::os::unix::fs::MetadataExt;

/// Device and inode number.
type FileId = (u64, u64);

/// The destinations this merge wrote for each hard-linked file of the image.
#[derive(Default)]
pub(crate) struct Hardlinks(HashMap<FileId, Vec<(PathBuf, FileId)>>);

impl Hardlinks {
    /// [`replace_file_atomic`], except that a later name of an image file
    /// already merged is linked to that merge instead of copied. A link that
    /// fails (another filesystem) falls back to the copy.
    ///
    /// # Errors
    ///
    /// Returns `Err` when `src` is unreadable or `dest` cannot be replaced.
    // Portage: movefile.py, movefile (hardlink_candidates)
    pub(crate) fn install(
        &mut self,
        src: &Path,
        dest: &Path,
        mtime: i64,
        xattrs: &XattrPolicy,
    ) -> Result<(), String> {
        let meta = std::fs::metadata(src).map_err(|e| format!("{}: {e}", src.display()))?;
        if meta.nlink() < 2 {
            return replace_file_atomic(src, dest, mtime, xattrs);
        }
        drop_setid_bits_if_hardlinked(dest).map_err(|e| format!("{}: {e}", dest.display()))?;
        let written = self.0.entry((meta.dev(), meta.ino())).or_default();
        if !link_atomic(written, dest)? {
            replace_file_atomic(src, dest, mtime, xattrs)?;
        }
        if let Some(id) = file_id(dest) {
            written.push((dest.to_path_buf(), id));
        }
        Ok(())
    }
}

fn file_id(path: &Path) -> Option<FileId> {
    std::fs::symlink_metadata(path)
        .ok()
        .map(|m| (m.dev(), m.ino()))
}

/// Replaces `dest` with a hard link to the first candidate that still is the
/// file written for it and accepts a link. `false` when none does.
fn link_atomic(candidates: &[(PathBuf, FileId)], dest: &Path) -> Result<bool, String> {
    if candidates.is_empty() {
        return Ok(false);
    }
    let tmp = unique_sibling_path(dest)?;
    for (candidate, id) in candidates {
        if file_id(candidate) != Some(*id) || std::fs::hard_link(candidate, &tmp).is_err() {
            continue;
        }
        let renamed = std::fs::rename(&tmp, dest)
            .map_err(|e| format!("{} -> {}: {e}", tmp.display(), dest.display()));
        // `rename` does nothing when `dest` already is that file, and a
        // failed one leaves the temporary too.
        let _ = std::fs::remove_file(&tmp);
        return renamed.map(|()| true);
    }
    Ok(false)
}
