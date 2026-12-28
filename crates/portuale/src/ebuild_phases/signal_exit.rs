//! `^C` / `SIGTERM` while a build runs: say so, stop the phases, exit 128+N.
//!
//! Phases live in their own session, so a terminal `^C` reaches portuale only.
//! While an [`ExitOnSignalGuard`] is alive a watcher thread waits for the
//! signal (the handler itself only stores the number), prints Portage's
//! message, `SIGTERM`s every phase `spawn_trackable_pid` has running and, once
//! they are gone, exits with `128 + signal`.
//!
//! A merge holds a [`MergeCriticalSection`] while it puts a package on disk.
//! The watcher then sets `signalled` and waits for every open section before it
//! stops phases, so a signal cannot leave that package half copied. There is no
//! timeout: a `pkg_prerm`/`pkg_postrm` of a replaced version that hangs inside
//! the section keeps the run alive until the user sends `SIGKILL`. A section
//! taken after the signal never opens, and a section opened inside another one
//! on the same thread never waits.
//! Portage: Scheduler.py, merge (`sighandler`); actions.py, `emergeexitsig`

use super::scheduler_registry::PhasePlacement;
use std::cell::Cell;
use std::marker::PhantomData;
use std::sync::atomic::{AtomicBool, AtomicI32, Ordering};
use std::sync::{Condvar, Mutex, MutexGuard, OnceLock};

static RECEIVED: AtomicI32 = AtomicI32::new(0);

type LiveMap = Mutex<std::collections::HashMap<i32, PhasePlacement>>;

/// Phase children alive right now, by pid, with where they live.
fn live() -> &'static LiveMap {
    static LIVE: OnceLock<LiveMap> = OnceLock::new();
    LIVE.get_or_init(Default::default)
}

pub(super) fn note_spawned(pid: i32, placement: PhasePlacement) {
    live().lock().unwrap().insert(pid, placement);
}

pub(super) fn note_exited(pid: i32) {
    live().lock().unwrap().remove(&pid);
}

/// Process-wide merge gate: `open` counts live critical sections, `signalled`
/// records that the watcher has seen a signal (it stays set).
#[derive(Default)]
struct Gate {
    open: usize,
    signalled: bool,
}

/// The gate and the condvar the watcher waits on.
#[derive(Default)]
struct GateSync {
    state: Mutex<Gate>,
    wake: Condvar,
}

fn gate() -> &'static GateSync {
    static GATE: OnceLock<GateSync> = OnceLock::new();
    GATE.get_or_init(GateSync::default)
}

/// A panicking holder must not keep the exit waiting, so a poisoned lock is
/// still usable.
fn lock_gate(state: &Mutex<Gate>) -> MutexGuard<'_, Gate> {
    state
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// Keeps the signal watcher from stopping phases until the section closes.
///
/// Dropping it lowers the thread's section depth; at zero the process-wide
/// `open` count goes down and the watcher is woken.
pub(crate) struct MergeCriticalSection {
    gate: &'static GateSync,
    _not_send: PhantomData<*const ()>,
}

thread_local! {
    /// Sections held by this thread. A nested section is another reference to
    /// the same gate entry, so one thread never waits on itself.
    static SECTION_DEPTH: Cell<usize> = const { Cell::new(0) };
}

/// Opens a critical section on the calling thread.
///
/// Blocks forever once a signal has been received (the watcher exits the
/// process), unless this thread already holds a section.
pub(crate) fn merge_critical_section() -> MergeCriticalSection {
    open_critical_section(gate())
}

/// Opens a section on `gate` for the calling thread.
///
/// A section nested inside another one on the same thread shares the thread's
/// depth and returns without waiting.
fn open_critical_section(gate: &'static GateSync) -> MergeCriticalSection {
    if SECTION_DEPTH.with(Cell::get) > 0 {
        SECTION_DEPTH.with(|depth| depth.set(depth.get() + 1));
        return MergeCriticalSection {
            gate,
            _not_send: PhantomData,
        };
    }
    let mut state = lock_gate(&gate.state);
    while state.signalled {
        state = gate
            .wake
            .wait(state)
            .unwrap_or_else(|poisoned| poisoned.into_inner());
    }
    state.open += 1;
    drop(state);
    SECTION_DEPTH.with(|depth| depth.set(1));
    MergeCriticalSection {
        gate,
        _not_send: PhantomData,
    }
}

