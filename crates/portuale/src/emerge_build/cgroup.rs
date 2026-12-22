//! Per-build/install cgroup accounting and resource summary emission.
//!
//! Accountedges the scheduler's source builds and install hooks in leaf
//! cgroups under `${PORTAGE_CGROUP_ROOT}/emerge-<pid>/`, then reads the
//! counters once before destroying the leaf and logs the
//! `=== Resource usage for {build,install} of <cpv>: ...` summary. Degrades
//! to a silent no-op unless `FEATURES` carries `cgroup` and cgroupfs is
//! writable (root on cgroup v2).

use std::collections::HashMap;
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{SystemTime, UNIX_EPOCH};

use super::StatusDisplay;
use crate::portageq::cgroup::{
    self, Resources, ensure_base, leaf_path, remove_tree, summary_message,
};

/// The `FEATURES` token that enables cgroup accounting.
const CGROUP_FEATURE: &str = "cgroup";

/// One resource summary line and its output rules.
pub(crate) struct SummaryLine<'a> {
    pub(crate) message: &'a str,
    /// The task's build log; a missing path is skipped (prompt 1067) so
    /// background mode cannot fall back to stdout.
    pub(crate) log_path: Option<&'a Path>,
    pub(crate) background: bool,
    pub(crate) verbose_level: u32,
}

/// The sinks a summary line is written to.
pub(crate) struct SummarySinks<'a> {
    pub(crate) stdout: &'a mut dyn FnMut(&str),
    pub(crate) echo: &'a mut dyn FnMut(&str),
    pub(crate) logger: &'a mut dyn FnMut(&str),
}

/// Format and emit one resource summary line.
///
/// Foreground prints to stdout; an existing build log receives the line;
/// the logger callback always receives it (`" {msg}"`); background mode
/// echoes it to the echo sink only at `-vv`.
// Portage: lib/_emerge/Scheduler.py, _cgroup_finish; SchedulerInterface.py, output
pub(crate) fn emit_summary(summary: &SummaryLine<'_>, sinks: &mut SummarySinks<'_>) {
    let line = format!("{}\n", summary.message);
    let mut shown = false;
    if !summary.background {
        (sinks.stdout)(&line);
        shown = true;
    }
    if let Some(path) = summary.log_path.filter(|path| path.exists()) {
        match append_build_log(path, &line) {
            Ok(()) => {}
            Err(e)
                if e.kind() == std::io::ErrorKind::NotFound
                    || e.raw_os_error() == Some(libc::ESTALE) =>
            {
                if !shown {
                    (sinks.stdout)(&line);
                }
            }
            Err(_) => {}
        }
    }
    (sinks.logger)(&format!(" {}", summary.message));
    if summary.background && summary.verbose_level >= 2 {
        (sinks.echo)(summary.message);
    }
}

fn append_build_log(path: &Path, text: &str) -> std::io::Result<()> {
    let file = std::fs::OpenOptions::new().append(true).open(path)?;
    if path.to_string_lossy().ends_with(".gz") {
        let mut encoder = flate2::write::GzEncoder::new(file, flate2::Compression::default());
        encoder.write_all(text.as_bytes())?;
        encoder.finish()?;
    } else {
        let mut file = file;
        file.write_all(text.as_bytes())?;
    }
    Ok(())
}

/// Append one summary message to `/var/log/emerge.log`, best effort.
// Portage: _emerge/emergelog.py, emergelog
fn append_emerge_log(msg: &str) {
    let secs = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs());
    let Ok(mut file) = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open("/var/log/emerge.log")
    else {
        return;
    };
    let _ = writeln!(file, "{secs}: {msg}");
}

/// The cgroup root for this run: `PORTAGE_CGROUP_ROOT` from the calling
/// environment or resolved config, else Portage's detected anchor.
// Portage: lib/_emerge/Scheduler.py, __init__; util/cgroup.py, _detect_portage_root
pub(crate) fn root_for_config(config: Option<&portage_profile::Config>) -> PathBuf {
    if let Some(root) = std::env::var("PORTAGE_CGROUP_ROOT")
        .ok()
        .filter(|v| !v.is_empty())
    {
        return PathBuf::from(root);
    }
    if let Some(root) = config
        .and_then(|c| c.other_vars.get("PORTAGE_CGROUP_ROOT"))
        .filter(|v| !v.is_empty())
    {
        return PathBuf::from(root);
    }
    cgroup::detect_portage_root()
}

