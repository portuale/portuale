//! Cgroup-v2 resource counters and manager behind observability and the
//! per-build/install resource summaries.
//!
//! Reads one build cgroup's accounting files. Every counter is optional,
//! and anything unreadable resolves to an absent object, never an error.
// Portage: lib/portage/util/cgroup.py, read_stats; lib/_emerge/_observability.py, freeze_resources

use std::collections::HashSet;
use std::path::{Path, PathBuf};

/// Mount point of the cgroup v2 unified hierarchy.
// Portage: lib/portage/util/cgroup.py, _CGROUPFS
const CGROUPFS: &str = "/sys/fs/cgroup";

/// Controllers enabled on each cgroup level so leaves expose the matching
/// interface files (`cpu.stat`, `memory.peak`, `io.stat`).
// Portage: lib/portage/util/cgroup.py, _CONTROLLERS
const CONTROLLERS: [&str; 3] = ["cpu", "io", "memory"];

/// The counters Portage renders, in its order, with its labels.
// Portage: lib/_emerge/_observability.py, _RESOURCE_FIELDS
pub(crate) const RESOURCE_FIELDS: [(&str, &str); 8] = [
    ("cpu_usec", "CPU"),
    ("mem_current", "Mem"),
    ("mem_peak", "MaxMem"),
    ("mem_swap_current", "Swap"),
    ("mem_swap_peak", "MaxSwap"),
    ("mem_zswap_current", "ZSwap"),
    ("io_read_bytes", "I/O R"),
    ("io_write_bytes", "I/O W"),
];

/// Accounting for one build cgroup, in Portage's units (microseconds for
/// CPU, bytes everywhere else). Any counter may be absent depending on
/// kernel and controllers.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Resources {
    pub(crate) cpu_usec: Option<u64>,
    pub(crate) mem_current: Option<u64>,
    pub(crate) mem_peak: Option<u64>,
    pub(crate) mem_swap_current: Option<u64>,
    pub(crate) mem_swap_peak: Option<u64>,
    pub(crate) mem_zswap_current: Option<u64>,
    pub(crate) io_read_bytes: Option<u64>,
    pub(crate) io_write_bytes: Option<u64>,
}

impl Resources {
    /// True when no counter was found: the snapshot then carries no object.
    pub(crate) fn is_empty(&self) -> bool {
        self.cpu_usec.is_none()
            && self.mem_current.is_none()
            && self.mem_peak.is_none()
            && self.mem_swap_current.is_none()
            && self.mem_swap_peak.is_none()
            && self.mem_zswap_current.is_none()
            && self.io_read_bytes.is_none()
            && self.io_write_bytes.is_none()
    }

    fn get(&self, key: &str) -> Option<u64> {
        match key {
            "cpu_usec" => self.cpu_usec,
            "mem_current" => self.mem_current,
            "mem_peak" => self.mem_peak,
            "mem_swap_current" => self.mem_swap_current,
            "mem_swap_peak" => self.mem_swap_peak,
            "mem_zswap_current" => self.mem_zswap_current,
            "io_read_bytes" => self.io_read_bytes,
            "io_write_bytes" => self.io_write_bytes,
            _ => None,
        }
    }

    /// Keep the counters that outlive the cgroup: drop live gauges like
    /// `mem_current` that stop meaning anything once it is gone.
    // Portage: lib/_emerge/_observability.py, freeze_resources
    pub(crate) fn freeze(&self) -> Option<Resources> {
        let frozen = Resources {
            cpu_usec: self.cpu_usec,
            mem_current: None,
            mem_peak: self.mem_peak,
            mem_swap_current: None,
            mem_swap_peak: self.mem_swap_peak,
            mem_zswap_current: None,
            io_read_bytes: self.io_read_bytes,
            io_write_bytes: self.io_write_bytes,
        };
        (!frozen.is_empty()).then_some(frozen)
    }

    /// Render as Portage's `format_resources` pairs.
    // Portage: lib/_emerge/_observability.py, format_resources
    pub(crate) fn render(&self, build_elapsed: Option<f64>) -> String {
        let mut parts = Vec::new();
        for (key, label) in RESOURCE_FIELDS {
            let Some(value) = self.get(key) else {
                continue;
            };
            let rendered = if key == "cpu_usec" {
                cpu_seconds(value as f64, build_elapsed)
            } else {
                human_bytes(value as f64)
            };
            parts.push(format!("{label}: {rendered}"));
        }
        parts.join(", ")
    }
}

