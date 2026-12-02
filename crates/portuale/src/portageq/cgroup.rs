//! Cgroup-v2 resource counters behind `portageq jobs` snapshots.
//!
//! Reads one build cgroup's accounting files. Every counter is optional,
//! and anything unreadable resolves to an absent object, never an error.
// Portage: lib/portage/util/cgroup.py, read_stats; lib/_emerge/_observability.py, freeze_resources

use std::path::Path;

/// Anchor Portage nests `emerge-<pid>` under. Portage: `cgroup.py`,
/// `_detect_portage_root` (its usual value; manager-nested anchors come later).
const CGROUP_ROOT: &str = "/sys/fs/cgroup/portage";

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
}

/// This invocation's counters. `None` when unavailable (unprivileged,
/// feature off, cgroup gone): the snapshot simply omits the object.
/// Unwired until the writer publishes per-task rows: the snapshot has none
/// yet, so no task can carry the object; the `allow` goes away with them.
#[allow(dead_code)]
pub(crate) fn read_resources(pid: u32) -> Option<Resources> {
    read_dir(&Path::new(CGROUP_ROOT).join(format!("emerge-{pid}")))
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