impl Drop for MergeCriticalSection {
    fn drop(&mut self) {
        let depth = SECTION_DEPTH.with(|depth| {
            let left = depth.get().saturating_sub(1);
            depth.set(left);
            left
        });
        if depth > 0 {
            return;
        }
        let gate = self.gate;
        let mut state = lock_gate(&gate.state);
        state.open = state.open.saturating_sub(1);
        if state.open == 0 && state.signalled {
            gate.wake.notify_all();
        }
    }
}

extern "C" fn on_signal(sig: libc::c_int) {
    RECEIVED.store(sig, Ordering::SeqCst);
}

/// How long a signalled phase may take to go away before portuale exits anyway.
const GRACE: std::time::Duration = std::time::Duration::from_secs(60);

/// While alive, `SIGINT` and `SIGTERM` end the run as described above.
pub(crate) struct ExitOnSignalGuard {
    old_int: libc::sigaction,
    old_term: libc::sigaction,
    stop: std::sync::Arc<AtomicBool>,
    watcher: Option<std::thread::JoinHandle<()>>,
}

impl ExitOnSignalGuard {
    /// Installs the handlers; `exit` receives the exit code (the real one is
    /// `std::process::exit`).
    pub(crate) fn install(exit: fn(i32)) -> Self {
        RECEIVED.store(0, Ordering::SeqCst);
        let stop = std::sync::Arc::new(AtomicBool::new(false));
        // SAFETY: zeroed `sigaction` structs are valid; the handler only
        // stores into an atomic.
        let (old_int, old_term) = unsafe {
            let mut new: libc::sigaction = std::mem::zeroed();
            new.sa_sigaction = on_signal as extern "C" fn(libc::c_int) as usize;
            // An in-process copy must survive the signal that only the watcher
            // acts on; without SA_RESTART an interrupted read fails the merge
            // and leaves the package half copied.
            new.sa_flags = libc::SA_RESTART;
            libc::sigemptyset(&mut new.sa_mask);
            let mut old_int: libc::sigaction = std::mem::zeroed();
            let mut old_term: libc::sigaction = std::mem::zeroed();
            libc::sigaction(libc::SIGINT, &new, &mut old_int);
            libc::sigaction(libc::SIGTERM, &new, &mut old_term);
            (old_int, old_term)
        };
        let watcher_stop = stop.clone();
        let watcher = std::thread::spawn(move || {
            while !watcher_stop.load(Ordering::SeqCst) {
                let sig = RECEIVED.load(Ordering::SeqCst);
                if sig != 0 {
                    // SAFETY: plain ints; a second signal must not interrupt the shutdown.
                    unsafe {
                        libc::signal(libc::SIGINT, libc::SIG_IGN);
                        libc::signal(libc::SIGTERM, libc::SIG_IGN);
                    }
                    terminate_and_exit(sig, live(), gate(), exit);
                    return;
                }
                std::thread::sleep(std::time::Duration::from_millis(50));
            }
        });
        Self {
            old_int,
            old_term,
            stop,
            watcher: Some(watcher),
        }
    }
}

impl Drop for ExitOnSignalGuard {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        if let Some(watcher) = self.watcher.take() {
            let _ = watcher.join();
        }
        // SAFETY: restores the actions saved by `install`.
        unsafe {
            libc::sigaction(libc::SIGINT, &self.old_int, std::ptr::null_mut());
            libc::sigaction(libc::SIGTERM, &self.old_term, std::ptr::null_mut());
        }
    }
}