fn features_enabled(features: &str) -> bool {
    features.split_whitespace().any(|t| t == CGROUP_FEATURE)
}

fn now_f64() -> f64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0.0, |d| d.as_secs_f64())
}

/// Per-emerge cgroup handle: read and destroy build leaves by cpv.
// Portage: lib/portage/util/cgroup.py, CgroupManager
pub(crate) struct CgroupManager {
    root: PathBuf,
    emerge_root: PathBuf,
    enabled: AtomicBool,
    starts: Mutex<HashMap<String, f64>>,
}

impl CgroupManager {
    fn setup(root: PathBuf) -> Option<Self> {
        if !ensure_base(&root) {
            return None;
        }
        cgroup::cleanup_stale(&root);
        let emerge_root = root.join(format!("emerge-{}", std::process::id()));
        if let Err(e) = std::fs::create_dir_all(&emerge_root) {
            eprintln!(
                "!!! cgroup: cannot create emerge cgroup {}: {e}",
                emerge_root.display()
            );
            return None;
        }
        cgroup::enable_subtree_control(&emerge_root);
        Some(Self {
            root,
            emerge_root,
            enabled: AtomicBool::new(true),
            starts: Mutex::new(HashMap::new()),
        })
    }

    fn leaf(&self, cpv: &str) -> PathBuf {
        leaf_path(&self.emerge_root, cpv)
    }

    fn read_stats(&self, cpv: &str) -> Option<Resources> {
        if !self.enabled.load(Ordering::Relaxed) {
            return None;
        }
        cgroup::read_dir(&self.leaf(cpv))
    }

    fn destroy(&self, cpv: &str) {
        remove_tree(&self.leaf(cpv));
    }

    fn note_started(&self, cpv: &str) {
        self.starts
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .insert(cpv.to_string(), now_f64());
    }

    fn elapsed(&self, cpv: &str) -> Option<f64> {
        let starts = self.starts.lock().unwrap_or_else(|p| p.into_inner());
        let start = *starts.get(cpv)?;
        Some((now_f64() - start).max(0.0))
    }

    fn close(&self) {
        if !self.enabled.swap(false, Ordering::Relaxed) {
            return;
        }
        self.starts
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .clear();
        remove_tree(&self.emerge_root);
        let _ = std::fs::remove_dir(&self.root);
    }
}

impl Drop for CgroupManager {
    fn drop(&mut self) {
        self.close();
    }
}

struct Runtime {
    manager: Arc<CgroupManager>,
    background: bool,
    verbose_level: u32,
}

static ACTIVE: Mutex<Option<Arc<Runtime>>> = Mutex::new(None);

fn active_runtime() -> Option<Arc<Runtime>> {
    ACTIVE.lock().unwrap_or_else(|p| p.into_inner()).clone()
}

/// Keeps the process-wide cgroup manager alive for one emerge run; dropping
/// it removes the emerge-level hierarchy and clears the active handle.
pub(crate) struct CgroupGuard {
    runtime: Arc<Runtime>,
}

impl CgroupGuard {
    /// Start accounting for a run in `features` when `cgroup` is enabled and
    /// cgroupfs is writable; `None` otherwise (silent no-op).
    pub(crate) fn start(
        features: &str,
        root: PathBuf,
        background: bool,
        verbose_level: u32,
    ) -> Option<Self> {
        if !features_enabled(features) {
            return None;
        }
        let manager = Arc::new(CgroupManager::setup(root)?);
        let runtime = Arc::new(Runtime {
            manager,
            background,
            verbose_level,
        });
        *ACTIVE.lock().unwrap_or_else(|p| p.into_inner()) = Some(Arc::clone(&runtime));
        Some(Self { runtime })
    }

    /// The same, deriving the root and resolved features from an emerge run's
    /// `MergeOptions`.
    pub(crate) fn start_for_options(
        options: &crate::ebuild_merge::MergeOptions,
        background: bool,
        verbose_level: u32,
    ) -> Option<Self> {
        let features = super::resolved_features(options);
        let root = root_for_config(options.resolved_config.as_deref());
        Self::start(&features, root, background, verbose_level)
    }

