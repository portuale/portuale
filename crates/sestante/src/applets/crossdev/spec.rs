//! The toolchain spec file behind `--spec`: one `KEY=VALUE` per line.

use super::tuple::parse_tuple;
use super::version_ok;

/// What a spec file says; a key that is absent leaves its field `None`.
#[derive(Debug, Default)]
pub(super) struct Spec {
    pub(super) target: Option<String>,
    pub(super) binutils: Option<String>,
    pub(super) gcc: Option<String>,
    pub(super) libc: Option<String>,
    pub(super) kernel: Option<String>,
    pub(super) gdb: Option<String>,
    pub(super) stage: Option<u8>,
}

impl Spec {
    /// The selector for a package name, as `options()` names them.
    pub(super) fn version(&self, pn: &str) -> Option<&str> {
        match pn {
            "binutils" => self.binutils.as_deref(),
            "gcc" => self.gcc.as_deref(),
            "libc" => self.libc.as_deref(),
            "linux-headers" => self.kernel.as_deref(),
            "gdb" => self.gdb.as_deref(),
            _ => None,
        }
    }
}

/// Parses the text of a spec file; every error names the 1-based line.
///
/// # Errors
/// A line is not `KEY=VALUE`, a key is unknown or repeated, or a value is
/// not what the matching command-line option accepts.
pub(super) fn parse(text: &str) -> Result<Spec, String> {
    let mut spec = Spec::default();
    let mut seen: Vec<&str> = Vec::new();
    for (i, raw) in text.lines().enumerate() {
        let n = i + 1;
        let line = raw.split('#').next().unwrap_or("").trim();
        if line.is_empty() {
            continue;
        }
        let Some((key, value)) = line.split_once('=') else {
            return Err(format!("line {n}: expected KEY=VALUE, found {line:?}"));
        };
        let (key, value) = (key.trim(), value.trim());
        if seen.contains(&key) {
            return Err(format!("line {n}: {key} is repeated"));
        }
        match key {
            "TARGET" => {
                parse_tuple(value).map_err(|e| format!("line {n}: {e}"))?;
                spec.target = Some(value.to_string());
            }
            "BINUTILS" => spec.binutils = Some(version(n, key, value)?),
            "GCC" => spec.gcc = Some(version(n, key, value)?),
            "LIBC" => spec.libc = Some(version(n, key, value)?),
            "KERNEL" => spec.kernel = Some(version(n, key, value)?),
            "GDB" => spec.gdb = Some(version(n, key, value)?),
            "STAGE" => {
                spec.stage = Some(match value {
                    "0" => 0,
                    "1" => 1,
                    "2" => 2,
                    "3" => 3,
                    "4" => 4,
                    _ => return Err(format!("line {n}: STAGE {value}: not a stage (0-4)")),
                });
            }
            _ => return Err(format!("line {n}: unknown key {key:?}")),
        }
        seen.push(key);
    }
    Ok(spec)
}

/// A version selector, checked by the same rule as `--binutils` and friends.
fn version(n: usize, key: &str, value: &str) -> Result<String, String> {
    if value == "latest" || version_ok(value) {
        Ok(value.to_string())
    } else {
        Err(format!("line {n}: {key} {value}: not a version"))
    }
}
