//! The ways one installed path can be spelled in a `CONTENTS` file.

use std::path::Path;

/// `path` and, when its directory is reached through a symlink, the same
/// file under the directory's real path (`/usr/lib64/x` for `/usr/lib/x`).
/// `path` is install-relative (`/usr/lib/x`), `root` the installation root.
pub fn spellings(path: &str, root: &Path) -> Vec<String> {
    let mut v = vec![path.to_string()];
    let p = Path::new(path);
    let (Some(parent), Some(base)) = (p.parent(), p.file_name()) else {
        return v;
    };
    let real_root = std::fs::canonicalize(root).unwrap_or_else(|_| root.to_path_buf());
    let on_disk = root.join(parent.strip_prefix("/").unwrap_or(parent));
    if let Ok(real) = std::fs::canonicalize(on_disk)
        && let Ok(under) = real.strip_prefix(&real_root)
    {
        let alt = Path::new("/")
            .join(under)
            .join(base)
            .to_string_lossy()
            .into_owned();
        if alt != path {
            v.push(alt);
        }
    }
    v
}
