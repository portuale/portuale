use std::io::Write as _;
use std::path::Path;
use std::process::{Command, Stdio};

/// Writes an executable script, for tests.
///
/// A child process does the writing: a file this process had open for writing
/// can be inherited by another thread's fork, and running it then fails with
/// "Text file busy".
///
/// # Panics
///
/// Panics when the script cannot be written.
pub fn write_exec(path: &Path, text: impl AsRef<[u8]>) {
    let mut child = Command::new("sh")
        .args(["-c", r#"cat > "$1" && chmod 755 "$1""#, "sh"])
        .arg(path)
        .stdin(Stdio::piped())
        .spawn()
        .unwrap();
    child
        .stdin
        .take()
        .unwrap()
        .write_all(text.as_ref())
        .unwrap();
    assert!(child.wait().unwrap().success(), "{}", path.display());
}
