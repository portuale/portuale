// Records the commit the workspace is built from as `PORTUALE_COMMIT`, for
// `--version`. A builder without `.git` (a container, a source archive) sets
// the variable itself; otherwise the value is `unknown`.

use std::path::Path;
use std::process::Command;

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-env-changed=PORTUALE_COMMIT");
    let commit = std::env::var("PORTUALE_COMMIT")
        .ok()
        .filter(|c| !c.is_empty())
        .or_else(checkout_head)
        .unwrap_or_else(|| "unknown".into());
    println!("cargo:rustc-env=PORTUALE_COMMIT={commit}");
}

/// `HEAD` of this checkout, and a rerun whenever it moves. `None` outside git,
/// or when the enclosing repository is not this workspace.
fn checkout_head() -> Option<String> {
    let workspace = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let git = |args: &[&str]| {
        let out = Command::new("git")
            .args(args)
            .current_dir(&workspace)
            .output()
            .ok()
            .filter(|o| o.status.success())?;
        Some(String::from_utf8_lossy(&out.stdout).trim().to_string())
    };
    let top = git(&["rev-parse", "--show-toplevel"])?;
    if Path::new(&top).canonicalize().ok()? != workspace.canonicalize().ok()? {
        return None;
    }
    // The reflog gains a line on every commit, checkout and reset. A path that
    // does not exist would rerun the script on every build.
    for name in ["HEAD", "logs/HEAD"] {
        let path = workspace.join(git(&["rev-parse", "--git-path", name])?);
        if path.exists() {
            println!("cargo:rerun-if-changed={}", path.display());
        }
    }
    git(&["rev-parse", "--short=12", "HEAD"])
}