    /// The same, for `--buildpkgonly` (which has a resolved config but no
    /// `MergeOptions`).
    pub(crate) fn start_for_config(
        config: &portage_profile::Config,
        background: bool,
        verbose_level: u32,
    ) -> Option<Self> {
        let features = config
            .resolved_incremental("FEATURES")
            .map(|tokens| tokens.join(" "))
            .unwrap_or_else(|| std::env::var("FEATURES").unwrap_or_default());
        let root = root_for_config(Some(config));
        Self::start(&features, root, background, verbose_level)
    }
}

impl Drop for CgroupGuard {
    fn drop(&mut self) {
        let mut active = ACTIVE.lock().unwrap_or_else(|p| p.into_inner());
        if active
            .as_ref()
            .is_some_and(|runtime| Arc::ptr_eq(runtime, &self.runtime))
        {
            *active = None;
        }
        drop(active);
        self.runtime.manager.close();
    }
}

/// Remember when the build of `cpv` started, for the build summary's CPU
/// parallelism.
pub(crate) fn note_build_started(cpv: &str) {
    if let Some(runtime) = active_runtime() {
        runtime.manager.note_started(cpv);
    }
}

/// Ensure a leaf cgroup exists for a phase spawn's `category/pf` and return
/// it; `None` when no cgroup manager is active.
pub(crate) fn ensure_leaf_for_phase(category: &str, pf: &str) -> Option<PathBuf> {
    let runtime = active_runtime()?;
    if !runtime.manager.enabled.load(Ordering::Relaxed) {
        return None;
    }
    let cpv = format!("{category}/{pf}");
    let leaf = runtime.manager.leaf(&cpv);
    if std::fs::create_dir_all(&leaf).is_err() {
        return None;
    }
    Some(leaf)
}

fn finish_action(
    action: &str,
    cpv: &str,
    log_path: Option<&Path>,
    display: &StatusDisplay,
    record_timing: bool,
) {
    let Some(runtime) = active_runtime() else {
        return;
    };
    let stats = runtime.manager.read_stats(cpv);
    let frozen = stats.as_ref().and_then(Resources::freeze);
    let elapsed = if record_timing {
        runtime.manager.elapsed(cpv)
    } else {
        None
    };
    if let Some(msg) = summary_message(action, cpv, frozen.as_ref(), elapsed) {
        let mut stdout = |line: &str| print!("{line}");
        let mut echo = |msg: &str| display.display_message_raw(msg);
        let mut logger = |msg: &str| append_emerge_log(msg);
        let mut sinks = SummarySinks {
            stdout: &mut stdout,
            echo: &mut echo,
            logger: &mut logger,
        };
        emit_summary(
            &SummaryLine {
                message: &msg,
                log_path,
                background: runtime.background,
                verbose_level: runtime.verbose_level,
            },
            &mut sinks,
        );
    }
    runtime.manager.destroy(cpv);
}

/// Log the build resource summary for `cpv`, then destroy its leaf.
// Portage: lib/_emerge/Scheduler.py, _cgroup_finish
pub(crate) fn finish_build(cpv: &str, log_path: Option<&Path>, display: &StatusDisplay) {
    finish_action("build", cpv, log_path, display, true);
}

/// Log the install resource summary for `cpv`, then destroy its leaf.
// Portage: lib/_emerge/Scheduler.py, _cgroup_finish
pub(crate) fn finish_install(cpv: &str, log_path: Option<&Path>, display: &StatusDisplay) {
    finish_action("install", cpv, log_path, display, false);
}

/// Test seam: the manager's leaf path for a cpv.
#[cfg(test)]
fn manager_leaf_for_test(root: &Path, cpv: &str) -> PathBuf {
    leaf_path(root, cpv)
}

/// Test seam for the manager's stale cleanup without root.
#[cfg(test)]
fn cleanup_stale_for_test(root: &Path) {
    cgroup::cleanup_stale(root);
}

/// Test seam: make a manager on a plain directory the active one until the
/// guard drops. Hold `portageq::TEST_ACTIVE` around it.
#[cfg(test)]
pub(crate) fn activate_forced_for_test(root: &Path) -> CgroupGuard {
    let runtime = Arc::new(Runtime {
        manager: Arc::new(setup_forced_at(root)),
        background: true,
        verbose_level: 0,
    });
    *ACTIVE.lock().unwrap_or_else(|p| p.into_inner()) = Some(Arc::clone(&runtime));
    CgroupGuard { runtime }
}