/// Portage's `bytes_to_human`: binary units, two decimals.
// Portage: lib/portage/util/human_readable.py, bytes_to_human
pub(crate) fn human_bytes(bytes: f64) -> String {
    const UNITS: [&str; 6] = ["B", "KiB", "MiB", "GiB", "TiB", "PiB"];
    let mut size = bytes;
    let mut unit = 0;
    while size >= 1024.0 && unit + 1 < UNITS.len() {
        size /= 1024.0;
        unit += 1;
    }
    format!("{size:.2} {}", UNITS[unit])
}

/// Mean CPUs kept busy over the build, appended when that duration is
/// known and positive; the quotient means nothing otherwise.
// Portage: lib/_emerge/_observability.py, _format_cpu / average_parallelism
pub(crate) fn cpu_seconds(usec: f64, build_elapsed: Option<f64>) -> String {
    let seconds = usec / 1e6;
    match build_elapsed {
        Some(elapsed) if elapsed > 0.0 => format!("{seconds:.2}s ({:.2}x)", seconds / elapsed),
        _ => format!("{seconds:.2}s"),
    }
}

/// The `=== Resource usage for {action} of {cpv}: {rendered}` summary, or
/// `None` when there is nothing to report.
// Portage: lib/_emerge/Scheduler.py, _cgroup_finish
pub(crate) fn summary_message(
    action: &str,
    cpv: &str,
    resources: Option<&Resources>,
    build_elapsed: Option<f64>,
) -> Option<String> {
    let rendered = resources
        .map(|r| r.render(build_elapsed))
        .unwrap_or_default();
    (!rendered.is_empty()).then(|| format!("=== Resource usage for {action} of {cpv}: {rendered}"))
}

/// Turn a cpv ("cat/pkg-1.2") into a single safe cgroup directory name.
// Portage: lib/portage/util/cgroup.py, sanitize_name
pub(crate) fn sanitize_name(cpv: &str) -> String {
    cpv.chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '+' | '-') {
                c
            } else {
                '_'
            }
        })
        .collect()
}

/// True when running as root on a cgroup v2 system.
// Portage: lib/portage/util/cgroup.py, available
pub(crate) fn available() -> bool {
    // SAFETY: `geteuid` takes no arguments and has no preconditions.
    (unsafe { libc::geteuid() == 0 }) && Path::new(CGROUPFS).join("cgroup.controllers").exists()
}

fn read_set(path: &Path, file: &str) -> HashSet<String> {
    std::fs::read_to_string(path.join(file))
        .map(|text| text.split_whitespace().map(String::from).collect())
        .unwrap_or_default()
}

fn is_delegated(path: &Path) -> bool {
    for attr in ["user.delegate", "trusted.delegate"] {
        let (Ok(path_c), Ok(attr_c)) = (
            std::ffi::CString::new(path.as_os_str().as_encoded_bytes()),
            std::ffi::CString::new(attr),
        ) else {
            continue;
        };
        let mut value = 0u8;
        // SAFETY: both C strings are valid and NUL-terminated; value is a
        // one-byte buffer whose address is writable for one byte.
        let rc = unsafe {
            libc::getxattr(
                path_c.as_ptr(),
                attr_c.as_ptr(),
                &mut value as *mut u8 as *mut libc::c_void,
                1,
            )
        };
        if rc > 0 && value != b'0' {
            return true;
        }
    }
    false
}

fn usable_anchor(path: &Path) -> bool {
    let wanted: HashSet<String> = CONTROLLERS.iter().map(|c| (*c).to_string()).collect();
    if wanted.is_subset(&read_set(path, "cgroup.subtree_control")) {
        return true;
    }
    is_delegated(path) && wanted.is_subset(&read_set(path, "cgroup.controllers"))
}

/// Return the path under which to anchor the portage cgroup hierarchy.
// Portage: lib/portage/util/cgroup.py, _detect_portage_root
pub(crate) fn detect_portage_root() -> PathBuf {
    if let Ok(text) = std::fs::read_to_string("/proc/self/cgroup") {
        for line in text.lines() {
            let Some(rest) = line.strip_prefix("0::") else {
                continue;
            };
            let path = rest.strip_suffix("/init.scope").unwrap_or(rest);
            if !path.is_empty() && path != "/" {
                let current = PathBuf::from(format!("{CGROUPFS}{path}"));
                if usable_anchor(&current) {
                    return current.join("portage");
                }
            }
        }
    }
    Path::new(CGROUPFS).join("portage")
}