fn terminate_and_exit(sig: i32, live: &LiveMap, gate: &GateSync, exit: fn(i32)) {
    eprint!("\n\nExiting on signal {sig}\n");
    let mut state = lock_gate(&gate.state);
    state.signalled = true;
    gate.wake.notify_all();
    while state.open > 0 {
        state = gate
            .wake
            .wait(state)
            .unwrap_or_else(|poisoned| poisoned.into_inner());
    }
    drop(state);
    let started = std::time::Instant::now();
    loop {
        let alive: Vec<(i32, PhasePlacement)> =
            live.lock().unwrap().iter().map(|(p, k)| (*p, *k)).collect();
        if alive.is_empty() || started.elapsed() > GRACE {
            break;
        }
        for (pid, placement) in alive {
            // SAFETY: plain ints; `pid` is a child this process spawned and a
            // new-session child is its own group leader.
            unsafe {
                match placement {
                    PhasePlacement::NewSession => libc::kill(-pid, libc::SIGTERM),
                    PhasePlacement::ParentGroup => libc::kill(pid, libc::SIGTERM),
                };
            }
        }
        std::thread::sleep(std::time::Duration::from_millis(100));
    }
    exit(128 + sig);
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{Duration, Instant};

    static EXIT_CODE: AtomicI32 = AtomicI32::new(-1);

    fn record_exit(code: i32) {
        EXIT_CODE.store(code, Ordering::SeqCst);
    }

    /// The tests share `EXIT_CODE` and the thread-local section depth, so only
    /// one runs at a time.
    static TEST_LOCK: Mutex<()> = Mutex::new(());

    fn serialised() -> std::sync::MutexGuard<'static, ()> {
        TEST_LOCK
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    /// A gate no other test can see.
    fn private_gate() -> &'static GateSync {
        Box::leak(Box::new(GateSync::default()))
    }

    /// A phase map no other test can see.
    fn private_live() -> &'static LiveMap {
        Box::leak(Box::new(LiveMap::default()))
    }

    /// Plays the watcher without installing handlers or raising a signal.
    fn start_watcher(
        gate: &'static GateSync,
        live: &'static LiveMap,
    ) -> std::thread::JoinHandle<()> {
        std::thread::spawn(move || terminate_and_exit(libc::SIGINT, live, gate, record_exit))
    }

    fn wait_until_signalled(gate: &GateSync) {
        let deadline = Instant::now() + Duration::from_secs(2);
        while !lock_gate(&gate.state).signalled {
            assert!(
                Instant::now() < deadline,
                "the watcher never saw the signal"
            );
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    fn wait_for_exit(code: i32) {
        let deadline = Instant::now() + Duration::from_secs(1);
        while EXIT_CODE.load(Ordering::SeqCst) != code {
            assert!(
                Instant::now() < deadline,
                "exit code {code} was not recorded within 1 s"
            );
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    /// A section that is open when the watcher starts keeps it from exiting;
    /// the exit code stays `128 + 2`.
    /// Portage: Scheduler.py, `sighandler` (:1432-1438) records the termination
    /// and EbuildMerge.py, `_merge_exit` (:61) runs after the merge task ends.
    #[test]
    fn exit_waits_for_an_open_critical_section() {
        let _serial = serialised();
        EXIT_CODE.store(-1, Ordering::SeqCst);
        let gate = private_gate();
        let live = private_live();
        let section = open_critical_section(gate);
        let watcher = start_watcher(gate, live);
        wait_until_signalled(gate);
        std::thread::sleep(Duration::from_millis(300));
        let exited_inside = EXIT_CODE.load(Ordering::SeqCst) != -1;
        drop(section);
        wait_for_exit(128 + libc::SIGINT);
        watcher.join().expect("join the watcher");
        assert!(
            !exited_inside,
            "the watcher exited while a critical section was open"
        );
    }

    /// A signal that has already reached the gate wins: a section that starts
    /// afterwards never opens, so the watcher can exit.
    /// Portage: Scheduler.py, `sighandler` (:1432-1438) calls `terminate()`;
    /// EbuildMerge.py, `_merge_exit` (:61) starts nothing after it.
    #[test]
    fn a_section_after_the_signal_never_opens() {
        static STARTED: AtomicBool = AtomicBool::new(false);
        static RETURNED: AtomicBool = AtomicBool::new(false);
        let _serial = serialised();
        EXIT_CODE.store(-1, Ordering::SeqCst);
        STARTED.store(false, Ordering::SeqCst);
        RETURNED.store(false, Ordering::SeqCst);
        let gate = private_gate();
        let live = private_live();
        let watcher = start_watcher(gate, live);
        wait_until_signalled(gate);
        let entrant = std::thread::spawn(move || {
            STARTED.store(true, Ordering::SeqCst);
            let section = open_critical_section(gate);
            RETURNED.store(true, Ordering::SeqCst);
            drop(section);
        });
        let deadline = Instant::now() + Duration::from_secs(2);
        while !STARTED.load(Ordering::SeqCst) {
            assert!(
                Instant::now() < deadline,
                "the entrant thread never started"
            );
            std::thread::sleep(Duration::from_millis(10));
        }
        // Give the entrant time to return when it is not blocked.
        std::thread::sleep(Duration::from_millis(200));
        wait_for_exit(128 + libc::SIGINT);
        let returned_at_exit = RETURNED.load(Ordering::SeqCst);
        // Release the blocked entrant so the next test starts clean.
        {
            let mut state = lock_gate(&gate.state);
            state.signalled = false;
            gate.wake.notify_all();
        }
        entrant.join().expect("join the blocked entrant");
        watcher.join().expect("join the watcher");
        assert!(
            !returned_at_exit,
            "a critical section opened after the signal"
        );
    }

    /// A section opened inside another one on the same thread returns at once;
    /// the watcher still waits for the outermost one.
    /// Portage: Scheduler.py, `sighandler` (:1432-1438); the merge task in
    /// EbuildMerge.py, `_merge_exit` (:61) is nested inside the run.
    #[test]
    fn a_nested_section_never_waits() {
        let _serial = serialised();
        EXIT_CODE.store(-1, Ordering::SeqCst);
        let gate = private_gate();
        let live = private_live();
        let outer = open_critical_section(gate);
        let watcher = start_watcher(gate, live);
        wait_until_signalled(gate);
        std::thread::sleep(Duration::from_millis(300));
        let exited_inside = EXIT_CODE.load(Ordering::SeqCst) != -1;
        let started = Instant::now();
        let inner = open_critical_section(gate);
        let nested_waited = started.elapsed() >= Duration::from_millis(100);
        let exited_in_nested = EXIT_CODE.load(Ordering::SeqCst) != -1;
        drop(inner);
        let exited_in_outer = EXIT_CODE.load(Ordering::SeqCst) != -1;
        drop(outer);
        wait_for_exit(128 + libc::SIGINT);
        watcher.join().expect("join the watcher");
        assert!(
            !exited_inside,
            "the watcher exited while a critical section was open"
        );
        assert!(!nested_waited, "the nested critical section waited");
        assert!(
            !exited_in_nested,
            "the watcher exited inside the nested section"
        );
        assert!(
            !exited_in_outer,
            "the watcher exited while the outer section lived"
        );
    }

    /// A removal that takes its own section inside an open merge section on
    /// the same thread is nested: the removal completes, the watcher keeps
    /// waiting, and the exit is recorded once the outer section closes.
    /// Portage: vartree.py, `dblink.unmerge` (:2447) removes the files and
    /// runs `postrm`; `unmerge` (:6470-6474) deletes the entry after it.
    #[test]
    fn replacing_merge_with_signal_does_not_deadlock() {
        let _serial = serialised();
        EXIT_CODE.store(-1, Ordering::SeqCst);
        let gate = private_gate();
        let live = private_live();

        let tmp = portage_util::TempDir::new("portuale-signal-exit-test");
        let root = tmp.path().join("root");
        let portage_tmpdir = tmp.path().join("tmp");
        std::fs::create_dir_all(&root).unwrap();
        std::fs::create_dir_all(&portage_tmpdir).unwrap();
        let payload = root.join("usr/share/t980nest/payload.txt");
        std::fs::create_dir_all(payload.parent().unwrap()).unwrap();
        std::fs::write(&payload, b"payload\n").unwrap();
        let md5 = crate::ebuild_merge::md5_hex(&payload).unwrap();
        let mtime = crate::ebuild_merge::mtime_secs(&std::fs::metadata(&payload).unwrap()).unwrap();
        let vdb = root.join("var/db/pkg/app-misc/t980nest-1");
        std::fs::create_dir_all(&vdb).unwrap();
        std::fs::write(
            vdb.join("CONTENTS"),
            format!("obj /usr/share/t980nest/payload.txt {md5} {mtime}\n"),
        )
        .unwrap();

        let outer = open_critical_section(gate);
        let watcher = start_watcher(gate, live);
        wait_until_signalled(gate);
        std::thread::sleep(Duration::from_millis(300));

        // The removal path's own section, as `execute_unmerge` takes it around
        // each package: nested on this thread, so it must not wait.
        let started = Instant::now();
        let removal = open_critical_section(gate);
        assert!(
            started.elapsed() < Duration::from_millis(100),
            "the removal section waited on the watcher"
        );

        // A real standalone unmerge, the shape the replace loop and an
        // autoclean run under the merge's own section.
        crate::ebuild_merge::unmerge_one_installed(crate::ebuild_merge::UnmergeOneInstalledArgs {
            root: &root,
            category: "app-misc",
            package: "t980nest",
            pf: "t980nest-1",
            also_keep: &[],
            scratch_dir: &tmp.path().join("scratch"),
            portage_tmpdir: &portage_tmpdir,
            options: &crate::ebuild_merge::MergeOptions::default(),
            backup: None,
            is_replacement: false,
            replaced_by_version: None,
            replacement_preserved: &std::collections::BTreeMap::new(),
            replacement_needed: &[],
            deferred_delete: None,
        })
        .expect("the unmerge succeeds");

        assert!(!vdb.exists(), "the unmerge left the vdb entry behind");
        assert!(!payload.exists(), "the unmerge left the payload behind");
        assert_eq!(
            EXIT_CODE.load(Ordering::SeqCst),
            -1,
            "the watcher exited while the removal section was open"
        );
        drop(removal);
        assert_eq!(
            EXIT_CODE.load(Ordering::SeqCst),
            -1,
            "the watcher exited while the outer merge section was open"
        );
        drop(outer);
        wait_for_exit(128 + libc::SIGINT);
        watcher.join().expect("join the watcher");
    }

    /// The watcher leaves a registered phase alone while a section is open and
    /// `SIGTERM`s it once the section is gone.
    /// Portage: Scheduler.py, `sighandler` (:1432-1438) calls `terminate()`;
    /// EbuildMerge.py, `_merge_exit` (:61) runs only after the merge ends.
    #[test]
    fn phases_are_not_terminated_inside_a_section() {
        use std::os::unix::process::CommandExt as _;
        let _serial = serialised();
        EXIT_CODE.store(-1, Ordering::SeqCst);
        let gate = private_gate();
        let live = private_live();
        let mut cmd = std::process::Command::new("sleep");
        cmd.arg("30");
        // SAFETY: only `setsid` runs between fork and exec.
        unsafe {
            cmd.pre_exec(|| {
                libc::setsid();
                Ok(())
            });
        }
        let mut child = cmd.spawn().expect("spawn sleep");
        let pid = child.id() as i32;
        live.lock().unwrap().insert(pid, PhasePlacement::NewSession);
        let waiter = std::thread::spawn(move || {
            let status = child.wait().expect("wait for the phase");
            live.lock().unwrap().remove(&pid);
            status
        });
        let section = open_critical_section(gate);
        let watcher = start_watcher(gate, live);
        wait_until_signalled(gate);
        std::thread::sleep(Duration::from_millis(300));
        // SAFETY: signal 0 only checks that the child still exists.
        let terminated_early = waiter.is_finished() || unsafe { libc::kill(pid, 0) } != 0;
        drop(section);
        wait_for_exit(128 + libc::SIGINT);
        let status = waiter.join().expect("join the phase waiter");
        watcher.join().expect("join the watcher");
        assert!(
            !terminated_early,
            "the phase was terminated inside the critical section"
        );
        assert_eq!(
            std::os::unix::process::ExitStatusExt::signal(&status),
            Some(libc::SIGTERM)
        );
    }

    /// Shutting down stops the registered phase's whole group and asks for
    /// exit code 128+N. Uses a private map and a private child, so no other
    /// test's subprocess is signalled.
    #[test]
    fn terminating_stops_the_registered_phase_and_exits_128_plus_n() {
        use std::os::unix::process::CommandExt as _;
        let _serial = serialised();
        EXIT_CODE.store(-1, Ordering::SeqCst);
        let mut cmd = std::process::Command::new("sleep");
        cmd.arg("60");
        // SAFETY: only `setsid` runs between fork and exec.
        unsafe {
            cmd.pre_exec(|| {
                libc::setsid();
                Ok(())
            });
        }
        let mut child = cmd.spawn().expect("spawn sleep");
        let map = LiveMap::default();
        map.lock()
            .unwrap()
            .insert(child.id() as i32, PhasePlacement::NewSession);
        let waiter = std::thread::spawn(move || child.wait().unwrap());
        // Mirrors `spawn_trackable`: the entry goes away once the child is reaped.
        let started = std::time::Instant::now();
        std::thread::scope(|scope| {
            scope.spawn(|| {
                terminate_and_exit(libc::SIGTERM, &map, private_gate(), record_exit);
            });
            while !waiter.is_finished() {
                assert!(started.elapsed().as_secs() < 20, "the phase survived");
                std::thread::sleep(std::time::Duration::from_millis(20));
            }
            map.lock().unwrap().clear();
        });
        let status = waiter.join().unwrap();
        assert_eq!(
            std::os::unix::process::ExitStatusExt::signal(&status),
            Some(libc::SIGTERM)
        );
        assert_eq!(EXIT_CODE.load(Ordering::SeqCst), 128 + libc::SIGTERM);
    }
}