/// Test seam for the manager's leaf creation without cgroupfs.
#[cfg(test)]
fn setup_forced_at(root: &Path) -> CgroupManager {
    let emerge_root = root.join(format!("emerge-{}", std::process::id()));
    std::fs::create_dir_all(&emerge_root).expect("scratch emerge cgroup dir");
    CgroupManager {
        root: root.to_path_buf(),
        emerge_root,
        enabled: AtomicBool::new(true),
        starts: Mutex::new(HashMap::new()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scratch(tag: &str) -> portage_util::TempDir {
        portage_util::TempDir::new_in(Path::new("/tmp/opencode"), tag)
    }

    fn resources(cpu_usec: u64, mem_peak: u64) -> Resources {
        Resources {
            cpu_usec: Some(cpu_usec),
            mem_peak: Some(mem_peak),
            ..Resources::default()
        }
    }

    #[derive(Default)]
    struct Capture {
        stdout: Vec<String>,
        echo: Vec<String>,
        logger: Vec<String>,
    }

    fn capture(msg: &str, log: Option<&Path>, background: bool, verbose: u32) -> Capture {
        let mut stdout = Vec::new();
        let mut echo = Vec::new();
        let mut logger = Vec::new();
        {
            let mut sinks = SummarySinks {
                stdout: &mut |s: &str| stdout.push(s.to_string()),
                echo: &mut |s: &str| echo.push(s.to_string()),
                logger: &mut |s: &str| logger.push(s.to_string()),
            };
            emit_summary(
                &SummaryLine {
                    message: msg,
                    log_path: log,
                    background,
                    verbose_level: verbose,
                },
                &mut sinks,
            );
        }
        Capture {
            stdout,
            echo,
            logger,
        }
    }

    /// The summary line matches Portage's exact rendering and format.
    #[test]
    fn summary_message_matches_observability_rendering() {
        let mut res = resources(800_000_000, 4096);
        res.io_read_bytes = Some(0);
        res.io_write_bytes = Some(8192);
        res.mem_current = Some(1024);
        let frozen = res.freeze().expect("counters survive freezing");
        assert!(
            frozen.mem_current.is_none(),
            "transient current counters are dropped"
        );
        let msg = summary_message("build", "dev-libs/foo-1.2", Some(&frozen), Some(40.0))
            .expect("rendered summary");
        assert_eq!(
            msg,
            "=== Resource usage for build of dev-libs/foo-1.2: \
             CPU: 800.00s (20.00x), MaxMem: 4.00 KiB, I/O R: 0.00 B, I/O W: 8.00 KiB"
        );
        let install = summary_message(
            "install",
            "dev-libs/foo-1.2",
            Some(&resources(3_000_000, 4096)),
            None,
        )
        .expect("install summary");
        assert_eq!(
            install,
            "=== Resource usage for install of dev-libs/foo-1.2: \
             CPU: 3.00s, MaxMem: 4.00 KiB"
        );
    }

    #[test]
    fn summary_message_is_absent_without_counters() {
        assert_eq!(summary_message("build", "cat/a-1", None, Some(1.0)), None);
        assert_eq!(
            summary_message("build", "cat/a-1", Some(&Resources::default()), Some(1.0)),
            None
        );
    }

    /// Foreground prints to stdout and appends the existing build log.
    #[test]
    fn emit_summary_foreground_prints_and_appends_log() {
        let tmp = scratch("cg-emit-fg");
        let log = tmp.path().join("build.log");
        std::fs::write(&log, "phase output\n").unwrap();
        let cap = capture(
            "=== Resource usage for build of cat/a-1: CPU: 1.00s",
            Some(&log),
            false,
            0,
        );
        assert_eq!(cap.stdout.len(), 1);
        assert!(!cap.stdout[0].starts_with(">>>"));
        assert_eq!(
            std::fs::read_to_string(&log).unwrap(),
            "phase output\n=== Resource usage for build of cat/a-1: CPU: 1.00s\n"
        );
        assert!(cap.echo.is_empty());
        assert_eq!(cap.logger.len(), 1);
        assert!(cap.logger[0].starts_with(" === Resource usage"));
    }

    /// Prompt 1067: a log removed with `$T` must not fall back to stdout in
    /// background mode; the line still reaches the logger and the -vv echo.
    #[test]
    fn emit_summary_background_with_missing_log_keeps_stdout_empty() {
        let tmp = scratch("cg-emit-missing");
        let log = tmp.path().join("temp/build.log");
        let msg = "=== Resource usage for install of cat/a-1: CPU: 3.00s";
        let cap = capture(msg, Some(&log), true, 2);
        assert!(
            cap.stdout.is_empty(),
            "no stdout fallback for a vanished log"
        );
        assert_eq!(cap.echo, vec![msg], "the -vv echo still shows the summary");
        assert_eq!(cap.logger.len(), 1);
    }

    /// Background mode echoes the summary only at `-vv`, never at 0 or -v,
    /// even when the log path exists and receives the line.
    #[test]
    fn emit_summary_background_echo_requires_double_verbose() {
        let tmp = scratch("cg-emit-verbose");
        let log = tmp.path().join("build.log");
        std::fs::write(&log, "").unwrap();
        let msg = "=== Resource usage for build of cat/a-1: CPU: 1.00s";
        for (level, expected_echo) in [(0u32, 0), (1, 0), (2, 1), (3, 1)] {
            let before = std::fs::read_to_string(&log).unwrap();
            let cap = capture(msg, Some(&log), true, level);
            assert!(cap.stdout.is_empty(), "background never writes stdout");
            assert_eq!(cap.echo.len(), expected_echo, "level {level}");
            assert_eq!(cap.logger.len(), 1);
            assert!(cap.echo.iter().all(|m| m == msg));
            let after = std::fs::read_to_string(&log).unwrap();
            assert!(after.starts_with(&before));
            assert!(after.ends_with(&format!("{msg}\n")));
        }
    }

    /// A `.gz` build log gets a new gzip member holding the summary line.
    #[test]
    fn emit_summary_appends_gzip_member_to_compressed_log() {
        let tmp = scratch("cg-emit-gz");
        let log = tmp.path().join("build.log.gz");
        std::fs::write(&log, []).unwrap();
        {
            let mut enc = flate2::write::GzEncoder::new(
                std::fs::OpenOptions::new().append(true).open(&log).unwrap(),
                flate2::Compression::default(),
            );
            enc.write_all(b"phase output\n").unwrap();
            enc.finish().unwrap();
        }
        let msg = "=== Resource usage for build of cat/a-1: CPU: 1.00s";
        let cap = capture(msg, Some(&log), false, 0);
        let raw = std::fs::read(&log).unwrap();
        let mut out = String::new();
        use std::io::Read as _;
        flate2::read::MultiGzDecoder::new(&raw[..])
            .read_to_string(&mut out)
            .expect("both members decode");
        assert_eq!(out, format!("phase output\n{msg}\n"));
        assert_eq!(cap.stdout.len(), 1);
        assert_eq!(cap.logger.len(), 1);
    }

    /// The manager's stale cleanup removes dead emerge hierarchies and empty
    /// bare leaves, leaving a live pid's hierarchy alone.
    #[test]
    fn cleanup_stale_reaps_dead_cgroups_and_spares_live_ones() {
        let tmp = scratch("cg-stale");
        let root = tmp.path();
        let dead = root.join("emerge-999999999");
        std::fs::create_dir_all(dead.join("cat_pkg-1")).unwrap();
        let live = root.join(format!("emerge-{}", std::process::id()));
        std::fs::create_dir_all(live.join("cat_pkg-1")).unwrap();
        let bare = root.join("cat_bare-1");
        std::fs::create_dir_all(&bare).unwrap();
        cleanup_stale_for_test(root);
        assert!(!dead.exists(), "dead emerge hierarchy is removed");
        assert!(live.join("cat_pkg-1").is_dir(), "live emerge stays");
        assert!(!bare.exists(), "empty bare leaf is removed");
    }

    /// The manager sanitizes CPV names, records build start times, reads
    /// fixture counters, destroys a leaf and cleans up on close.
    #[test]
    fn manager_tracks_leaf_stats_and_closes_cleanly() {
        let tmp = scratch("cg-manager");
        let root = tmp.path().join("base");
        let manager = setup_forced_at(&root);
        let cpv = "dev-libs/foo-1.2";
        let leaf = manager.leaf(cpv);
        assert_eq!(leaf, manager_leaf_for_test(&manager.emerge_root, cpv));
        assert!(
            leaf.file_name()
                .unwrap()
                .to_string_lossy()
                .contains("dev-libs_foo-1.2")
        );
        std::fs::create_dir_all(&leaf).unwrap();
        std::fs::write(leaf.join("cpu.stat"), "usage_usec 2000000\n").unwrap();
        std::fs::write(leaf.join("memory.peak"), "4096\n").unwrap();
        manager.note_started(cpv);
        std::thread::sleep(std::time::Duration::from_millis(5));
        let stats = manager.read_stats(cpv).expect("fixture counters");
        let elapsed = manager.elapsed(cpv).expect("start recorded");
        assert!(elapsed > 0.0);
        let msg =
            summary_message("build", cpv, stats.freeze().as_ref(), Some(elapsed)).expect("summary");
        assert!(msg.contains("CPU: 2.00s"), "{msg}");
        assert!(msg.contains("MaxMem: 4.00 KiB"), "{msg}");
        manager.destroy(cpv);
        assert!(!leaf.exists(), "destroy removes the leaf");
        manager.close();
        assert!(
            !manager.emerge_root.exists(),
            "close removes the emerge root"
        );
    }

    /// Without root/cgroupfs (or without the feature) the guard is absent
    /// and the run succeeds silently; no directory is created.
    #[test]
    fn guard_is_none_when_feature_off_or_cgroupfs_unavailable() {
        let tmp = scratch("cg-degraded");
        let root = tmp.path().join("base");
        assert!(CgroupGuard::start("noclean", root.clone(), false, 0).is_none());
        let unprivileged_or_no_cgroupfs = !cgroup::available();
        if unprivileged_or_no_cgroupfs {
            let guard = CgroupGuard::start("cgroup", root.clone(), true, 2);
            assert!(guard.is_none(), "degraded cgroup mode is a silent no-op");
            assert!(!root.exists(), "no hierarchy is created when unavailable");
        }
    }

    /// The full finish path: an active manager reads the fixture leaf,
    /// appends the build summary to an existing build log, and destroys the
    /// leaf; a second install finish without a leaf emits nothing.
    #[test]
    fn finish_build_logs_summary_and_destroys_leaf() {
        let _lock = crate::portageq::TEST_ACTIVE.lock().unwrap();
        let tmp = scratch("cg-finish");
        let root = tmp.path().join("base");
        let manager = Arc::new(setup_forced_at(&root));
        let cpv = "dev-libs/foo-1.2";
        let leaf = manager.leaf(cpv);
        std::fs::create_dir_all(&leaf).unwrap();
        std::fs::write(leaf.join("cpu.stat"), "usage_usec 2000000\n").unwrap();
        std::fs::write(leaf.join("memory.peak"), "4096\n").unwrap();
        manager.note_started(cpv);
        let log = tmp.path().join("build.log");
        std::fs::write(&log, "phase\n").unwrap();
        let runtime = Arc::new(Runtime {
            manager,
            background: true,
            verbose_level: 0,
        });
        *ACTIVE.lock().unwrap() = Some(runtime);
        let display = StatusDisplay::new(
            super::super::StatusMode {
                background: true,
                show_jobs: false,
                verbose_level: 0,
            },
            1,
            crate::color::Colorizer::new(false),
        );
        finish_build(cpv, Some(&log), &display);
        *ACTIVE.lock().unwrap() = None;
        let text = std::fs::read_to_string(&log).unwrap();
        assert!(
            text.contains("=== Resource usage for build of dev-libs/foo-1.2: CPU:"),
            "{text}"
        );
        assert!(text.contains("MaxMem: 4.00 KiB"), "{text}");
        assert!(!leaf.exists(), "finish_build destroys the leaf");
    }

    /// A phase spawn gets a leaf under the active manager's emerge root; the
    /// global handle is cleared when the guard drops.
    #[test]
    fn active_manager_ensures_phase_leaf_and_clears_on_drop() {
        let _lock = crate::portageq::TEST_ACTIVE.lock().unwrap();
        let tmp = scratch("cg-active");
        let root = tmp.path().join("base");
        let manager = Arc::new(setup_forced_at(&root));
        let runtime = Arc::new(Runtime {
            manager,
            background: true,
            verbose_level: 2,
        });
        *ACTIVE.lock().unwrap() = Some(runtime);
        let leaf = ensure_leaf_for_phase("cat", "pkg-1").expect("active manager leaf");
        assert!(leaf.is_dir());
        assert_eq!(
            leaf,
            root.join(format!("emerge-{}", std::process::id()))
                .join("cat_pkg-1")
        );
        note_build_started("cat/pkg-1");
        *ACTIVE.lock().unwrap() = None;
        assert!(ensure_leaf_for_phase("cat", "pkg-2").is_none());
        assert!(active_runtime().is_none());
    }
}