pub(crate) fn enable_subtree_control(path: &Path) {
    let controllers = read_set(path, "cgroup.controllers");
    let wanted: Vec<&str> = CONTROLLERS
        .iter()
        .copied()
        .filter(|c| controllers.contains(*c))
        .collect();
    if wanted.is_empty() {
        return;
    }
    let value = wanted
        .iter()
        .map(|c| format!("+{c}"))
        .collect::<Vec<_>>()
        .join(" ");
    let _ = std::fs::write(path.join("cgroup.subtree_control"), value);
}

fn migrate_procs(src: &Path, dest: &Path) -> bool {
    let Ok(text) = std::fs::read_to_string(src.join("cgroup.procs")) else {
        return false;
    };
    let pids: Vec<&str> = text.split_whitespace().collect();
    if pids.is_empty() || std::fs::create_dir_all(dest).is_err() {
        return false;
    }
    let procs = dest.join("cgroup.procs");
    let mut moved = 0;
    for pid in pids {
        if std::fs::write(&procs, pid).is_ok() {
            moved += 1;
        }
    }
    moved > 0
}

fn prepare_anchor(root: &Path) {
    let Some(parent) = root.parent() else {
        return;
    };
    let controllers = read_set(parent, "cgroup.controllers");
    let wanted: HashSet<String> = CONTROLLERS
        .iter()
        .filter(|c| controllers.contains(**c))
        .map(|c| (*c).to_string())
        .collect();
    if wanted.is_empty() || wanted.is_subset(&read_set(parent, "cgroup.subtree_control")) {
        return;
    }
    enable_subtree_control(parent);
    if wanted.is_subset(&read_set(parent, "cgroup.subtree_control")) {
        return;
    }
    if is_delegated(parent) && migrate_procs(parent, &parent.join("init.scope")) {
        enable_subtree_control(parent);
    }
}

/// Create the base cgroup and enable controllers (idempotent).
// Portage: lib/portage/util/cgroup.py, ensure_base
pub(crate) fn ensure_base(root: &Path) -> bool {
    if !available() {
        return false;
    }
    prepare_anchor(root);
    if let Err(e) = std::fs::create_dir_all(root) {
        eprintln!(
            "!!! cgroup: cannot create base cgroup {}: {e}",
            root.display()
        );
        return false;
    }
    enable_subtree_control(root);
    true
}

pub(crate) fn leaf_path(root: &Path, cpv: &str) -> PathBuf {
    root.join(sanitize_name(cpv))
}

fn kill_cgroup(path: &Path) {
    let kill = path.join("cgroup.kill");
    if kill.exists() {
        let _ = std::fs::write(&kill, "1");
    }
}

/// Kill and remove the cgroup at `path` and all its descendants, best effort.
// Portage: lib/portage/util/cgroup.py, remove_tree
pub(crate) fn remove_tree(path: &Path) {
    kill_cgroup(path);
    if let Ok(entries) = std::fs::read_dir(path) {
        for entry in entries.flatten() {
            let entry_path = entry.path();
            if entry.file_type().is_ok_and(|t| t.is_dir()) {
                remove_tree(&entry_path);
            } else {
                // Real cgroupfs interface files are not unlinkable; plain
                // fixtures need them gone before rmdir. Best effort either way.
                let _ = std::fs::remove_file(&entry_path);
            }
        }
    }
    let _ = std::fs::remove_dir(path);
}

fn pid_alive(pid: u32) -> bool {
    let Ok(pid) = i32::try_from(pid) else {
        return false;
    };
    // SAFETY: signal 0 only checks that the process exists.
    let rc = unsafe { libc::kill(pid, 0) };
    rc == 0 || std::io::Error::last_os_error().raw_os_error() != Some(libc::ESRCH)
}

/// Remove cgroups left behind by builds that are no longer running.
// Portage: lib/portage/util/cgroup.py, cleanup_stale
pub(crate) fn cleanup_stale(root: &Path) {
    let Ok(entries) = std::fs::read_dir(root) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if !entry.file_type().is_ok_and(|t| t.is_dir()) {
            continue;
        }
        let name = entry.file_name().to_string_lossy().into_owned();
        if let Some(pid_str) = name.strip_prefix("emerge-")
            && !pid_str.is_empty()
            && pid_str.chars().all(|c| c.is_ascii_digit())
        {
            if pid_str.parse::<u32>().is_ok_and(pid_alive) {
                continue;
            }
            remove_tree(&path);
        } else {
            let _ = std::fs::remove_dir(&path);
        }
    }
}

/// Accounting from one leaf cgroup dir. `None` when the dir is gone or
/// holds no counters.
pub(crate) fn read_dir(dir: &Path) -> Option<Resources> {
    if !dir.is_dir() {
        return None;
    }
    let (io_read_bytes, io_write_bytes) = read_io(dir);
    let resources = Resources {
        cpu_usec: read_keyed(&dir.join("cpu.stat"), "usage_usec"),
        mem_current: read_int(&dir.join("memory.current")),
        mem_peak: read_int(&dir.join("memory.peak")),
        mem_swap_current: read_int(&dir.join("memory.swap.current")),
        mem_swap_peak: read_int(&dir.join("memory.swap.peak")),
        mem_zswap_current: read_int(&dir.join("memory.zswap.current")),
        io_read_bytes,
        io_write_bytes,
    };
    (!resources.is_empty()).then_some(resources)
}

/// One integer file; non-numeric bodies (`memory.*` reading `max`) are absent.
fn read_int(path: &Path) -> Option<u64> {
    std::fs::read_to_string(path).ok()?.trim().parse().ok()
}

/// One value from a flat `key value ...` stat file such as `cpu.stat`.
fn read_keyed(path: &Path, key: &str) -> Option<u64> {
    let text = std::fs::read_to_string(path).ok()?;
    let mut tokens = text.split_whitespace();
    while let (Some(k), Some(v)) = (tokens.next(), tokens.next()) {
        if k == key
            && let Ok(n) = v.parse()
        {
            return Some(n);
        }
    }
    None
}

/// Per-device `rbytes`/`wbytes` summed over `io.stat`. Present only when at
/// least one device line carries an I/O field; zero totals still count.
fn read_io(dir: &Path) -> (Option<u64>, Option<u64>) {
    let Ok(text) = std::fs::read_to_string(dir.join("io.stat")) else {
        return (None, None);
    };
    let (mut read, mut written) = (0u64, 0u64);
    let mut have_io = false;
    for line in text.lines() {
        let fields: Vec<(&str, &str)> = line
            .split_whitespace()
            .skip(1)
            .filter_map(|tok| tok.split_once('='))
            .collect();
        if !fields.iter().any(|(k, _)| *k == "rbytes" || *k == "wbytes") {
            continue;
        }
        have_io = true;
        let value = |name: &str| {
            fields
                .iter()
                .find(|(k, _)| *k == name)
                .map_or(Ok(0), |(_, v)| v.parse())
        };
        if let (Ok(r), Ok(w)) = (value("rbytes"), value("wbytes")) {
            read = read.saturating_add(r);
            written = written.saturating_add(w);
        }
    }
    have_io.then_some((read, written)).unzip()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scratch(tag: &str) -> portage_util::TempDir {
        portage_util::TempDir::new_in(Path::new("/tmp/opencode"), tag)
    }

    fn write(dir: &Path, name: &str, body: &str) {
        std::fs::write(dir.join(name), body).expect("write cgroup fixture file");
    }

    #[test]
    fn cgroup_reads_cpu_mem_io() {
        let tmp = scratch("cgroup-read");
        let dir = tmp.path();
        write(dir, "cpu.stat", "usage_usec 12345678\nuser_usec 1\n");
        write(dir, "memory.current", "1048576\n");
        write(dir, "memory.peak", "2097152\n");
        write(dir, "memory.swap.current", "0\n");
        write(dir, "memory.swap.peak", "max\n");
        write(dir, "memory.zswap.current", "512\n");
        write(
            dir,
            "io.stat",
            "8:0 rbytes=100 wbytes=200 rios=1 wios=2\n8:16 rbytes=50 wbytes=25\n",
        );
        let res = read_dir(dir).expect("fixture cgroup has counters");
        assert_eq!(res.cpu_usec, Some(12_345_678));
        assert_eq!(res.mem_current, Some(1_048_576));
        assert_eq!(res.mem_peak, Some(2_097_152));
        assert_eq!(res.mem_swap_current, Some(0));
        assert_eq!(res.mem_swap_peak, None);
        assert_eq!(res.mem_zswap_current, Some(512));
        assert_eq!(res.io_read_bytes, Some(150));
        assert_eq!(res.io_write_bytes, Some(225));
    }

    #[test]
    fn cgroup_missing_files_give_none() {
        let tmp = scratch("cgroup-missing");
        assert_eq!(read_dir(&tmp.path().join("no-such-cgroup")), None);
        assert_eq!(read_dir(tmp.path()), None);
    }
}
